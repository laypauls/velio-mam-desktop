//! TMDB 시험 공용 — 실제 SQLite(마이그레이션 적용) + 주입 시계 + 스텁 `TmdbHttp`·`ImageFetcher`(호출 기록). **실제 네트워크 호출은 없다.**
#![allow(dead_code)]

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mam_core::plugin_files::PluginDataLayout;
use mam_core::plugin_files::images::{ImageLimits, PluginImageStore};
use mam_core::tmdb::worker::{AssetRequeue, NodeRequeue, RequeueError, WorkerCore, WorkerTuning};
use mam_core::tmdb::{
    ApiKey, GroupScopeProbe, Limiter, MetaTargets, MissBuffer, TargetTree, TmdbGate, TmdbHttp,
    TmdbImageSource, TmdbKeySource, TmdbRequest, TmdbResponse, TmdbService, TmdbShared,
    TmdbWorkerDeps, TransportError,
};
use mam_db::tmdb::requests::{RequestRow, request_get};
use mam_db::{DbPool, Priority, migrate, open, plugin_registry, plugin_settings};
use tempfile::TempDir;

use crate::common::env::AtomicClock;
use crate::plugin_image_support::StubFetcher;

pub const P: &str = "com.example.tmdbmap";
pub const Q: &str = "com.example.other";
/// 32자 hex = V3 키 (시험 전용 값)
pub const KEY: &str = "0123456789abcdef0123456789abcdef";
pub const KEY2: &str = "fedcba9876543210fedcba9876543210";

/// 스텁이 받은 요청 하나 (키·URL 은 기록하지 않는다 — 경로 템플릿·쿼리·인증 종류만)
#[derive(Debug, Clone)]
pub struct Captured {
    pub template: &'static str,
    pub path: String,
    pub query: Vec<(String, String)>,
    pub auth: &'static str,
    pub debug: String,
}

impl Captured {
    pub fn q(&self, k: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.as_str())
    }
}

struct Route {
    path: String,
    lang: Option<String>,
    queue: VecDeque<Result<TmdbResponse, TransportError>>,
    last: Option<Result<TmdbResponse, TransportError>>,
}

/// 경로(+언어)별 응답 표. 큐가 비면 마지막 응답을 반복한다. 표에 없으면 404
#[derive(Default)]
pub struct StubHttp {
    routes: Mutex<Vec<Route>>,
    calls: Mutex<Vec<Captured>>,
    hook: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    delay: Mutex<Duration>,
    in_flight: AtomicUsize,
    pub peak: AtomicUsize,
}

pub fn resp(status: u16, body: &serde_json::Value) -> Result<TmdbResponse, TransportError> {
    Ok(TmdbResponse {
        status,
        retry_after: None,
        body: serde_json::to_vec(body).unwrap(),
    })
}

pub fn ok(body: serde_json::Value) -> Result<TmdbResponse, TransportError> {
    resp(200, &body)
}

pub fn status(code: u16) -> Result<TmdbResponse, TransportError> {
    Ok(TmdbResponse {
        status: code,
        retry_after: None,
        body: Vec::new(),
    })
}

impl StubHttp {
    /// 경로(렌더된 `/3/...`) 와 언어(없으면 모든 언어)에 응답을 쌓는다
    pub fn push(&self, path: &str, lang: Option<&str>, r: Result<TmdbResponse, TransportError>) {
        let mut routes = self.routes.lock().unwrap();
        let lang = lang.map(str::to_owned);
        if let Some(rt) = routes.iter_mut().find(|r| r.path == path && r.lang == lang) {
            rt.queue.push_back(r);
            return;
        }
        routes.push(Route {
            path: path.to_owned(),
            lang,
            queue: VecDeque::from([r]),
            last: None,
        });
    }

    /// 같은 경로의 이전 응답을 모두 지우고 하나로 교체한다
    pub fn set(&self, path: &str, lang: Option<&str>, r: Result<TmdbResponse, TransportError>) {
        self.routes
            .lock()
            .unwrap()
            .retain(|x| !(x.path == path && x.lang.as_deref() == lang));
        self.push(path, lang, r);
    }

