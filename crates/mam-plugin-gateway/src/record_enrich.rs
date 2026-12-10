//! 보강(enrichment) provider 반환값 기록 (명세 §2.1·§2.4·§3.3) — 검증은 DB 접근 전에, 쓰기는 **한 IMMEDIATE 트랜잭션**으로 한다.
//!
//! 반환값: `null`·`{}`(= `link` 키 없음) = 판단 보류(이전 연결 유지) / `{ link: null }` = "연결 없음"(자동 unlinked 행) /
//! `{ link: { source, type, id, review? } }` = 연결 / `seasons: bool` = 시즌 조회 여부(기본 true). 그 밖의 필드·형식·`source` 불일치·
//! 원천이 모르는 `type`·범위 밖 id 는 모두 `OutputInvalid`(작업 실패 `output_invalid`).
//!
//! 순서: 검증 → 원천 권한(살아 있는 레지스트리) → `plugin_installed` → 대상 1단 노드 존재(없으면 작업을 `node_gone` 으로 닫는다) →
//! 연결 upsert(**사용자 고정은 덮지 않는다**, `link_upsert_enrichment`) → 상세·시즌 요청(연결이 `linked` 일 때만 — `record_ref` 와 같은 규칙) →
//! `enrich_tasks::complete(task_id, processed_rev, seasons)`(호출 중 touch 가 있었으면 `pending` 유지). 이 파일에 SQL 문자열은 없다.

use std::time::Instant;

use mam_core::tmdb::node_link::{NodeLinkRequests, enqueue_link_requests};
use mam_db::enrich_tasks::{self, NodeKey};
use mam_db::plugin_settings::{self, INSTALLED};
use mam_db::plugin_tasks::with_immediate_tx;
use mam_db::tmdb::MediaType;
use mam_db::tmdb::links::{LinkState, link_get, link_upsert_enrichment};
use mam_db::{PoolError, Priority, plugin_registry};
use mam_plugin_manifest::source_def;
use rusqlite::Transaction;
use serde::Deserialize;
use serde_json::Value;

use crate::gateway::Gateway;
use crate::record::RecordError;
use crate::record_ref::{RawRef, double_option};

/// TMDB id 범위 (`tmdb_links` CHECK 와 같다)
const MAX_ID: i64 = i32::MAX as i64;

/// 기록할 보강 작업 1건 — 디스패처가 호출한 입력
#[derive(Debug, Clone)]
pub struct EnrichRecord {
    /// 보강 플러그인(E)·provider
    pub plugin: String,
    pub provider: String,
    /// 보강 provider 의 매니페스트 `source` — 결과의 `link.source` 가 이것과 같아야 한다
    pub source: &'static str,
    pub task_id: i64,
    /// 호출 때 읽은 `target_revision`
    pub processed_rev: i64,
    /// 작업의 직전 `seasons` — 결과가 `seasons` 를 정하지 않으면 유지한다
    pub prev_seasons: bool,
    /// 대상 노드 — 소유자(구성 플러그인)·구성 provider·1단 노드 key
    pub node_plugin: String,
    pub node_provider: String,
    pub key: String,
}

/// 기록 결과
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnrichRecorded {
    /// 대상 노드가 사라졌다 — 연결·요청은 쓰지 않았고 작업을 `done(node_gone)` 으로 닫았다
    pub node_gone: bool,
    /// 연결 행을 실제로 바꿨다 (같은 값·사용자 고정이면 `false`)
    pub link_written: bool,
    /// 새로 넣은 상세·시즌 요청 행 수
    pub requests: usize,
}

enum LinkOut {
    Keep,
    Unlink,
    Set {
        media: MediaType,
        id: i64,
        review: bool,
    },
}

