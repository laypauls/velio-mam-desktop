//! 캐시 미스 버퍼 — 게이트웨이 호출 중에는 DB 를 쓰지 않고 메모리에만 모은다. 워커 flush 가 한 트랜잭션으로 기록한다 (명세 §5.7).
//! 한도: 항목 4,096개 / 대기 자산 262,144개 / 플러그인별 하루 새 요청 20,000건 (초과 → 기록하지 않는다).

use std::collections::HashMap;
use std::sync::Mutex;

use mam_db::tmdb::requests::ReqKind;

use super::reqspec::ReqSpec;

pub const MAX_ENTRIES: usize = 4_096;
pub const MAX_WAITING_ASSETS: usize = 262_144;
pub const DAILY_BUDGET: u32 = 20_000;
const DAY_MS: i64 = 86_400_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissOutcome {
    Recorded,
    BudgetExceeded,
    Full,
}

/// flush 가 기록할 항목 하나
#[derive(Debug, Clone, PartialEq)]
pub struct MissEntry {
    pub plugin_id: String,
    pub key: String,
    pub kind: ReqKind,
    /// 요청 `params` JSON
    pub params: String,
    pub priority: i64,
    /// 이 결과를 기다리는 자산 (새로 받기 요청은 비어 있다)
    pub assets: Vec<i64>,
    /// 이 결과를 기다리는 보강 노드 작업 (`plugin_enrich_tasks.task_id` → flush 가 `tmdb_node_waiters` 에 기록)
    pub tasks: Vec<i64>,
}

/// 미스를 기다리는 주체 — 자산(기존) 또는 보강 노드 작업
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Waiter {
    Asset(i64),
    Task(i64),
}

impl MissEntry {
    fn waiting(&self) -> usize {
        self.assets.len() + self.tasks.len()
    }

    /// 대기자를 더한다 — 새로 더해졌으면 `true`
    fn add(&mut self, w: Waiter) -> bool {
        let (list, id) = match w {
            Waiter::Asset(a) => (&mut self.assets, a),
            Waiter::Task(t) => (&mut self.tasks, t),
        };
        if list.contains(&id) {
            return false;
        }
        list.push(id);
        true
    }
}

#[derive(Default)]
struct State {
    pending: HashMap<(String, String), MissEntry>,
    waiting: usize,
    /// 플러그인 → (일 번호, 오늘 받아들인 새 요청 수)
    budget: HashMap<String, (i64, u32)>,
    exceeded: HashMap<String, i64>,
    dropped: u64,
}

pub struct MissBuffer {
    inner: Mutex<State>,
    daily_budget: u32,
}

impl Default for MissBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl MissBuffer {
    pub fn new() -> Self {
        Self::with_budget(DAILY_BUDGET)
    }

