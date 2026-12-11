//! 보강 디스패처 (명세 §3.4) — `plugin_enrich_tasks`(구성 노드 단위 작업)를 1개 스레드(`mam-plugin-enrich`), 동시 호출 1로 처리한다.
//!
//! **양보 순서**: 검색·UI > 스캔 계열 > 구성 > 보강. `JobKind::Plugin` 일시정지·스캔 계열 작업이 바쁨(`feed` 와 같은 판정)·플러그인 작업(구성 포함)이
//! 남아 있으면 쉰다. 한 틱 = 시드 점검 → 재처리 표지 → (남은 일이 없으면 하우스키핑) → 켜진 보강자의 대기 작업 최대 20건(우선순위·task_id 순).
//! touch 가 깨우되(최선 노력 Condvar) 5초마다 한 번 돈다. 정지 신호는 작업 사이에서 듣는다.
//!
//! **시드**: 켜진 `(보강자, 대상 구성)` 쌍이 새로 생기면(처음 켜짐·대상 구성 켜짐) 대상 구성의 1단 노드 key 를 키셋 페이지(5,000)로 읽어
//! `seed_insert`(없는 행만)로 작업을 만든다 — 한 쌍당 한 번만 돌고, 쌍이 사라졌다 다시 생기면 다시 돈다. 레지스트리가 낡아 touch 가 빠져도 이 패스가 채운다.
//! **차단기**: 호출은 런타임의 `invoke_on`(`after_invoke_error`)을 지나므로 보강 플러그인 E 만 자동 비활성된다.

use std::collections::{HashMap, HashSet};
use std::io;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

use mam_core::jobs::JobKind;
use mam_db::enrich_tasks::{
    Enricher, SEED_BATCH, fetch_pending_for_provider, priority, seed_insert, seed_keys_page,
};
use mam_db::plugin_registry;
use mam_db::plugin_tasks::kind_busy;
use mam_plugin_gateway::{EnricherDecl, TreeDecl};
use mam_plugin_manifest::source_def;

use super::core::{Core, put_err};
use super::enrich_task::{Step, Work, run as run_task};
use super::feed::scan_family_busy;
use super::{housekeeping, reprocess};

/// 보강 디스패처가 틱 사이에 들고 있는 메모리 상태
#[derive(Default)]
pub(super) struct State {
    /// 시드를 끝낸 `(보강 플러그인, provider, 대상 플러그인, 대상 provider)` 쌍
    seeded: HashSet<(String, String, String, String)>,
    /// 보강 플러그인별로 이미 touch 한 재처리 표지의 `since`
    reprocessed: HashMap<String, i64>,
    /// 작업 id → 이 시각 전에는 다시 시도하지 않는다 (일시 오류 백오프·잠시 건너뛴 작업)
    pub(super) not_before: HashMap<i64, Instant>,
}

/// 한 틱의 결과
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tick {
    /// 한 배치를 다 채웠다 — 바로 이어 돈다
    More,
    /// 처리할 일이 없다 — 깨움 신호나 점검 간격까지 쉰다
    Idle,
    /// 비켜 주거나 정지 신호를 받았다 — 점검 간격만큼 쉰다(깨움 신호는 무시)
    Yield,
}

pub(super) fn spawn(core: Arc<Core>, state: Arc<Mutex<State>>) -> io::Result<JoinHandle<()>> {
    std::thread::Builder::new()
        .name("mam-plugin-enrich".into())
        .spawn(move || run(&core, &state))
}

fn run(core: &Core, state: &Mutex<State>) {
    let targets = core.gateway.enrich_targets();
    loop {
        if core.halted() {
            return;
        }
        let t = core.tuning();
        let tick = {
            let mut st = state.lock().unwrap_or_else(|p| p.into_inner());
            tick(core, &mut st)
        };
        match tick {
            Tick::More => {
                // 쓰기 스레드를 다른 쓰기에 양보한다
                if core.stopper.sleep(t.feed_busy_pause) {
                    return;
                }
            }
            Tick::Idle => {
                targets.wait(t.enrich_idle);
            }
            Tick::Yield => {
                if core.stopper.sleep(t.enrich_idle) {
                    return;
                }
            }
        }
    }
}