    pub fn calls(&self) -> Vec<Captured> {
        self.calls.lock().unwrap().clone()
    }

    pub fn count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }

    pub fn count_path(&self, path: &str) -> usize {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| c.path == path)
            .count()
    }

    pub fn reset_calls(&self) {
        self.calls.lock().unwrap().clear();
    }

    /// 요청을 받을 때마다 부르는 훅 (조회 도중 철회 같은 경합 재현)
    pub fn set_hook(&self, f: impl Fn() + Send + Sync + 'static) {
        *self.hook.lock().unwrap() = Some(Arc::new(f));
    }

    pub fn set_delay(&self, d: Duration) {
        *self.delay.lock().unwrap() = d;
    }
}

impl TmdbHttp for StubHttp {
    fn get(&self, req: &TmdbRequest<'_>) -> Result<TmdbResponse, TransportError> {
        let path = req.rendered_path();
        let lang = req
            .query
            .iter()
            .find(|(k, _)| *k == "language")
            .map(|(_, v)| v.clone());
        self.calls.lock().unwrap().push(Captured {
            template: req.path,
            path: path.clone(),
            query: req
                .query
                .iter()
                .map(|(k, v)| ((*k).to_owned(), v.clone()))
                .collect(),
            auth: match req.auth {
                mam_core::tmdb::Auth::V3(_) => "v3",
                mam_core::tmdb::Auth::Bearer(_) => "bearer",
            },
            debug: format!("{req:?}"),
        });
        let now = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(now, Ordering::SeqCst);
        let hook = self.hook.lock().unwrap().clone();
        if let Some(h) = hook {
            h();
        }
        let delay = *self.delay.lock().unwrap();
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
        let mut routes = self.routes.lock().unwrap();
        let pick = routes
            .iter()
            .position(|r| r.path == path && r.lang == lang)
            .or_else(|| {
                routes
                    .iter()
                    .position(|r| r.path == path && r.lang.is_none())
            });
        let Some(i) = pick else {
            return status(404);
        };
        let rt = &mut routes[i];
        if let Some(next) = rt.queue.pop_front() {
            rt.last = Some(next.clone());
            return next;
        }
        rt.last.clone().unwrap_or_else(|| status(404))
    }
}

/// 플러그인 → 키 (없으면 `None`)
#[derive(Default)]
pub struct TestKeys(Mutex<HashMap<String, String>>);

impl TestKeys {
    pub fn set(&self, plugin_id: &str, key: Option<&str>) {
        let mut m = self.0.lock().unwrap();
        match key {
            Some(k) => m.insert(plugin_id.to_owned(), k.to_owned()),
            None => m.remove(plugin_id),
        };
    }
}

impl TmdbKeySource for TestKeys {
    fn key(&self, plugin_id: &str) -> Option<ApiKey> {
        self.0.lock().unwrap().get(plugin_id).map(ApiKey::new)
    }
}

/// 재대기 기록 + 응답 전환
#[derive(Default)]
pub struct FakeRequeue {
    pub calls: Mutex<Vec<(String, Vec<i64>)>>,
    pub backpressure: AtomicBool,
}

impl AssetRequeue for FakeRequeue {
    fn requeue(&self, plugin_id: &str, assets: &[i64]) -> Result<usize, RequeueError> {
        if self.backpressure.load(Ordering::SeqCst) {
            return Err(RequeueError::Backpressure);
        }
        self.calls
            .lock()
            .unwrap()
            .push((plugin_id.to_owned(), assets.to_vec()));
        Ok(assets.len())
    }
}

/// 노드 재대기 기록 + 응답 전환
#[derive(Default)]
pub struct FakeNodeRequeue {
    pub calls: Mutex<Vec<Vec<i64>>>,
    pub fail: AtomicBool,
}

impl NodeRequeue for FakeNodeRequeue {
    fn requeue_tasks(&self, task_ids: &[i64]) -> Result<usize, RequeueError> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(RequeueError::Failed);
        }
        self.calls.lock().unwrap().push(task_ids.to_vec());
        Ok(task_ids.len())
    }
}

/// 메타 소유자 → 대상 구성 트리 표 (없으면 레거시 — 자기 자신)
#[derive(Default)]
pub struct TestTargets(Mutex<HashMap<String, Vec<TargetTree>>>);

