//! 구성(structure) 반환값 기록의 쓰기 단계 — 검증을 마친 `Output` 을 **한 트랜잭션**으로 노드·소속·번호·연결에 쓰고 작업을 완료한다
//! (검증은 `record_struct`). 이 파일에 SQL 문자열은 없다(위치 조회는 `mam_core::plugin_struct`, 쓰기는 `mam_db`).

use std::sync::Arc;
use std::time::Instant;

use mam_core::plugin_struct::siblings::dir_of;
use mam_core::purge::asset_is_active;
use mam_db::enrich_tasks::{self, Enricher, NodeKey, priority};
use mam_db::plugin_settings::{self, INSTALLED};
use mam_db::plugin_struct::members::{MemberRecord, record_member};
use mam_db::plugin_struct::nodes::{NodeChange, PathStep, ensure_path_report};
use mam_db::plugin_tasks::{self, with_immediate_tx};
use mam_db::{PoolError, Priority, plugin_registry};
use mam_plugin_manifest::Permission;
use rusqlite::{OptionalExtension, Transaction};
use serde_json::Value;

use crate::enrich_targets::{EnrichTargets, EnricherDecl, NodeId};
use crate::gateway::Gateway;
use crate::record::{Completion, RecordError, Recorded};
use crate::record_attrs::{apply_numbers, merge};
use crate::record_ref::{RefWrite, apply_refs};
use crate::record_struct::{Output, StructOpts, parse_output, struct_err};

/// 한 번의 구조 기록이 만든 변화 — 보강 작업을 다시 걸지 판단하는 정보. `apply` 가 같은 트랜잭션에서 읽어
/// 켜진 보강자마다 `mam_db::enrich_tasks::touch_node` 를 부른다(`touch_enrichers`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StructChanges {
    /// 이 기록이 같은 트랜잭션에서 touch 한 보강 작업 수 (켜진 보강자가 없으면 0)
    pub enrich_touched: usize,
    /// 기록한 경로의 1단 노드 `key_path` (= 첫 단계 key). 구성 밖(`null`) 결과는 `None`
    pub root_key_path: Option<String>,
    /// 1단 노드의 변화 — 생성·제목 변경. `None` = 이미 있었고 제목도 같다(또는 구성 밖)
    pub root_change: Option<NodeChange>,
    /// 시즌 번호(`path[1]`)가 새로 생겼거나 값이 바뀌었다 (삭제·같은 값 재기록은 `false`) — 부모 1단 노드를 다시 걸어야 한다
    pub season_changed: bool,
}

/// 쓰기 스레드로 옮겨 가는 입력 묶음
struct Job {
    plugin: String,
    provider: String,
    asset_id: i64,
    out: Output,
    completion: Completion,
    now: i64,
    /// `meta.tmdb` 허용 — 레거시 `ref` 의 연결·요청 쓰기를 켠다 (`attrs` 번호 쓰기와는 무관)
    meta_allowed: bool,
    /// TMDB 언어 (서비스가 연결돼 있을 때만) — 상세·시즌 요청 키에 쓴다
    lang: Option<&'static str>,
    /// 이 구성 provider 의 1단 노드를 맡는 켜진 보강자 (기록 시점의 레지스트리) — 같은 트랜잭션에서 touch 한다
    enrichers: Vec<EnricherDecl>,
    targets: Arc<EnrichTargets>,
}

