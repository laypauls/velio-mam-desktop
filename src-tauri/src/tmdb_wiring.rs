//! TMDB 배선 (명세 §10.1) — 코어 부품을 제품 구현(키 원천·구성 manifest 값·재대기·HTTP·이미지)에 연결한다. `lib.rs` 와 시험이 같은 [`build`] 를 쓴다.
//!
//! 순서가 중요하다: 게이트웨이의 권한 레지스트리 핸들(`grants_handle`)로 서비스의 게이트 판정을 만든 **뒤** `set_meta` 로 서비스를 연결한다
//! (게이트웨이는 `PluginRuntime::boot` 안에서 이미 만들어졌다). 동의는 부팅 때 DB 에서 읽어 메모리에 둔다 — 요청은 동의·키·권한이 모두 있어야 나간다.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mam_ai::external::cli::UrlOpener;
use mam_core::SharedClock;
use mam_core::plugin_files::PluginDataLayout;
use mam_core::plugin_files::images::{ImageFetcher, ImageLimits, PluginImageStore};
use mam_core::plugin_struct::{StructParams, StructService};
use mam_core::tmdb::{
    ApiKey, AssetRequeue, DbGroupScope, DbNodeRequeue, Limiter, MetaTargets, MissBuffer,
    NodeRequeue, RequeueError, StructParamsSource, TmdbGate, TmdbHttp, TmdbImageSource,
    TmdbKeySource, TmdbService, TmdbShared, TmdbWorker, TmdbWorkerDeps, WorkerCore, WorkerTuning,
};
use mam_db::DbPool;
use mam_plugin_runtime::{
    EnrichTargets, Permission, PluginJobs, PluginRuntime, TMDB_API_KEY_SECRET,
};

use crate::ai::EventSink;
use crate::struct_dto::resolve_params;
use crate::tmdb_api::{REQUEUE_PRIORITY, TmdbApi, TmdbApiDeps};
use crate::tmdb_notify::TmdbNotifier;
use crate::tmdb_scope::ScopeNotifier;

/// 키 읽기 캐시 수명 — 게이트가 미스마다(첫 실행 수천 건) 키를 읽으므로 설정 파일 stat 을 줄인다. 키를 고치면 이 시간 안에 반영된다
pub const KEY_TTL: Duration = Duration::from_secs(2);
/// 앱 언어 읽기 캐시 수명 (설정을 DB 에서 읽는다)
pub const LANGUAGE_TTL: Duration = Duration::from_secs(5);

/// 문자열 키별 값을 `ttl` 동안 기억한다 — 시계는 주입(시험)
pub struct TtlMap<V> {
    ttl: Duration,
    now: Arc<dyn Fn() -> Instant + Send + Sync>,
    map: Mutex<HashMap<String, (Instant, V)>>,
}

impl<V: Clone> TtlMap<V> {
    pub fn new(ttl: Duration) -> Self {
        Self::with_clock(ttl, Arc::new(Instant::now))
    }

    pub fn with_clock(ttl: Duration, now: Arc<dyn Fn() -> Instant + Send + Sync>) -> Self {
        Self {
            ttl,
            now,
            map: Mutex::new(HashMap::new()),
        }
    }

    /// 만료 전이면 기억한 값, 아니면 `load` 로 읽어 기억한다 (`load` 는 락 밖에서 실행)
    pub fn get_or(&self, key: &str, load: impl FnOnce() -> V) -> V {
        let now = (self.now)();
        if let Some((at, v)) = self.map.lock().unwrap_or_else(|p| p.into_inner()).get(key)
            && now.saturating_duration_since(*at) < self.ttl
        {
            return v.clone();
        }
        let v = load();
        self.map
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(key.to_owned(), (now, v.clone()));
        v
    }
}

type KeyFn = Arc<dyn Fn(&str) -> Option<ApiKey> + Send + Sync>;

/// 제품 키 원천 — 플러그인 설정 파일의 비밀(`tmdbApiKey`)을 짧게 캐시한다. 값은 `ApiKey`(Debug 에 값 없음, drop 시 지움)로만 오간다
pub struct CachedKeys {
    source: KeyFn,
    cache: TtlMap<Option<ApiKey>>,
}

impl CachedKeys {
    pub fn new(source: KeyFn, cache: TtlMap<Option<ApiKey>>) -> Self {
        Self { source, cache }
    }

    /// 게이트웨이의 설정 저장소(`secret`)에서 읽는 제품 구성
    pub fn from_runtime(rt: &PluginRuntime) -> Self {
        Self::from_runtime_with(rt, KEY_TTL)
    }

    /// [`from_runtime`](Self::from_runtime) 와 같되 캐시 수명을 고른다 (시험은 0 — 파일을 매번 읽는다)
    pub fn from_runtime_with(rt: &PluginRuntime, ttl: Duration) -> Self {
        let gw = rt.gateway();
        let source: KeyFn = Arc::new(move |id| {
            gw.settings()
                .secret(id, TMDB_API_KEY_SECRET)
                .ok()
                .flatten()
                .map(|v| ApiKey::new(v.expose()))
        });
        Self::new(source, TtlMap::new(ttl))
    }
}

