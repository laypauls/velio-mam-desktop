//! 패키지 변경 뒤 재처리 — 설치 트랜잭션이 쓴 `plugin_reprocess:<id>` 표지를 피드 틱마다 한 배치씩 진행한다.
//!
//! 한 배치 = 한 `Low` 쓰기 트랜잭션: 끝난 작업(`done`·`failed`)을 `pending` 으로 되돌리고(`mam_db::plugin_reprocess::step`),
//! 그 자산의 `jobs` 행을 [`REPROCESS_PRIORITY`](형제 재처리와 같은 80 — 피드·전체 실행의 70 보다 뒤)로 올리고, 진행 위치를
//! 표지에 갱신한다. 앱이 어디서 멈춰도 표지가 DB 에 남아 다음 시작의 피드가 이어 간다.
//!
//! 꺼진 플러그인은 `auto_providers` 에 없어 이 경로에 오지 않는다(켜면 다시 이어진다). 대기 작업이 `pending_cap` 이상이거나
//! 스캔 계열이 바쁘거나 플러그인 작업이 일시정지면 피드 틱과 같은 이유로 쉰다(백프레셔).

use std::collections::HashMap;

use mam_db::enrich_tasks::{SEED_BATCH, priority, touch_all_batch};
use mam_db::plugin_registry;
use mam_db::plugin_reprocess::step;
use mam_db::plugin_settings::{REPROCESS, delete, get};
use mam_db::plugin_struct::SIBLING_PRIORITY;
use mam_db::plugin_tasks::{enqueue_jobs_tx, pending_count};

use super::core::{Core, JobsTuning, put_err};
use crate::api::ProviderKind;

/// 재처리로 올리는 `jobs` 행의 우선순위 — 새 변경(피드 70)보다 뒤. 값은 형제 재처리와 같다
pub const REPROCESS_PRIORITY: i64 = SIBLING_PRIORITY;

/// 플러그인 하나의 재처리를 한 배치 진행한다. 배치가 더 남았으면 `true`
pub(super) fn run(core: &Core, t: &JobsTuning, plugin: &str) -> bool {
    let view = core.read(|c| {
        Ok((
            get(c, REPROCESS, plugin)?.is_some(),
            pending_count(c, plugin)?,
        ))
    });
    match view {
        Ok((true, pending)) if pending < t.pending_cap => {}
        Ok(_) => return false,
        Err(e) => return warn(plugin, &e),
    }
    let (id, limit) = (plugin.to_owned(), t.reprocess_batch);
    let done = core.write_installed(plugin, move |tx, now| {
        let Some(s) = step(tx, &id, limit, now)? else {
            return Ok(None);
        };
        enqueue_jobs_tx(tx, &s.assets, REPROCESS_PRIORITY, now)?;
        Ok(Some((s.assets.len(), s.done)))
    });
    match done {
        Ok(Some(Some((queued, finished)))) => {
            if queued > 0 {
                core.queue.notify();
            }
            if finished {
                tracing::info!(plugin, "plugin reprocess finished");
            }
            !finished
        }
        Ok(_) => false,
        Err(e) => warn(plugin, &e),
    }
}

/// 보강 플러그인(E)의 재처리 표지 — 동의 허용·패키지 해시 변경이 쓴 표지를 보강 디스패처가 진행한다 (노드 단위 작업이라 자산 피드는 E 를 지나지 않는다).
/// E 의 모든 작업을 touch 한다(`BULK`, `failed` 도 되살림 — 새 코드가 성공할 수 있다). 배치(5,000)마다 트랜잭션을 나눠 `last == None` 까지 반복한다.
/// 표지의 `since` 로 이미 touch 한 표지를 알아본다(`seen`) — E 가 자산 provider 도 가졌으면 표지는 자산 재처리(피드)가 지우므로 `since` 가 같은 표지를 다시 touch 하지 않는다.
/// 자산 provider 가 없는 E 면 touch 를 끝낸 뒤 표지를 지운다. 이번에 touch 했으면 `true`
pub(super) fn run_enrich(
    core: &Core,
    t: &JobsTuning,
    plugin: &str,
    seen: &mut HashMap<String, i64>,
) -> bool {
    let id = plugin.to_owned();
    let marker = core.read(|c| Ok((get(c, REPROCESS, &id)?, plugin_registry::lookup(c, &id)?)));
    let (raw, epr) = match marker {
        Ok((Some(raw), epr)) => (raw, epr),
        Ok((None, _)) => {
            seen.remove(plugin);
            return false;
        }
        Err(e) => return warn(plugin, &e),
    };
    let since = serde_json::from_str::<serde_json::Value>(&raw)
        .ok()
        .and_then(|v| v.get("since").and_then(serde_json::Value::as_i64))
        .unwrap_or(0);
    if seen.get(plugin) == Some(&since) {
        return false;
    }
    if let Some(epr) = epr {
        let mut after = 0i64;
        loop {
            if core.halted() {
                return false;
            }
            let page = core.write_installed(plugin, move |tx, now| {
                Ok(touch_all_batch(
                    tx,
                    epr,
                    after,
                    SEED_BATCH,
                    priority::BULK,
                    now,
                    true,
                )?)
            });
            match page {
                Ok(Some(p)) => match p.last {
                    Some(l) => after = l,
                    None => break,
                },
                Ok(None) => return false, // 제거됨
                Err(e) => return warn(plugin, &e),
            }
            if core.stopper.sleep(t.feed_busy_pause) {
                return false;
            }
        }
    }
    let has_asset_providers = core
        .invoker
        .auto_providers()
        .iter()
        .any(|s| s.plugin.as_str() == plugin && s.kind != ProviderKind::Enrichment);
    if !has_asset_providers {
        let id = plugin.to_owned();
        if let Err(e) = core.write_installed(plugin, move |tx, _| {
            delete(tx, REPROCESS, &id).map_err(put_err)
        }) {
            return warn(plugin, &e);
        }
    }
    seen.insert(plugin.to_owned(), since);
    core.gateway.enrich_targets().wake();
    tracing::info!(plugin, "enrichment reprocess touched all tasks");
    true
}

fn warn(plugin: &str, e: &dyn std::fmt::Display) -> bool {
    tracing::warn!(plugin, error = %e, "plugin reprocess step failed");
    false
}
