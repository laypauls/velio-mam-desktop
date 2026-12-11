//! TMDB 워커 (명세 §5.6·§17.4) — 제품 스레드 2개(`TmdbWorker`). 단계는 모두 `WorkerCore` 의 공개 메서드라 시험이 스레드 없이 결정적으로 돌린다.
//!
//! ① `flush` 미스 버퍼 → 요청·대기 자산 / ② `promote` 정착·게이트·그룹 판정 → `queued` / ③ `fetch_one` 조회 1건 /
//! ④ 포스터(③ 안, kind `poster`) / ⑤ `consume_waiters` 결과가 들어온 키의 대기 자산 재대기 / ⑥ `cleanup` 만료 정리 / ⑦ `repair` 보수.
//! **게이트가 닫혀 있거나 그룹 판정이 실패하면 HTTP 를 부르지 않는다**(승격 ②와 조회 ③ 직전 모두 확인).
//! 일시정지 중에는 ③⑤ 를 멈추고 ①②⑥ 은 계속한다(로컬 작업). 로그에는 키·쿼리 원문·URL 을 남기지 않는다.

mod cleanup;
mod consume;
mod execute;
mod fetch;
mod flush;
mod node_requeue;
mod promote;
mod repair;
mod threads;
mod tuning;

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use mam_db::{DbError, Priority};

pub use cleanup::CleanupReport;
pub use fetch::FetchOutcome;
pub use flush::FlushReport;
pub use node_requeue::{DbNodeRequeue, NoNodeRequeue, NodeRequeue};
pub use promote::PromoteReport;
pub use repair::RepairReport;
pub use threads::TmdbWorker;
pub use tuning::WorkerTuning;

use super::client::TmdbClient;
use super::{GroupScopeProbe, MetaTargets, TmdbShared};

/// 재대기 거부 이유 (자산·노드 공통)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequeueError {
    /// 대기 작업이 상한 이상 — 나중에 다시
    Backpressure,
    Failed,
}

pub trait AssetRequeue: Send + Sync {
    /// 플러그인의 모든 구성 provider 에서 `done` 작업을 다시 대기시킨다 (재처리 priority = 90)
    fn requeue(&self, plugin_id: &str, assets: &[i64]) -> Result<usize, RequeueError>;
}

pub struct TmdbWorkerDeps {
    pub shared: TmdbShared,
    pub scope: Arc<dyn GroupScopeProbe>,
    pub requeue: Arc<dyn AssetRequeue>,
    /// 캐시 도착 시 노드 대기 작업 재대기 (`NoNodeRequeue` = 배선 없음)
    pub node_requeue: Arc<dyn NodeRequeue>,
    /// 메타 소유자 → 대상 구성 트리 (보수 패스가 훑는다. `SelfTargets` = 레거시)
    pub targets: Arc<dyn MetaTargets>,
    /// 작업 일시정지 (`JobQueue::is_paused(JobKind::Plugin) || paused_all()` 주입)
    pub paused: Arc<dyn Fn() -> bool + Send + Sync>,
    /// 결과를 저장한 뒤 플러그인 id 로 알린다 (UI 이벤트)
    pub on_change: Arc<dyn Fn(&str) + Send + Sync>,
    pub tuning: WorkerTuning,
}

#[derive(Default)]
pub(crate) struct CoreState {
    /// 연속 오프라인 횟수와 다음 시도 시각
    pub offline_streak: u32,
    pub offline_until: i64,
    /// 결과가 들어와 대기 자산을 소비할 키 → 소비 시각(ms)
    pub consume: BTreeMap<(i64, String), i64>,
    /// 보수 패스 커서 ((메타 소유자 plugin_ref, 노드 소유자 plugin_ref) → 마지막 linked 키 / 시즌 키)
    pub repair_linked: HashMap<(i64, i64), (i64, String)>,
    pub repair_season: HashMap<(i64, i64), (i64, String)>,
    pub last_flush: i64,
    pub last_promote: i64,
    pub last_cleanup: i64,
    pub last_repair: i64,
    pub started: bool,
}

pub struct WorkerCore {
    pub(crate) s: TmdbShared,
    pub(crate) scope: Arc<dyn GroupScopeProbe>,
    pub(crate) requeue: Arc<dyn AssetRequeue>,
    pub(crate) node_requeue: Arc<dyn NodeRequeue>,
    pub(crate) targets: Arc<dyn MetaTargets>,
    pub(crate) paused: Arc<dyn Fn() -> bool + Send + Sync>,
    pub(crate) on_change: Arc<dyn Fn(&str) + Send + Sync>,
    pub(crate) t: WorkerTuning,
    pub(crate) client: TmdbClient,
    pub(crate) state: Mutex<CoreState>,
    stop: AtomicBool,
    signal: (Mutex<bool>, Condvar),
    repair_now: AtomicBool,
}