impl TmdbKeySource for CachedKeys {
    fn key(&self, plugin_id: &str) -> Option<ApiKey> {
        self.cache.get_or(plugin_id, || (self.source)(plugin_id))
    }
}

/// 전송 범위 판정이 쓰는 구성 provider 의 manifest 값 — 실행 가능한(활성·Ok) 플러그인의 구성 provider 만
pub struct ManifestParams {
    runtime: Arc<PluginRuntime>,
}

impl ManifestParams {
    pub fn new(runtime: Arc<PluginRuntime>) -> Self {
        Self { runtime }
    }
}

impl StructParamsSource for ManifestParams {
    fn providers(&self, plugin_id: &str) -> Vec<(String, StructParams)> {
        self.runtime
            .structure_provider_ids(plugin_id)
            .into_iter()
            .filter_map(|id| resolve_params(&self.runtime, plugin_id, &id).map(|p| (id, p)))
            .collect()
    }
}

/// 워커의 재대기 요청 → `PluginJobs::requeue_assets` (모든 구성 provider 의 `done` 작업)
pub struct JobsRequeue(pub Arc<PluginJobs>);

impl AssetRequeue for JobsRequeue {
    fn requeue(&self, plugin_id: &str, assets: &[i64]) -> Result<usize, RequeueError> {
        self.0
            .requeue_assets(plugin_id, assets, REQUEUE_PRIORITY)
            .map_err(|e| match e {
                mam_plugin_runtime::RequeueError::Backpressure => RequeueError::Backpressure,
                other => {
                    tracing::debug!(error = %other, "tmdb requeue failed");
                    RequeueError::Failed
                }
            })
    }
}

/// 노드 대기 작업 재대기(`CACHE_ARRIVED` touch) + 보강 디스패처 깨움 — 캐시가 도착하면 5초 점검을 기다리지 않고 바로 다시 호출한다
pub struct WakingNodeRequeue {
    inner: DbNodeRequeue,
    targets: Arc<EnrichTargets>,
}

impl NodeRequeue for WakingNodeRequeue {
    fn requeue_tasks(&self, task_ids: &[i64]) -> Result<usize, RequeueError> {
        let r = self.inner.requeue_tasks(task_ids);
        if r.as_ref().is_ok_and(|n| *n > 0) {
            self.targets.wake();
        }
        r
    }
}

/// 표시 언어 코드 읽기 (`ko`·`en` …) — 설정을 읽지 못하면 `en`. DB 읽기를 [`LANGUAGE_TTL`] 동안 기억한다
pub fn cached_language(
    read: impl Fn() -> String + Send + Sync + 'static,
) -> Arc<dyn Fn() -> String + Send + Sync> {
    let cache = TtlMap::new(LANGUAGE_TTL);
    Arc::new(move || cache.get_or("language", &read))
}

pub struct TmdbDeps {
    pub pool: Arc<DbPool>,
    pub clock: SharedClock,
    /// `MAMData/plugin-data`
    pub plugin_data_root: PathBuf,
    pub runtime: Arc<PluginRuntime>,
    pub jobs: Arc<PluginJobs>,
    pub structs: Arc<StructService>,
    pub sink: Arc<dyn EventSink>,
    pub http: Arc<dyn TmdbHttp>,
    pub fetcher: Arc<dyn ImageFetcher>,
    pub opener: Arc<dyn UrlOpener>,
    pub keys: Arc<dyn TmdbKeySource>,
    pub app_language: Arc<dyn Fn() -> String + Send + Sync>,
    pub paused: Arc<dyn Fn() -> bool + Send + Sync>,
    pub tuning: WorkerTuning,
    /// `tmdb://changed` 스로틀 간격 — 제품은 `tmdb_notify::NOTIFY_GAP`
    pub notify_gap: Duration,
}

/// 제품은 `api`·`scope`·`worker` 만 쓴다 — 나머지는 시험이 읽는다
#[allow(dead_code)]
pub struct TmdbStack {
    pub service: Arc<TmdbService>,
    pub api: Arc<TmdbApi>,
    pub scope: Arc<ScopeNotifier>,
    pub notifier: Arc<TmdbNotifier>,
    pub core: Option<Arc<WorkerCore>>,
    /// 제품에서만 있다 — 종료 시 `PluginJobs::stop` 앞에서 `stop()`
    pub worker: Option<Arc<TmdbWorker>>,
    pub images: Arc<PluginImageStore>,
}

