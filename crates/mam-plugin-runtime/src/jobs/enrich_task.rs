//! 보강 작업 1건의 실행 — 노드 읽기 → 보강 provider 노드 범위 호출 → 결과 기록 (`jobs/enrich.rs` 의 디스패처가 부른다).
//!
//! 실패 매핑은 자산 실행기(`executor.rs`)와 같다: 일시 오류(timeout·crashed·start·busy·unavailable)는 `retry_later`(시도 +1, 대기 유지,
//! 메모리 백오프)로 두다가 `MAX_ATTEMPTS` 에서 `failed`, 나머지(script_error·output_invalid 등)는 바로 `failed`. 꺼짐·제거·권한 철회는 시도로 세지 않고
//! 대기로 남긴다(잠시 건너뛴다). 정지·일시정지가 호출 오류와 겹치면 작업은 그대로 둔다.

use std::time::{Duration, Instant};

use mam_core::jobs::{JobKind, MAX_ATTEMPTS};
use mam_db::enrich_tasks::{self, EnrichTask, NodeKey};
use mam_plugin_gateway::{EnrichRecord, NodeId, RecordError};
use serde_json::{Value, json};

use super::core::Core;
use super::enrich::State;
use crate::api::{InvokeError, NodeScope, ProviderKind, RunError};

/// 재시도 백오프 상한
const RETRY_CAP: Duration = Duration::from_secs(300);

/// 한 작업을 처리한 뒤의 흐름
pub(super) enum Step {
    Continue,
    /// 정지·일시정지 — 이번 틱은 여기서 끝
    Yield,
}

/// 디스패처가 가져온 작업 1건과 그 이름들
pub(super) struct Work {
    /// 보강 플러그인(E)·provider 와 E 의 `plugin_ref`
    pub plugin: String,
    pub provider: String,
    pub epr: i64,
    pub task: EnrichTask,
    /// 대상 노드의 소유자(구성 플러그인)·구성 provider 이름
    pub owner_plugin: String,
    pub owner_provider: String,
}

fn stopped(core: &Core) -> bool {
    core.halted() || core.queue.is_paused(JobKind::Plugin)
}

/// 이 시각 전에는 다시 시도하지 않는다 — 대기로 남긴 작업이 같은 틱에서 되돌아오지 않게 한다
fn defer(core: &Core, st: &mut State, w: &Work) -> Step {
    st.not_before.insert(
        w.task.task_id,
        Instant::now() + core.tuning().enrich_retry_base,
    );
    Step::Continue
}

fn fail_task(core: &Core, st: &mut State, w: &Work, code: &'static str) -> Step {
    let id = w.task.task_id;
    let r = core.write_installed(&w.plugin, move |tx, now| {
        Ok(enrich_tasks::fail(tx, id, code, now)?)
    });
    st.not_before.remove(&id);
    if let Err(e) = r {
        tracing::warn!(plugin = w.plugin.as_str(), error = %e, "cannot update enrichment task");
        return defer(core, st, w);
    }
    Step::Continue
}

fn backoff(base: Duration, attempts: i64) -> Duration {
    let shift = u32::try_from(attempts.saturating_sub(1).clamp(0, 16)).unwrap_or(16);
    base.saturating_mul(1u32 << shift).min(RETRY_CAP)
}

/// 일시 오류: 시도 +1, 대기 유지. 시도가 한도에 닿으면 `failed`
fn retry(core: &Core, st: &mut State, w: &Work, cause: &'static str) -> Step {
    let id = w.task.task_id;
    let r = core.write_installed(&w.plugin, move |tx, now| {
        Ok(match enrich_tasks::retry_later(tx, id, now)? {
            Some(n) if n >= MAX_ATTEMPTS => {
                enrich_tasks::fail(tx, id, cause, now)?;
                None
            }
            other => other,
        })
    });
    match r {
        Ok(Some(Some(n))) => {
            st.not_before.insert(
                id,
                Instant::now() + backoff(core.tuning().enrich_retry_base, n),
            );
        }
        Ok(_) => {
            st.not_before.remove(&id);
        }
        Err(e) => {
            tracing::warn!(plugin = w.plugin.as_str(), error = %e, "cannot update enrichment task");
            return defer(core, st, w);
        }
    }
    Step::Continue
}

/// 대상 노드가 사라졌다 — 호출하지 않고 `done(node_gone)` 으로 닫는다 (현재 revision 까지, 호출 중 touch 가 오면 다시 대기)
fn close_gone(core: &Core, st: &mut State, w: &Work) -> Step {
    let (id, rev) = (w.task.task_id, w.task.target_revision);
    let r = core.write_installed(&w.plugin, move |tx, now| {
        Ok(enrich_tasks::close_done(tx, id, rev, "node_gone", now)?)
    });
    st.not_before.remove(&id);
    if let Err(e) = r {
        tracing::warn!(plugin = w.plugin.as_str(), error = %e, "cannot close enrichment task");
        return defer(core, st, w);
    }
    Step::Continue
}