/// 1단 노드 생성·제목 변경·시즌 attrs 변화가 있으면 켜진 보강자마다 그 노드의 보강 작업을 touch 한다 (같은 트랜잭션).
/// 우선순위: 노드 생성·제목 변경 30(`NODE_CHANGED`), 시즌 attrs 만 변했으면 40(`SEASON_ATTRS`). 제목·key·시즌에 변화가 없으면 아무것도 하지 않는다.
/// **되돌아온 제목**: `Retitled` 이고 시즌 변화가 없으며 그 보강자가 이미 이 제목으로 처리했으면 touch 하지 않는다 —
/// 같은 key 에 다른 제목을 번갈아 기록하는 자산들 때문에 매 기록이 `Retitled` 가 돼도 재호출이 반복되지 않는다.
/// 반환 = touch 한 작업 수
fn touch_enrichers(
    tx: &Transaction<'_>,
    j: &Job,
    owner: (i64, i64),
    changes: &StructChanges,
) -> Result<usize, RecordError> {
    let Some(key) = changes.root_key_path.as_deref() else {
        return Ok(0);
    };
    let priority = match (changes.root_change, changes.season_changed) {
        (Some(_), _) => priority::NODE_CHANGED,
        (None, true) => priority::SEASON_ATTRS,
        (None, false) => return Ok(0),
    };
    let root_title = j
        .out
        .path
        .as_ref()
        .and_then(|p| p.first())
        .map(|s| s.title.as_str());
    let mut touched = 0;
    for e in &j.enrichers {
        if plugin_settings::get(tx, INSTALLED, &e.plugin)?.is_none() {
            continue; // 제거된 보강자는 건너뛴다 (레지스트리가 잠깐 낡았다)
        }
        let epr =
            plugin_registry::ensure(tx, &e.plugin).map_err(|e| RecordError::Db(e.to_string()))?;
        let evr = plugin_registry::ensure_provider(tx, epr, &e.provider)?;
        if changes.root_change == Some(NodeChange::Retitled)
            && !changes.season_changed
            && let Some(title) = root_title
            && j.targets.processed_title_is(
                &NodeId {
                    enricher: (epr, evr),
                    owner,
                    key: key.to_owned(),
                },
                title,
            )
        {
            continue;
        }
        enrich_tasks::touch_node(
            tx,
            Enricher {
                plugin_ref: epr,
                provider_ref: evr,
            },
            NodeKey {
                plugin_ref: owner.0,
                provider_ref: owner.1,
                key_path: key,
            },
            priority,
            j.now,
        )?;
        touched += 1;
    }
    Ok(touched)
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

fn apply(tx: &Transaction<'_>, j: &Job) -> Result<(Recorded, StructChanges), RecordError> {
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
    let mut changes = StructChanges::default();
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
            let path = ensure_path_report(tx, plugin_ref, provider_ref, &steps, j.now)
                .map_err(struct_err)?;
            changes.root_key_path = Some(path.root_key_path);
            changes.root_change = path.root_change;
            Some(path.node_id)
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
    let keys: Vec<&str> = j
        .out
        .path
        .iter()
        .flatten()
        .map(|s| s.key.as_str())
        .collect();
    // 시즌/회차 번호 — `attrs`(shape 선언 provider)는 권한과 무관하게, 레거시 `ref` 의 번호는 `meta.tmdb` 허용일 때만
    // (parse 가 권한 없는 `ref` 를 이미 거부했다). 연결·요청 단계가 방금 쓴 시즌 번호를 읽으므로 먼저 쓴다
    if j.meta_allowed || j.out.attrs.is_some() {
        let numbers = merge(&j.out.refs, j.out.attrs.as_ref());
        let owner = (plugin_ref, provider_ref);
        changes.season_changed =
            apply_numbers(tx, owner, j.asset_id, &keys, &numbers, j.now)?.season_changed;
    }
    if j.meta_allowed {
        let w = RefWrite {
            plugin_ref,
            provider_ref,
            provider: &j.provider,
            keys: &keys,
            lang: j.lang,
            now: j.now,
        };
        apply_refs(tx, &w, &j.out.refs)?;
    }
    changes.enrich_touched = touch_enrichers(tx, j, (plugin_ref, provider_ref), &changes)?;
    let Completion {
        task_id,
        processed_rev,
    } = j.completion;
    if !plugin_tasks::complete(tx, task_id, processed_rev, processed_rev, j.now)? {
        return Err(RecordError::TaskGone);
    }
    let recorded = Recorded {
        kv_entries: 0,
        tags_added: 0,
        done_rev: processed_rev,
    };
    Ok((recorded, changes))
}

impl Gateway {
    /// 구성 provider 반환값을 검증해 기록하고 작업을 완료한다 (한 `Priority::Low` 쓰기 트랜잭션, 마감 인지).
    ///
    /// 순서: 반환값 검증(DB 전) -> `plugin_installed` -> 자산 활성 -> 노드 ensure(재매핑 전파·상한) -> 소속 upsert(옛 노드 정리·세대 +1)
    /// -> 시즌/회차 번호(`attrs`·레거시 `ref`) -> 레거시 `ref` 연결·요청 -> `plugin_tasks::complete`.
    /// 반환값은 `null`(구성 밖) 또는 `{ path, sort?, label?, confidence?, attrs?, ref? }`. `attrs` 는 `opts.shape` 가 있을 때만 받는다.
    #[allow(clippy::too_many_arguments)]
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
        self.record_structure_output_with_changes(
            plugin, provider, asset_id, out, completion, opts, deadline,
        )
        .map(|(recorded, _)| recorded)
    }

    /// [`Gateway::record_structure_output`] 와 같되 이 기록이 만든 노드·시즌 변화([`StructChanges`])도 돌려준다.
    #[allow(clippy::too_many_arguments)]
    pub fn record_structure_output_with_changes(
        &self,
        plugin: &str,
        provider: &str,
        asset_id: i64,
        out: Value,
        completion: Completion,
        opts: StructOpts,
        deadline: Instant,
    ) -> Result<(Recorded, StructChanges), RecordError> {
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
            enrichers: self.enrich.enrichers_for(plugin, provider),
            targets: Arc::clone(&self.enrich),
        };
        let wait = (Instant::now() + self.cfg.write_wait).min(deadline);
        let result = self.pool.write_until(Priority::Low, wait, move |c| {
            Ok(with_immediate_tx(c, |tx| apply(tx, &job)))
        });
        match result {
            Ok(inner) => {
                // 커밋 뒤에 깨운다 (커밋 전에 깨우면 디스패처가 새 작업을 못 보고 다시 잔다)
                if inner.as_ref().is_ok_and(|(_, c)| c.enrich_touched > 0) {
                    self.enrich.wake();
                }
                inner
            }
            Err(PoolError::DeadlineExceeded) => Err(RecordError::Busy),
            Err(e) => Err(RecordError::Db(e.to_string())),
        }
    }
}