/// 서비스·워커·IPC 본문을 만든다. `spawn_threads = false` 면 스레드 없이 `WorkerCore` 만 만든다(시험이 `tick()` 으로 결정적으로 돌린다)
pub fn build(d: TmdbDeps, spawn_threads: bool) -> TmdbStack {
    let gateway = d.runtime.gateway();
    let grants_handle = gateway.grants_handle();
    let images = Arc::new(PluginImageStore::new(
        Arc::clone(&d.pool),
        Arc::clone(&d.clock),
        PluginDataLayout::new(d.plugin_data_root.clone()),
        Arc::clone(&d.fetcher),
        ImageLimits::default(),
    ));
    if !images.sources().register(Arc::new(TmdbImageSource)) {
        tracing::error!("cannot register the tmdb image source");
    }
    let gate = Arc::new(TmdbGate::new(Arc::clone(&d.keys)));
    if let Err(e) = gate.load(&d.pool) {
        tracing::warn!(error = %e, "cannot read tmdb consent; lookups stay closed until it is given again");
    }
    let shared = TmdbShared {
        pool: Arc::clone(&d.pool),
        clock: Arc::clone(&d.clock),
        http: Arc::clone(&d.http),
        images: Arc::clone(&images),
        gate,
        miss: Arc::new(MissBuffer::new()),
        limiter: Arc::new(Limiter::new(Arc::clone(&d.clock))),
        grants: Arc::new(move |id| grants_handle.allows(id, Permission::MetaTmdb)),
        app_language: Arc::clone(&d.app_language),
    };
    let service = Arc::new(TmdbService::new(shared.clone()));
    if !gateway.set_meta(Arc::clone(&service)) {
        tracing::warn!("tmdb service was already connected to the plugin gateway");
    }
    // 메타 소유자(보강 플러그인) → 대상 구성 트리. 보강 provider 를 선언하지 않은 플러그인(레거시: 구성이 `meta.tmdb` 를 직접 가진 경우)은 자기 자신이 대상이다
    let enrich_targets = gateway.enrich_targets();
    service.set_meta_targets(Arc::clone(&enrich_targets) as Arc<dyn MetaTargets>);
    // `tmdb://changed` 는 E 와 E 의 대상 구성 플러그인 각각에 나간다 (화면 무효화는 노드 소유자 id 로 건다)
    let notifier = Arc::new(
        TmdbNotifier::for_sink_with_gap(Arc::clone(&d.sink), d.notify_gap)
            .with_targets(Arc::clone(&enrich_targets) as Arc<dyn MetaTargets>),
    );
    let scope_probe = Arc::new(DbGroupScope::new(
        Arc::clone(&d.pool),
        Arc::new(ManifestParams::new(Arc::clone(&d.runtime))),
        Some(Arc::clone(&d.structs)),
    ));
    let make_deps = || {
        let n = Arc::clone(&notifier);
        TmdbWorkerDeps {
            shared: shared.clone(),
            scope: scope_probe.clone(),
            requeue: Arc::new(JobsRequeue(Arc::clone(&d.jobs))),
            // 노드 대기 작업 재대기 — 작업 id 로 touch 한 뒤 보강 디스패처를 깨운다
            node_requeue: Arc::new(WakingNodeRequeue {
                inner: DbNodeRequeue::new(Arc::clone(&d.pool), Arc::clone(&d.clock)),
                targets: Arc::clone(&enrich_targets),
            }),
            // 보강 대상 트리 — 런타임 레지스트리 (보강 provider 가 없는 플러그인은 레거시 "자기 자신")
            targets: Arc::clone(&enrich_targets) as Arc<dyn MetaTargets>,
            paused: Arc::clone(&d.paused),
            on_change: Arc::new(move |plugin: &str| n.notify(plugin)),
            tuning: d.tuning.clone(),
        }
    };
    let (core, worker) = if spawn_threads {
        match TmdbWorker::start(make_deps()) {
            Ok(w) => (Some(Arc::clone(w.core())), Some(Arc::new(w))),
            Err(e) => {
                tracing::error!(error = %e, "cannot start the tmdb worker; metadata lookups are paused");
                (None, None)
            }
        }
    } else {
        (Some(WorkerCore::new(make_deps())), None)
    };
    if let Some(core) = &core {
        let c = Arc::clone(core);
        service.set_waker(Arc::new(move || c.wake()));
        // 보강·허용 상태가 IPC 밖에서 바뀌는 경로(동봉 분리·병합·켜기·설치·Q6 재선택)도 보수 패스를 앞당긴다 —
        // 없으면 분리 직후 포스터·상세 요청이 첫 부팅 패스(게이트 닫힘)를 놓치고 `repair_every_ms`(10분)까지 만들어지지 않는다
        // 약한 참조 — 워커 코어가 대상 레지스트리를, 레지스트리가 코어를 서로 붙들지 않게 한다
        let weak = Arc::downgrade(core);
        enrich_targets.set_change_listener(Arc::new(move || {
            if let Some(c) = weak.upgrade() {
                c.kick_repair();
            }
        }));
    }
    let api = Arc::new(TmdbApi::new(TmdbApiDeps {
        runtime: Arc::clone(&d.runtime),
        service: Arc::clone(&service),
        jobs: Arc::clone(&d.jobs),
        worker: core.clone(),
        notifier: Arc::clone(&notifier),
        opener: Arc::clone(&d.opener),
        paused: Arc::clone(&d.paused),
    }));
    let scope = Arc::new(ScopeNotifier::for_service(Arc::clone(&service)));
    TmdbStack {
        service,
        api,
        scope,
        notifier,
        core,
        worker,
        images,
    }
}

#[cfg(test)]
#[path = "tmdb_wiring_tests.rs"]
mod tests;