struct Output {
    link: LinkOut,
    seasons: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawOutput {
    #[serde(default, deserialize_with = "double_option")]
    link: RawRef,
    seasons: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawLink {
    source: String,
    #[serde(rename = "type")]
    kind: String,
    id: i64,
    review: Option<bool>,
}

fn invalid(m: &'static str) -> RecordError {
    RecordError::OutputInvalid(m)
}

/// 검증 (DB 전) — `source` 는 이 보강 provider 의 매니페스트 `source`
fn parse_output(out: Value, source: &'static str) -> Result<Output, RecordError> {
    if out.is_null() {
        return Ok(Output {
            link: LinkOut::Keep,
            seasons: None,
        });
    }
    if !out.is_object() {
        return Err(invalid("output must be null or an object"));
    }
    let raw: RawOutput =
        serde_json::from_value(out).map_err(|_| invalid("unknown or malformed field"))?;
    let link = match raw.link {
        None => LinkOut::Keep,
        Some(None) => LinkOut::Unlink,
        Some(Some(v)) => {
            let l: RawLink = serde_json::from_value(v).map_err(|_| invalid("invalid link"))?;
            let def = source_def(source).ok_or_else(|| invalid("unknown source"))?;
            if l.source != source
                || !def.link_types.contains(&l.kind.as_str())
                || !(1..=MAX_ID).contains(&l.id)
            {
                return Err(invalid("invalid link"));
            }
            LinkOut::Set {
                media: MediaType::parse(&l.kind).ok_or_else(|| invalid("invalid link"))?,
                id: l.id,
                review: l.review.unwrap_or(false),
            }
        }
    };
    Ok(Output {
        link,
        seasons: raw.seasons,
    })
}

/// 쓰기 스레드로 옮겨 가는 입력
struct Job {
    rec: EnrichRecord,
    out: Output,
    now: i64,
    /// TMDB 서비스가 연결돼 있을 때만 — 요청 키의 언어
    lang: Option<&'static str>,
}

fn db(e: plugin_settings::PutError) -> RecordError {
    RecordError::Db(e.to_string())
}

fn apply(tx: &Transaction<'_>, j: &Job) -> Result<EnrichRecorded, RecordError> {
    let r = &j.rec;
    if plugin_settings::get(tx, INSTALLED, &r.plugin)?.is_none() {
        return Err(RecordError::NotInstalled);
    }
    let epr = plugin_registry::ensure(tx, &r.plugin).map_err(db)?;
    // 대상 노드 — 구성 플러그인·provider 가 레지스트리에 없거나 1단 노드가 없으면 일 없이 닫는다
    let owner = match plugin_registry::lookup(tx, &r.node_plugin)? {
        Some(npr) => {
            plugin_registry::lookup_provider(tx, npr, &r.node_provider)?.map(|nvr| (npr, nvr))
        }
        None => None,
    };
    let node_exists = match owner {
        Some((npr, nvr)) => enrich_tasks::node_of(
            tx,
            NodeKey {
                plugin_ref: npr,
                provider_ref: nvr,
                key_path: &r.key,
            },
        )?
        .is_some(),
        None => false,
    };
    let Some((npr, nvr)) = owner.filter(|_| node_exists) else {
        if !enrich_tasks::close_done(tx, r.task_id, r.processed_rev, "node_gone", j.now)? {
            return Err(RecordError::TaskGone);
        }
        return Ok(EnrichRecorded {
            node_gone: true,
            link_written: false,
            requests: 0,
        });
    };
    let mut link_written = false;
    let mut requests = 0;
    match j.out.link {
        LinkOut::Keep => {}
        LinkOut::Unlink => {
            link_written = link_upsert_enrichment(
                tx,
                epr,
                npr,
                nvr,
                &r.key,
                LinkState::Unlinked,
                None,
                j.now,
            )? > 0;
        }
        LinkOut::Set { media, id, review } => {
            let state = if review {
                LinkState::Review
            } else {
                LinkState::Linked
            };
            link_written =
                link_upsert_enrichment(tx, epr, npr, nvr, &r.key, state, Some((media, id)), j.now)?
                    > 0;
            requests = enqueue_requests(tx, j, (epr, npr, nvr))?;
        }
    }
    let seasons = j.out.seasons.unwrap_or(match j.out.link {
        LinkOut::Set { .. } => true,
        _ => r.prev_seasons,
    });
    if !enrich_tasks::complete(tx, r.task_id, r.processed_rev, seasons, j.now)? {
        return Err(RecordError::TaskGone);
    }
    Ok(EnrichRecorded {
        node_gone: false,
        link_written,
        requests,
    })
}

/// 유효 연결(사용자 고정이 있으면 그것, 없으면 방금 쓴 자동 연결)이 `linked` 일 때만 E 의 상세·시즌 요청을 넣는다.
/// review 는 포스터·상세를 받지 않는다
fn enqueue_requests(
    tx: &Transaction<'_>,
    j: &Job,
    (epr, npr, nvr): (i64, i64, i64),
) -> Result<usize, RecordError> {
    let Some(lang) = j.lang else {
        return Ok(0);
    };
    let r = &j.rec;
    let target = link_get(tx, npr, nvr, &r.key)?
        .filter(|l| l.state == LinkState::Linked)
        .and_then(|l| l.target);
    let Some(target) = target else {
        return Ok(0);
    };
    let seasons = j.out.seasons.unwrap_or(true);
    let report = enqueue_link_requests(
        tx,
        &NodeLinkRequests {
            meta_plugin_id: &r.plugin,
            meta_plugin_ref: epr,
            node_plugin_id: &r.node_plugin,
            node_plugin_ref: npr,
            provider: &r.node_provider,
            provider_ref: nvr,
            key: &r.key,
            target,
            seasons,
            lang,
            now: j.now,
        },
    )?;
    Ok(report.detail + report.season)
}

impl Gateway {
    /// 보강 provider 반환값을 검증해 기록하고 작업을 완료한다 (한 `Priority::Low` IMMEDIATE 쓰기 트랜잭션, 마감 인지).
    /// 원천 권한(`meta.tmdb` 등)이 지금 허용돼 있지 않으면 쓰기 전에 `PermissionDenied` — 호출 중 동의가 철회된 경우 연결이 남지 않게 한다
    pub fn record_enrichment_output(
        &self,
        rec: EnrichRecord,
        out: Value,
        deadline: Instant,
    ) -> Result<EnrichRecorded, RecordError> {
        let parsed = parse_output(out, rec.source)?;
        let perm = source_def(rec.source)
            .ok_or_else(|| invalid("unknown source"))?
            .permission;
        if !self.grants.allows(&rec.plugin, perm) {
            return Err(RecordError::PermissionDenied(perm));
        }
        let job = Job {
            rec,
            out: parsed,
            now: self.clock.now_ms(),
            lang: self.meta.get().map(|m| m.app_language()),
        };
        let wait = (Instant::now() + self.cfg.write_wait).min(deadline);
        let result = self.pool.write_until(Priority::Low, wait, move |c| {
            Ok(with_immediate_tx(c, |tx| apply(tx, &job)))
        });
        match result {
            Ok(inner) => inner,
            Err(PoolError::DeadlineExceeded) => Err(RecordError::Busy),
            Err(e) => Err(RecordError::Db(e.to_string())),
        }
    }
}