/// 비켜 줄 때인가 — 플러그인 작업 일시정지 / 스캔 계열 바쁨 / 플러그인 작업(구성 포함) 대기·실행 중
fn should_yield(core: &Core) -> bool {
    if core.queue.is_paused(JobKind::Plugin) || scan_family_busy(core) {
        return true;
    }
    core.read(|c| Ok(kind_busy(c, JobKind::Plugin.as_str())?))
        .unwrap_or_else(|e| {
            tracing::warn!(error = %e, "enrichment plugin-busy check failed");
            false
        })
}

/// 한 틱. 시험은 `PluginJobs::enrich_tick` 으로 스레드 없이 결정적으로 돈다
pub(super) fn tick(core: &Core, st: &mut State) -> Tick {
    if core.halted() || should_yield(core) {
        return Tick::Yield;
    }
    let t = core.tuning();
    let now = Instant::now();
    st.not_before.retain(|_, at| *at > now);
    let pairs = core.gateway.enrich_targets().active_pairs();
    seed(core, st, &pairs);
    // 보강자(플러그인) 목록 — 게이트: 켜짐 ∧ 상태 Ok ∧ 원천 권한 허용(= 호출자가 보는 현재 권한)
    let mut dispatchable: Vec<EnricherDecl> = Vec::new();
    for (e, _) in &pairs {
        let gated =
            source_def(e.source).is_some_and(|d| core.invoker.allows(&e.plugin, d.permission));
        if gated
            && !dispatchable
                .iter()
                .any(|d| d.plugin == e.plugin && d.provider == e.provider)
        {
            dispatchable.push(e.clone());
        }
    }
    for plugin in dispatchable
        .iter()
        .map(|e| e.plugin.as_str())
        .collect::<std::collections::BTreeSet<_>>()
    {
        reprocess::run_enrich(core, &t, plugin, &mut st.reprocessed);
    }
    let work = collect(core, st, &t, &dispatchable);
    if work.is_empty() {
        housekeeping::run_enrich(core, &t);
        return Tick::Idle;
    }
    let full = i64::try_from(work.len()).is_ok_and(|n| n >= t.enrich_batch);
    for w in &work {
        // 작업 사이에서 정지·일시정지·구성 작업 도착을 듣는다
        if core.halted() || should_yield(core) {
            return Tick::Yield;
        }
        if let Step::Yield = run_task(core, st, w) {
            return Tick::Yield;
        }
    }
    if full { Tick::More } else { Tick::Idle }
}

/// 보강자마다 대기 작업을 가져온다 (최대 `enrich_batch` 건, 백오프 중인 작업은 건너뛴다). 읽기 한 번에 이름까지 푼다
fn collect(
    core: &Core,
    st: &State,
    t: &super::core::JobsTuning,
    enrichers: &[EnricherDecl],
) -> Vec<Work> {
    let skip = &st.not_before;
    // 백오프 중인 작업이 앞을 막지 않게 그 수만큼 더 가져온다
    let extra = i64::try_from(skip.len()).unwrap_or(0).min(180);
    let (batch, limit) = (t.enrich_batch, t.enrich_batch + extra);
    let r = core.read(|c| {
        let mut out: Vec<Work> = Vec::new();
        let plugins = plugin_registry::all(c)?;
        for e in enrichers {
            if i64::try_from(out.len()).is_ok_and(|n| n >= batch) {
                break;
            }
            let Some(epr) = plugin_registry::lookup(c, &e.plugin)? else {
                continue;
            };
            let Some(evr) = plugin_registry::lookup_provider(c, epr, &e.provider)? else {
                continue;
            };
            let tasks = fetch_pending_for_provider(c, epr, evr, limit)?;
            for task in tasks.into_iter().filter(|t| !skip.contains_key(&t.task_id)) {
                if i64::try_from(out.len()).is_ok_and(|n| n >= batch) {
                    break;
                }
                let Some((_, owner_plugin)) =
                    plugins.iter().find(|(r, _)| *r == task.node_plugin_ref)
                else {
                    continue;
                };
                let Some((_, owner_provider)) =
                    plugin_registry::providers(c, task.node_plugin_ref)?
                        .into_iter()
                        .find(|(r, _)| *r == task.node_provider_ref)
                else {
                    continue;
                };
                out.push(Work {
                    plugin: e.plugin.clone(),
                    provider: e.provider.clone(),
                    epr,
                    task,
                    owner_plugin: owner_plugin.clone(),
                    owner_provider,
                });
            }
        }
        Ok(out)
    });
    r.unwrap_or_else(|e| {
        tracing::warn!(error = %e, "cannot fetch enrichment tasks");
        Vec::new()
    })
}