impl WorkerCore {
    pub fn new(deps: TmdbWorkerDeps) -> Arc<Self> {
        let client = TmdbClient::new(
            Arc::clone(&deps.shared.http),
            Arc::clone(&deps.shared.clock),
        );
        Arc::new(Self {
            s: deps.shared,
            scope: deps.scope,
            requeue: deps.requeue,
            node_requeue: deps.node_requeue,
            targets: deps.targets,
            paused: deps.paused,
            on_change: deps.on_change,
            t: deps.tuning,
            client,
            state: Mutex::new(CoreState::default()),
            stop: AtomicBool::new(false),
            signal: (Mutex::new(false), Condvar::new()),
            repair_now: AtomicBool::new(false),
        })
    }

    pub(crate) fn st(&self) -> std::sync::MutexGuard<'_, CoreState> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(crate) fn now(&self) -> i64 {
        self.s.clock.now_ms()
    }

    pub(crate) fn is_paused(&self) -> bool {
        (self.paused)()
    }

    pub(crate) fn lang(&self) -> &'static str {
        super::language::from_app(&(self.s.app_language)())
    }

    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// 전역 오프라인 표지 (상태 `network: "offline"`)
    pub fn offline(&self) -> bool {
        self.st().offline_until > self.now()
    }

    /// 동의·키 변경 직후 보수 패스를 앞당긴다
    pub fn kick_repair(&self) {
        self.repair_now.store(true, Ordering::SeqCst);
        self.wake();
    }

    pub fn wake(&self) {
        *self.signal.0.lock().unwrap_or_else(|p| p.into_inner()) = true;
        self.signal.1.notify_all();
    }

    fn sleep(&self, d: Duration) {
        let guard = self.signal.0.lock().unwrap_or_else(|p| p.into_inner());
        let (mut g, _) = self
            .signal
            .1
            .wait_timeout_while(guard, d, |woken| !*woken && !self.stopped())
            .unwrap_or_else(|p| p.into_inner());
        *g = false;
    }

    /// 쓰기 스레드 호출 공통 — 마감을 두고 Low 우선순위로 실행한다
    pub(crate) fn write_low<T: Send + 'static>(
        &self,
        wait: Duration,
        f: impl FnOnce(&mut rusqlite::Connection) -> Result<T, DbError> + Send + 'static,
    ) -> Result<T, mam_db::PoolError> {
        self.s
            .pool
            .write_until(Priority::Low, std::time::Instant::now() + wait, f)
    }

    /// plugin_ref → plugin_id (레지스트리 전체 — 작은 표)
    pub(crate) fn plugin_names(&self) -> HashMap<i64, String> {
        self.s
            .pool
            .read(|c| Ok(mam_db::plugin_registry::all(c)?))
            .map(|v| v.into_iter().collect())
            .unwrap_or_default()
    }

    /// 한 번 도는 유지 작업 — 주기가 된 단계만 실행한다 (스레드 0 이 호출)
    pub fn maintenance(&self) {
        let now = self.now();
        let (do_flush, do_promote, do_cleanup, do_repair, first) = {
            let mut st = self.st();
            let first = !st.started;
            st.started = true;
            let flush = now - st.last_flush >= self.t.flush_every_ms
                || self.s.miss.len() >= self.t.flush_max;
            let promote = now - st.last_promote >= self.t.promote_every_ms;
            let cleanup = first || now - st.last_cleanup >= self.t.cleanup_every_ms;
            let repair = first
                || self.repair_now.swap(false, Ordering::SeqCst)
                || now - st.last_repair >= self.t.repair_every_ms;
            if flush {
                st.last_flush = now;
            }
            if promote {
                st.last_promote = now;
            }
            if cleanup {
                st.last_cleanup = now;
            }
            if repair {
                st.last_repair = now;
            }
            (flush, promote, cleanup, repair, first)
        };
        if first {
            self.sweep_boot();
        }
        if do_flush && !self.s.miss.is_empty() {
            self.flush();
        }
        if do_promote {
            self.promote();
        }
        if do_cleanup {
            self.cleanup();
        }
        if do_repair {
            self.repair();
        }
        self.consume_waiters();
    }

    /// 한 번의 결정적 진행 (시험·부팅 직후) — flush → promote → 조회 가능한 만큼 → 대기 소비
    pub fn tick(&self) -> usize {
        self.flush();
        self.promote();
        let mut fetched = 0;
        while matches!(self.fetch_one(), FetchOutcome::Handled { .. }) && fetched < 10_000 {
            fetched += 1;
        }
        self.consume_waiters();
        fetched
    }

    fn run(self: &Arc<Self>, index: usize) {
        while !self.stopped() {
            if index == 0 {
                self.maintenance();
            }
            match self.fetch_one() {
                FetchOutcome::Handled { .. } => {}
                FetchOutcome::Throttled(wait) => self.sleep(wait.min(Duration::from_secs(1))),
                FetchOutcome::Idle | FetchOutcome::Paused => self.sleep(Duration::from_millis(500)),
            }
        }
    }
}