impl TestTargets {
    pub fn set(&self, meta_plugin: &str, trees: Vec<TargetTree>) {
        self.0.lock().unwrap().insert(meta_plugin.to_owned(), trees);
    }
}

impl MetaTargets for TestTargets {
    fn targets_of(&self, meta_plugin_id: &str) -> Vec<TargetTree> {
        self.0
            .lock()
            .unwrap()
            .get(meta_plugin_id)
            .cloned()
            .unwrap_or_else(|| vec![TargetTree::plugin(meta_plugin_id)])
    }
}

/// 켜고 끄는 판정 (그룹 판정 자체는 `tmdb_scope` 시험이 실제 구현으로 확인한다)
pub struct ToggleScope {
    pub eligible: AtomicBool,
    pub asset_calls: AtomicUsize,
    pub node_calls: AtomicUsize,
}

impl ToggleScope {
    pub fn new(eligible: bool) -> Arc<Self> {
        Arc::new(Self {
            eligible: AtomicBool::new(eligible),
            asset_calls: AtomicUsize::new(0),
            node_calls: AtomicUsize::new(0),
        })
    }
}

impl GroupScopeProbe for ToggleScope {
    fn asset_eligible(&self, _: &str, _: i64) -> bool {
        self.asset_calls.fetch_add(1, Ordering::SeqCst);
        self.eligible.load(Ordering::SeqCst)
    }
    fn node_eligible(&self, _: &str, _: &str, _: &str) -> bool {
        self.node_calls.fetch_add(1, Ordering::SeqCst);
        self.eligible.load(Ordering::SeqCst)
    }
}

pub struct TmdbEnv {
    pub _tmp: Option<TempDir>,
    pub root: PathBuf,
    pub pool: Arc<DbPool>,
    pub clock: Arc<AtomicClock>,
    pub http: Arc<StubHttp>,
    pub fetcher: Arc<StubFetcher>,
    pub images: Arc<PluginImageStore>,
    pub keys: Arc<TestKeys>,
    pub gate: Arc<TmdbGate>,
    pub miss: Arc<MissBuffer>,
    pub limiter: Arc<Limiter>,
    pub grants: Arc<Mutex<HashSet<String>>>,
    pub requeue: Arc<FakeRequeue>,
    pub node_requeue: Arc<FakeNodeRequeue>,
    pub targets: Arc<TestTargets>,
    pub paused: Arc<AtomicBool>,
    pub changed: Arc<Mutex<Vec<String>>>,
    pub core: Arc<WorkerCore>,
    pub service: Arc<TmdbService>,
    pub shared: TmdbShared,
}

impl TmdbEnv {
    /// 자기 DB·임시 폴더, 판정은 항상 적격(`ToggleScope`)
    pub fn new() -> (Self, Arc<ToggleScope>) {
        Self::with_tuning(WorkerTuning::default())
    }

    pub fn with_tuning(tuning: WorkerTuning) -> (Self, Arc<ToggleScope>) {
        let tmp = TempDir::new().unwrap();
        let base = fs::canonicalize(tmp.path()).unwrap();
        let clock = Arc::new(AtomicClock::new());
        let db_path = base.join("mam.sqlite");
        let mut conn = open(&db_path).unwrap();
        migrate(&mut conn, &base.join("backups"), &*clock).unwrap();
        drop(conn);
        let pool = Arc::new(DbPool::open(&db_path, 2).unwrap());
        let scope = ToggleScope::new(true);
        let env = Self::on(pool, &base, clock, scope.clone(), tuning, Some(tmp));
        (env, scope)
    }