fn on_error(core: &Core, st: &mut State, w: &Work, e: RunError) -> Step {
    match e {
        // 꺼짐·제거·권한 철회·provider 사라짐 — 시도로 세지 않는다 (켜지면 REPROCESS·시드가 다시 채운다)
        RunError::Disabled
        | RunError::NotInstalled
        | RunError::UnknownTarget
        | RunError::PermissionDenied(_)
        | RunError::Invoke(InvokeError::Disabled) => defer(core, st, w),
        RunError::Scope(_) => fail_task(core, st, w, "scope_too_large"),
        RunError::Invoke(_) if stopped(core) => Step::Yield,
        RunError::Invoke(ie) => {
            tracing::warn!(
                plugin = w.plugin.as_str(),
                provider = w.provider.as_str(),
                key = ie.key(),
                "enrichment provider failed"
            );
            match ie {
                InvokeError::Timeout => retry(core, st, w, "timeout"),
                InvokeError::Crashed => retry(core, st, w, "crashed"),
                InvokeError::Start(_) => retry(core, st, w, "start"),
                InvokeError::Plugin { ref code, .. } if code == "busy" => {
                    retry(core, st, w, "busy")
                }
                InvokeError::Plugin { ref code, .. } if code == "unavailable" => {
                    retry(core, st, w, "unavailable")
                }
                InvokeError::Script(_) => fail_task(core, st, w, "script_error"),
                InvokeError::Plugin { .. } => fail_task(core, st, w, "plugin_error"),
                InvokeError::NotRegistered(_) => fail_task(core, st, w, "not_registered"),
                InvokeError::Limit(_) => fail_task(core, st, w, "limit"),
                InvokeError::Oversize => fail_task(core, st, w, "oversize"),
                InvokeError::Flood => fail_task(core, st, w, "flood"),
                InvokeError::Protocol(_) => fail_task(core, st, w, "protocol"),
                InvokeError::Init(_) => fail_task(core, st, w, "init_failed"),
                InvokeError::Disabled => defer(core, st, w),
            }
        }
    }
}

fn record(
    core: &Core,
    st: &mut State,
    w: &Work,
    source: &'static str,
    title: &str,
    out: Value,
) -> Step {
    let t = &w.task;
    let rec = EnrichRecord {
        plugin: w.plugin.clone(),
        provider: w.provider.clone(),
        source,
        task_id: t.task_id,
        processed_rev: t.target_revision,
        prev_seasons: t.seasons,
        node_plugin: w.owner_plugin.clone(),
        node_provider: w.owner_provider.clone(),
        key: t.key_path.clone(),
    };
    match core
        .gateway
        .record_enrichment_output(rec, out, core.deadline())
    {
        Ok(r) => {
            st.not_before.remove(&t.task_id);
            if !r.node_gone {
                // 이 제목으로 처리했다 — 같은 제목으로 되돌아온 `Retitled` 가 다시 touch 하지 않게 기억한다 (호출에 보낸 제목, 현재 제목이 아니다)
                core.gateway.enrich_targets().note_processed(
                    NodeId {
                        enricher: (w.epr, t.provider_ref),
                        owner: (t.node_plugin_ref, t.node_provider_ref),
                        key: t.key_path.clone(),
                    },
                    title,
                );
            }
            if r.link_written {
                // 연결이 바뀌면 구성 트리·카드가 다시 읽는다 (구성 기록 알림과 같은 스로틀)
                core.notifier.notify(&w.owner_plugin, &w.owner_provider);
            }
            Step::Continue
        }
        Err(RecordError::NotInstalled | RecordError::TaskGone | RecordError::AssetInactive) => {
            Step::Continue
        }
        Err(RecordError::OutputInvalid(why)) => {
            tracing::warn!(
                plugin = w.plugin.as_str(),
                why,
                "enrichment output rejected"
            );
            fail_task(core, st, w, "output_invalid")
        }
        Err(RecordError::PermissionDenied(_)) => defer(core, st, w),
        Err(RecordError::QuotaExceeded) => fail_task(core, st, w, "quota_exceeded"),
        Err(e @ (RecordError::Busy | RecordError::Db(_))) => {
            if stopped(core) {
                return Step::Yield;
            }
            tracing::warn!(plugin = w.plugin.as_str(), error = %e, "cannot record enrichment output");
            retry(
                core,
                st,
                w,
                if matches!(e, RecordError::Busy) {
                    "busy"
                } else {
                    "db"
                },
            )
        }
    }
}

/// 작업 1건 — 노드가 없으면 호출 없이 닫고, 있으면 제목을 실어 노드 범위로 호출한 뒤 기록한다
pub(super) fn run(core: &Core, st: &mut State, w: &Work) -> Step {
    let spec = match core.invoker.provider(&w.plugin, &w.provider) {
        Ok(s) => s,
        Err(_) => return defer(core, st, w),
    };
    let (ProviderKind::Enrichment, Some(en)) = (spec.kind, spec.enrichment) else {
        return defer(core, st, w);
    };
    let t = &w.task;
    let node = core.read(|c| {
        Ok(enrich_tasks::node_of(
            c,
            NodeKey {
                plugin_ref: t.node_plugin_ref,
                provider_ref: t.node_provider_ref,
                key_path: &t.key_path,
            },
        )?)
    });
    let title = match node {
        Ok(Some((_, title))) => title,
        Ok(None) => return close_gone(core, st, w),
        Err(e) => {
            tracing::warn!(plugin = w.plugin.as_str(), error = %e, "cannot read enrichment node");
            return defer(core, st, w);
        }
    };
    let params = json!({
        "kind": "enrichment",
        "shape": en.target_shape,
        "node": { "key": t.key_path, "title": title, "depth": 1, "attrs": {} },
        "revision": t.target_revision,
    });
    let scope = NodeScope {
        task_id: t.task_id,
        owner_plugin: w.owner_plugin.clone(),
        owner_provider: w.owner_provider.clone(),
        key: t.key_path.clone(),
    };
    match core
        .invoker
        .invoke_enrichment(&w.plugin, &w.provider, scope, params)
    {
        Ok(out) => record(core, st, w, en.source, &title, out),
        Err(e) => on_error(core, st, w, e),
    }
}
