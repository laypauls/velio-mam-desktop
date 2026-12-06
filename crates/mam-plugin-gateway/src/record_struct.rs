//! 구성(structure) provider 반환값 기록 — 호스트가 검증해 **한 트랜잭션**으로 노드·소속·세대를 쓰고 작업을 완료한다(명세 §4.3).
//!
//! 구성 데이터는 검색 색인 대상이 아니므로 revision·`search_outbox` 를 쓰지 않는다 — 대신 구성 세대(`plugin_struct_gens`)를 올린다.
//! 반환값이 규칙을 어기면 DB 접근 전에 `OutputInvalid` 로 거르고 아무것도 쓰지 않는다. 쓰기 중 어느 단계든 실패하면 전부 롤백된다
//! (작업도 그대로). 이 파일에 SQL 문자열은 없다(위치 조회는 `mam_core::plugin_struct`, 쓰기는 `mam_db::plugin_struct`).

use std::time::Instant;

use mam_core::plugin_struct::siblings::dir_of;
use mam_plugin_manifest::Permission;
use mam_core::purge::asset_is_active;
use mam_db::plugin_settings::{self, INSTALLED};
use mam_db::plugin_struct::StructError;
use mam_db::plugin_struct::members::{MemberRecord, record_member};
use mam_db::plugin_struct::nodes::{PathStep, ensure_path};
use mam_db::plugin_tasks::{self, with_immediate_tx};
use mam_db::{PoolError, Priority, plugin_registry};
use mam_plugin_manifest::clean_text;
use rusqlite::{OptionalExtension, Transaction};
use serde::Deserialize;
use serde_json::Value;

use crate::gateway::Gateway;
use crate::record::{Completion, RecordError, Recorded};
use crate::record_ref::{RawRef, RefWrite, Refs, apply_refs, double_option, parse_refs};

/// manifest `structure` provider 의 호스트 검증 인자
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StructOpts {
    /// 경로 길이 상한 (1..=4)
    pub max_depth: u8,
}

const MAX_KEY_CHARS: usize = 128;
const MAX_TITLE_CHARS: usize = 200;
const MAX_SORT_CHARS: usize = 64;
const MAX_LABEL_CHARS: usize = 200;
/// 정수 `sort` 의 최댓값 — 10자리 0 채움 문자열로 저장한다
const MAX_SORT_INT: i64 = 999_999_999;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStep {
    key: String,
    title: String,
    sort: Option<Value>,
    #[serde(default, deserialize_with = "double_option")]
    r#ref: RawRef,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStruct {
    path: Vec<RawStep>,
    sort: Option<Value>,
    label: Option<String>,
    confidence: Option<f64>,
    #[serde(default, deserialize_with = "double_option")]
    r#ref: RawRef,
}

struct Step {
    key: String,
    title: String,
    sort: Option<String>,
}

/// 검증을 마친 반환값. `None` 경로 = 플러그인이 `null`(구성 밖)을 돌려줬다
struct Output {
    path: Option<Vec<Step>>,
    sort: String,
    label: Option<String>,
    confidence: f64,
    refs: Refs,
}

fn invalid(m: &'static str) -> RecordError {
    RecordError::OutputInvalid(m)
}

fn sort_text(v: Option<&Value>) -> Result<Option<String>, RecordError> {
    match v {
        None => Ok(None),
        Some(Value::String(s)) => {
            if s.chars().count() > MAX_SORT_CHARS || s.chars().any(char::is_control) {
                Err(invalid("invalid sort"))
            } else {
                Ok(Some(s.clone()))
            }
        }
        // 정수만 — 실수(`1.5`, `1.0`)·음수·범위 밖은 거부
        Some(Value::Number(n)) => match n.as_i64() {
            Some(i) if (0..=MAX_SORT_INT).contains(&i) => Ok(Some(format!("{i:010}"))),
            _ => Err(invalid("invalid sort")),
        },
        Some(_) => Err(invalid("invalid sort")),
    }
}