    /// 기존 DB(풀)와 폴더 위에 만든다 — 그룹 판정 시험이 `SEnv` 위에 얹는다
    pub fn on(
        pool: Arc<DbPool>,
        base: &Path,
        clock: Arc<AtomicClock>,
        scope: Arc<dyn GroupScopeProbe>,
        tuning: WorkerTuning,
        tmp: Option<TempDir>,
    ) -> Self {
        let root = base.join("plugin-data");
        let fetcher = Arc::new(StubFetcher::default());
        let images = Arc::new(PluginImageStore::new(
            Arc::clone(&pool),
            clock.clone(),
            PluginDataLayout::new(root.clone()),
            fetcher.clone(),
            ImageLimits::default(),
        ));
        assert!(images.sources().register(Arc::new(TmdbImageSource)));
        let http = Arc::new(StubHttp::default());
        let keys = Arc::new(TestKeys::default());
        keys.set(P, Some(KEY));
        let gate = Arc::new(TmdbGate::new(keys.clone()));
        let miss = Arc::new(MissBuffer::new());
        let limiter = Arc::new(Limiter::new(clock.clone()));
        let grants = Arc::new(Mutex::new(HashSet::from([P.to_owned()])));
        let g2 = Arc::clone(&grants);
        let requeue = Arc::new(FakeRequeue::default());
        let node_requeue = Arc::new(FakeNodeRequeue::default());
        let targets = Arc::new(TestTargets::default());
        let paused = Arc::new(AtomicBool::new(false));
        let changed = Arc::new(Mutex::new(Vec::new()));
        let shared = TmdbShared {
            pool: Arc::clone(&pool),
            clock: clock.clone(),
            http: http.clone(),
            images: Arc::clone(&images),
            gate: Arc::clone(&gate),
            miss: Arc::clone(&miss),
            limiter: Arc::clone(&limiter),
            grants: Arc::new(move |id| g2.lock().unwrap().contains(id)),
            app_language: Arc::new(|| "ko".to_owned()),
        };
        let (p2, c2) = (Arc::clone(&paused), Arc::clone(&changed));
        let core = WorkerCore::new(TmdbWorkerDeps {
            shared: shared.clone(),
            scope,
            requeue: requeue.clone(),
            node_requeue: node_requeue.clone(),
            targets: targets.clone(),
            paused: Arc::new(move || p2.load(Ordering::SeqCst)),
            on_change: Arc::new(move |id| c2.lock().unwrap().push(id.to_owned())),
            tuning,
        });
        let service = Arc::new(TmdbService::new(shared.clone()));
        service.set_meta_targets(targets.clone());
        let env = Self {
            _tmp: tmp,
            root,
            pool,
            clock,
            http,
            fetcher,
            images,
            keys,
            gate,
            miss,
            limiter,
            grants,
            requeue,
            node_requeue,
            targets,
            paused,
            changed,
            core,
            service,
            shared,
        };
        env.install(P);
        env
    }

    pub fn install(&self, plugin_id: &'static str) {
        self.pool
            .write(Priority::High, move |c| {
                plugin_settings::put(
                    c,
                    plugin_settings::INSTALLED,
                    plugin_id,
                    r#"{"version":"1.0.0","installedAt":1}"#,
                )
                .unwrap();
                Ok(())
            })
            .unwrap();
    }

    /// 동의 + 키 + 권한 — 게이트 ON
    pub fn open_gate(&self) {
        self.grants.lock().unwrap().insert(P.to_owned());
        self.keys.set(P, Some(KEY));
        self.service.set_consent(P, true).unwrap();
    }

    pub fn plugin_ref(&self, plugin_id: &str) -> i64 {
        let id = plugin_id.to_owned();
        self.pool
            .write(Priority::High, move |c| {
                Ok(plugin_registry::ensure(c, &id).unwrap())
            })
            .unwrap()
    }

    pub fn advance(&self, ms: i64) {
        self.clock.advance(ms);
    }

    pub fn count(&self, sql: &str) -> i64 {
        let sql = sql.to_owned();
        self.pool
            .read(|c| Ok(c.query_row(&sql, [], |r| r.get(0))?))
            .unwrap()
    }

    pub fn exec(&self, sql: &str) {
        let sql = sql.to_owned();
        self.pool
            .write(Priority::High, move |c| Ok(c.execute_batch(&sql)?))
            .unwrap();
    }

    pub fn request(&self, plugin_id: &str, key: &str) -> Option<RequestRow> {
        let (pr, key) = (self.plugin_ref(plugin_id), key.to_owned());
        self.pool.read(|c| Ok(request_get(c, pr, &key)?)).unwrap()
    }