    pub fn with_budget(daily_budget: u32) -> Self {
        Self {
            inner: Mutex::new(State::default()),
            daily_budget,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn push(&self, e: MissEntry, waiter: Waiter, now_ms: i64) -> MissOutcome {
        let day = now_ms.div_euclid(DAY_MS);
        let mut guard = self.lock();
        let s = &mut *guard;
        let id = (e.plugin_id.clone(), e.key.clone());
        if let Some(existing) = s.pending.get_mut(&id) {
            if existing.add(waiter) {
                s.waiting += 1;
            }
            return MissOutcome::Recorded;
        }
        let full = s.pending.len() >= MAX_ENTRIES || s.waiting >= MAX_WAITING_ASSETS;
        if full {
            s.dropped += 1;
            return MissOutcome::Full;
        }
        let slot = s.budget.entry(e.plugin_id.clone()).or_insert((day, 0));
        if slot.0 != day {
            *slot = (day, 0);
        }
        if slot.1 >= self.daily_budget {
            let first = s.exceeded.insert(e.plugin_id.clone(), day) != Some(day);
            if first {
                tracing::warn!(plugin_id = %e.plugin_id, "tmdb daily request budget exceeded");
            }
            return MissOutcome::BudgetExceeded;
        }
        slot.1 += 1;
        let mut e = e;
        e.assets.clear();
        e.tasks.clear();
        e.add(waiter);
        s.waiting += 1;
        s.pending.insert(id, e);
        MissOutcome::Recorded
    }

    fn new_entry(plugin_id: &str, spec: &ReqSpec) -> MissEntry {
        MissEntry {
            plugin_id: plugin_id.to_owned(),
            key: spec.key.clone(),
            kind: spec.kind,
            params: spec.params.clone(),
            priority: spec.priority,
            assets: vec![],
            tasks: vec![],
        }
    }

    /// 캐시 미스 — 대기 자산 `asset_id` 와 함께 기록한다 (같은 키는 한 항목, 자산만 늘어난다)
    pub fn push_miss(
        &self,
        plugin_id: &str,
        spec: &ReqSpec,
        asset_id: i64,
        now_ms: i64,
    ) -> MissOutcome {
        self.push(
            Self::new_entry(plugin_id, spec),
            Waiter::Asset(asset_id),
            now_ms,
        )
    }

    /// 캐시 미스 — 보강 노드 작업 `task_id` (`plugin_enrich_tasks`)가 기다린다. `plugin_id` 는 메타 소유자(보강 플러그인)이며
    /// flush 가 `tmdb_node_waiters` 에 기록한다 (같은 키는 한 항목, 작업만 늘어난다). 한도·예산은 자산 미스와 같다
    pub fn push_task_miss(
        &self,
        plugin_id: &str,
        spec: &ReqSpec,
        task_id: i64,
        now_ms: i64,
    ) -> MissOutcome {
        self.push(
            Self::new_entry(plugin_id, spec),
            Waiter::Task(task_id),
            now_ms,
        )
    }

    /// 새로 받기(stale 갱신) — `spec` 은 `ReqSpec::refreshed()` 결과, `asset_id` 는 이 갱신을 부른 자산이다(그룹 판정 근거).
    /// 결과가 와도 재처리하지 않는다
    pub fn push_refresh(
        &self,
        plugin_id: &str,
        spec: &ReqSpec,
        asset_id: i64,
        now_ms: i64,
    ) -> MissOutcome {
        self.push_miss(plugin_id, spec, asset_id, now_ms)
    }

    /// 모아 둔 항목을 모두 꺼낸다
    pub fn drain(&self) -> Vec<MissEntry> {
        let mut s = self.lock();
        s.waiting = 0;
        s.pending.drain().map(|(_, e)| e).collect()
    }

    pub fn len(&self) -> usize {
        self.lock().pending.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// 한도 때문에 버린 새 항목 수 (누적, 진단용)
    pub fn dropped(&self) -> u64 {
        self.lock().dropped
    }

    /// 오늘 하루 상한을 넘겨 기록하지 못한 적이 있는가 (상태 `budgetExceeded`)
    pub fn budget_exceeded(&self, plugin_id: &str, now_ms: i64) -> bool {
        self.lock().exceeded.get(plugin_id) == Some(&now_ms.div_euclid(DAY_MS))
    }

    /// 철회·제거 — 이 플러그인의 대기 항목을 버린다
    pub fn forget_plugin(&self, plugin_id: &str) {
        let mut s = self.lock();
        let before: usize = s.pending.values().map(MissEntry::waiting).sum();
        s.pending.retain(|(p, _), _| p != plugin_id);
        let after: usize = s.pending.values().map(MissEntry::waiting).sum();
        s.waiting = s.waiting.saturating_sub(before - after);
    }
}

impl MissBuffer {
    /// flush 가 DB 에 쓰지 못했을 때 꺼냈던 항목을 되돌린다 (한도·예산은 이미 통과한 항목이라 다시 세지 않는다)
    pub fn restore(&self, entries: Vec<MissEntry>) {
        let mut guard = self.lock();
        let s = &mut *guard;
        for e in entries {
            let id = (e.plugin_id.clone(), e.key.clone());
            match s.pending.get_mut(&id) {
                Some(existing) => {
                    for a in e.assets {
                        s.waiting += usize::from(existing.add(Waiter::Asset(a)));
                    }
                    for t in e.tasks {
                        s.waiting += usize::from(existing.add(Waiter::Task(t)));
                    }
                }
                None => {
                    s.waiting += e.waiting();
                    s.pending.insert(id, e);
                }
            }
        }
    }
}