fn parse_step(raw: &RawStep) -> Result<Step, RecordError> {
    let key = raw.key.trim();
    if key.is_empty() || key.chars().count() > MAX_KEY_CHARS || key.chars().any(|c| c.is_control())
    {
        return Err(invalid("invalid key"));
    }
    let title = clean_text(&raw.title).trim().to_owned();
    if title.is_empty() || title.chars().count() > MAX_TITLE_CHARS {
        return Err(invalid("invalid title"));
    }
    Ok(Step {
        key: key.to_owned(),
        title,
        sort: sort_text(raw.sort.as_ref())?,
    })
}

/// `meta_allowed` = 기록 시점에 `meta.tmdb` 가 허용됐는가 — `ref` 키가 하나라도 있는데 아니면 거부한다
fn parse_output(out: Value, opts: StructOpts, meta_allowed: bool) -> Result<Output, RecordError> {
    if out.is_null() {
        return Ok(Output {
            path: None,
            sort: String::new(),
            label: None,
            confidence: 1.0,
            refs: Refs::default(),
        });
    }
    if !out.is_object() {
        return Err(invalid("output must be null or an object"));
    }
    let raw: RawStruct =
        serde_json::from_value(out).map_err(|_| invalid("unknown or malformed field"))?;
    if raw.path.is_empty() || raw.path.len() > usize::from(opts.max_depth) {
        return Err(invalid("path length out of range"));
    }
    // 권한 없는 `ref` 는 모양보다 먼저 거부한다 (키 존재 여부만 본다)
    let step_refs: Vec<&RawRef> = raw.path.iter().map(|s| &s.r#ref).collect();
    let refs = parse_refs(&step_refs, &raw.r#ref, meta_allowed)?;
    let path = raw
        .path
        .iter()
        .map(parse_step)
        .collect::<Result<Vec<_>, _>>()?;
    let label = match raw.label {
        None => None,
        Some(l) => {
            let l = clean_text(&l).trim().to_owned();
            if l.chars().count() > MAX_LABEL_CHARS {
                return Err(invalid("label too long"));
            }
            (!l.is_empty()).then_some(l)
        }
    };
    let confidence = raw.confidence.unwrap_or(1.0);
    if !confidence.is_finite() || !(0.0..=1.0).contains(&confidence) {
        return Err(invalid("invalid confidence"));
    }
    Ok(Output {
        path: Some(path),
        sort: sort_text(raw.sort.as_ref())?.unwrap_or_default(),
        label,
        confidence,
        refs,
    })
}

fn struct_err(e: StructError) -> RecordError {
    match e {
        StructError::Db(e) => RecordError::Db(e.to_string()),
        StructError::QuotaExceeded => RecordError::QuotaExceeded,
        StructError::Invalid(_) => invalid("invalid path"),
        StructError::NotFound => RecordError::Db("struct node not found".to_owned()),
    }
}

/// 쓰기 스레드로 옮겨 가는 입력 묶음
struct Job {
    plugin: String,
    provider: String,
    asset_id: i64,
    out: Output,
    completion: Completion,
    now: i64,
    /// `meta.tmdb` 허용 — `ref` 쓰기와 회차 번호 정리를 켠다
    meta_allowed: bool,
    /// TMDB 언어 (서비스가 연결돼 있을 때만) — 상세·시즌 요청 키에 쓴다
    lang: Option<&'static str>,
}

/// 처리 시점의 활성 위치 폴더 `(volume_id, dir_key)` — 활성 위치가 없으면 `None`
fn seen_dir(tx: &Transaction<'_>, asset_id: i64) -> rusqlite::Result<Option<(i64, String)>> {
    Ok(tx
        .prepare_cached(
            "SELECT volume_id, path_key FROM file_locations WHERE asset_id = ?1 AND detached_at IS NULL",
        )?
        .query_row([asset_id], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })
        .optional()?
        .map(|(v, k)| (v, dir_of(&k).to_owned())))
}

fn apply(tx: &Transaction<'_>, j: &Job) -> Result<Recorded, RecordError> {
    if plugin_settings::get(tx, INSTALLED, &j.plugin)?.is_none() {
        return Err(RecordError::NotInstalled);
    }
    if !asset_is_active(tx, j.asset_id)? {
        return Err(RecordError::AssetInactive);
    }
    let plugin_ref = plugin_registry::ensure(tx, &j.plugin).map_err(|e| match e {
        plugin_settings::PutError::Db(e) => RecordError::Db(e.to_string()),
        plugin_settings::PutError::Id(e) => RecordError::Db(e.to_string()),
    })?;
    let provider_ref = plugin_registry::ensure_provider(tx, plugin_ref, &j.provider)?;
    let node_id = match &j.out.path {
        Some(steps) => {
            let steps: Vec<PathStep<'_>> = steps
                .iter()
                .map(|s| PathStep {
                    key: &s.key,
                    title: &s.title,
                    sort_key: s.sort.as_deref(),
                })
                .collect();
            Some(ensure_path(tx, plugin_ref, provider_ref, &steps, j.now).map_err(struct_err)?)
        }
        None => None,
    };
    let seen = seen_dir(tx, j.asset_id)?;
    let rec = MemberRecord {
        node_id,
        sort_key: &j.out.sort,
        label: j.out.label.as_deref(),
        confidence: j.out.confidence,
        seen: seen.as_ref().map(|(v, d)| (*v, d.as_str())),
    };
    // 옛 노드 정리·구성 세대 +1 은 record_member 안에서 같은 트랜잭션으로 한다
    record_member(tx, plugin_ref, provider_ref, j.asset_id, &rec, j.now).map_err(struct_err)?;
    if j.meta_allowed {
        let keys: Vec<&str> = j
            .out
            .path
            .iter()
            .flatten()
            .map(|s| s.key.as_str())
            .collect();
        let w = RefWrite {
            plugin_ref,
            provider_ref,
            provider: &j.provider,
            asset_id: j.asset_id,
            keys: &keys,
            lang: j.lang,
            now: j.now,
        };
        apply_refs(tx, &w, &j.out.refs)?;
    }
    let Completion {
        task_id,
        processed_rev,
    } = j.completion;
    if !plugin_tasks::complete(tx, task_id, processed_rev, processed_rev, j.now)? {
        return Err(RecordError::TaskGone);
    }
    Ok(Recorded {
        kv_entries: 0,
        tags_added: 0,
        done_rev: processed_rev,
    })
}

impl Gateway {
    /// 구성 provider 반환값을 검증해 기록하고 작업을 완료한다 (한 `Priority::Low` 쓰기 트랜잭션, 마감 인지).
    ///
    /// 순서: 반환값 검증(DB 전) -> `plugin_installed` -> 자산 활성 -> 노드 ensure(재매핑 전파·상한) -> 소속 upsert(옛 노드 정리·세대 +1)
    /// -> `plugin_tasks::complete`. 반환값은 `null`(구성 밖) 또는 `{ path, sort?, label?, confidence? }`.
    pub fn record_structure_output(
        &self,
        plugin: &str,
        provider: &str,
        asset_id: i64,
        out: Value,
        completion: Completion,
        opts: StructOpts,
        deadline: Instant,
    ) -> Result<Recorded, RecordError> {
        let meta_allowed = self.grants.allows(plugin, Permission::MetaTmdb);
        let out = parse_output(out, opts, meta_allowed)?;
        let job = Job {
            plugin: plugin.to_owned(),
            provider: provider.to_owned(),
            asset_id,
            out,
            completion,
            now: self.clock.now_ms(),
            meta_allowed,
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

#[cfg(test)]
#[path = "record_struct_tests.rs"]
mod tests;