/// 새로 켜진 `(보강자, 대상 구성)` 쌍의 작업을 만든다 — 끝난 쌍은 건너뛰고, 사라진 쌍은 잊는다(다시 생기면 다시 돈다)
fn seed(core: &Core, st: &mut State, pairs: &[(EnricherDecl, TreeDecl)]) {
    let key = |e: &EnricherDecl, t: &TreeDecl| {
        (
            e.plugin.clone(),
            e.provider.clone(),
            t.plugin.clone(),
            t.provider.clone(),
        )
    };
    let live: HashSet<_> = pairs.iter().map(|(e, t)| key(e, t)).collect();
    st.seeded.retain(|k| live.contains(k));
    for (e, t) in pairs {
        if st.seeded.contains(&key(e, t)) {
            continue;
        }
        if core.halted() {
            return;
        }
        if seed_pair(core, e, t) {
            st.seeded.insert(key(e, t));
            core.gateway.enrich_targets().wake();
        }
    }
}

/// 한 쌍의 시드. 대상 구성의 1단 노드를 끝까지 훑었으면 `true`
fn seed_pair(core: &Core, e: &EnricherDecl, t: &TreeDecl) -> bool {
    let (ep, ev, tp, tv) = (
        e.plugin.clone(),
        e.provider.clone(),
        t.plugin.clone(),
        t.provider.clone(),
    );
    let refs = core.write_installed(&e.plugin, move |tx, _| {
        let epr = plugin_registry::ensure(tx, &ep).map_err(put_err)?;
        let evr = plugin_registry::ensure_provider(tx, epr, &ev)?;
        let tree = match plugin_registry::lookup(tx, &tp)? {
            Some(npr) => plugin_registry::lookup_provider(tx, npr, &tv)?.map(|nvr| (npr, nvr)),
            None => None,
        };
        Ok((epr, evr, tree))
    });
    let (epr, evr, tree) = match refs {
        Ok(Some(r)) => r,
        Ok(None) => return false, // 보강자가 제거됐다 — 레지스트리가 곧 따라온다
        Err(err) => {
            tracing::warn!(plugin = e.plugin.as_str(), error = %err, "enrichment seed setup failed");
            return false;
        }
    };
    let Some((npr, nvr)) = tree else {
        return true; // 대상 구성에 아직 노드가 없다 — 이후 노드는 구성 기록의 touch 가 만든다
    };
    let enricher = Enricher {
        plugin_ref: epr,
        provider_ref: evr,
    };
    let mut after = String::new();
    loop {
        if core.halted() {
            return false;
        }
        let page_after = after.clone();
        let keys = match core.read(|c| Ok(seed_keys_page(c, npr, nvr, &page_after, SEED_BATCH)?)) {
            Ok(k) => k,
            Err(err) => {
                tracing::warn!(plugin = e.plugin.as_str(), error = %err, "enrichment seed read failed");
                return false;
            }
        };
        let Some(last) = keys.last().cloned() else {
            return true;
        };
        let full = i64::try_from(keys.len()).is_ok_and(|n| n >= SEED_BATCH);
        let inserted = core.write_installed(&e.plugin, move |tx, now| {
            Ok(seed_insert(
                tx,
                enricher,
                npr,
                nvr,
                &keys,
                priority::BULK,
                now,
            )?)
        });
        if let Err(err) = inserted {
            tracing::warn!(plugin = e.plugin.as_str(), error = %err, "enrichment seed write failed");
            return false;
        }
        if !full {
            return true;
        }
        after = last;
        // 쓰기 스레드를 다른 쓰기에 양보하고 정지 신호를 듣는다
        if core.stopper.sleep(core.tuning().feed_busy_pause) {
            return false;
        }
    }
}