    /// 미스 기록 → flush (요청 deferred·대기 자산)
    pub fn miss_search(&self, plugin_id: &str, norm: &str, lang: &str, asset: i64) {
        let spec = mam_core::tmdb::reqspec::search(lang, norm).unwrap();
        self.miss
            .push_miss(plugin_id, &spec, asset, self.clock.now_ms_for_tests());
    }
}

/// `AtomicClock` 에는 `now_ms` 가 `Clock` trait 으로만 있다 — 시험 보조
pub trait NowMs {
    fn now_ms_for_tests(&self) -> i64;
}

impl NowMs for AtomicClock {
    fn now_ms_for_tests(&self) -> i64 {
        mam_db::Clock::now_ms(self)
    }
}

/// 실제 응답과 같은 모양의 `/3/search/multi` 본문 한 건씩
pub mod body {
    use serde_json::{Value, json};

    pub fn tv(id: i64, name: &str, date: &str) -> Value {
        json!({"media_type":"tv","id":id,"name":name,"original_name":format!("{name} (orig)"),
               "original_language":"ko","first_air_date":date,"origin_country":["KR"],
               "vote_count":100,"popularity":12.5,"overview":"긴 줄거리","poster_path":"/zzz.jpg"})
    }

    pub fn movie(id: i64, title: &str, date: &str) -> Value {
        json!({"media_type":"movie","id":id,"title":title,"original_title":format!("{title} (orig)"),
               "original_language":"en","release_date":date,"vote_count":7,"popularity":3.0})
    }

    pub fn person(id: i64, name: &str) -> Value {
        json!({"media_type":"person","id":id,"name":name,"known_for":[{"title":"x"}]})
    }

    pub fn multi(items: Vec<Value>) -> Value {
        json!({"page":1,"results":items,"total_pages":1,"total_results":items.len()})
    }

    /// 상세 응답 (tv: name/first_air_date, movie: title/release_date)
    pub fn detail_tv(id: i64, name: &str, overview: &str, poster: Option<&str>) -> Value {
        json!({"id":id,"name":name,"original_name":name,"first_air_date":"2020-01-02","overview":overview,
               "genres":[{"id":1,"name":"드라마"}],"vote_average":8.1,"vote_count":10,"number_of_seasons":2,
               "seasons":[{"season_number":1,"episode_count":10,"name":"시즌 1"},{"season_number":2,"episode_count":8,"name":"시즌 2"}],
               "poster_path":poster,"credits":{"cast":[{"name":"배우 A"},{"name":"배우 B"}]}})
    }

    pub fn detail_movie(id: i64, title: &str, overview: &str, poster: Option<&str>) -> Value {
        json!({"id":id,"title":title,"original_title":title,"release_date":"2019-05-06","overview":overview,
               "genres":[],"vote_average":6.0,"vote_count":3,"poster_path":poster,"credits":{"cast":[]}})
    }

    pub fn season(n: i64, names: &[&str]) -> Value {
        let eps: Vec<Value> = names
            .iter()
            .enumerate()
            .map(|(i, nm)| json!({"episode_number":i as i64 + 1,"name":nm,"air_date":"2020-01-01"}))
            .collect();
        json!({"season_number":n,"episodes":eps})
    }
}

impl TmdbEnv {
    /// 활성 자산 행 하나 (대기 자산 FK 용 — 위치·구성 소속은 만들지 않는다)
    pub fn asset(&self) -> i64 {
        self.pool
            .write(Priority::High, |c| {
                c.execute(
                    "INSERT INTO media_assets (media_type, file_size, modified_at, created_at, updated_at)
                     VALUES ('video', 1234, 1, 1, 1)",
                    [],
                )?;
                Ok(c.last_insert_rowid())
            })
            .unwrap()
    }

    /// 새로 받기(stale 갱신) 요청을 미스 버퍼에 넣는다
    pub fn miss_refresh_search(&self, plugin_id: &str, norm: &str, lang: &str, asset: i64) {
        let spec = mam_core::tmdb::reqspec::search(lang, norm)
            .unwrap()
            .refreshed();
        self.miss
            .push_refresh(plugin_id, &spec, asset, self.clock.now_ms_for_tests());
    }
}
