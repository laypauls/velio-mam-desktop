//! TMDB 시험 공용 (`tmdb_commands_tests`·`tmdb_wiring_tests`) — 실제 SQLite(마이그레이션 적용)·실제 `PluginRuntime`(`meta.tmdb` 선언·허용 플러그인 설치)·
//! 실제 `StructService`·**제품과 같은 [`tmdb_wiring::build`]**(스레드 없음 — `core.tick()` 으로 결정적으로 돌린다). 주입: 시계, 스텁 `TmdbHttp`·
//! `ImageFetcher`, 가짜 URL 오프너. **실제 네트워크 호출은 없다.** 키는 제품 경로 그대로 플러그인 설정 파일(`plugin-data/<id>/settings.json`)에서 읽는다.
#![allow(dead_code)]

use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mam_ai::external::cli::UrlOpener;
use mam_core::jobs::JobQueue;
use mam_core::plugin_files::images::{AllowedUrl, FetchError, ImageFetcher};
use mam_core::tmdb::worker::WorkerTuning;
use mam_core::tmdb::{TmdbHttp, TmdbRequest, TmdbResponse, TransportError};
use mam_plugin_runtime::{PluginJobs, PluginJobsDeps};

use crate::struct_test_env::{ENRICHER, PLUGIN, RecSink, SEnv};
use crate::tmdb_wiring::{CachedKeys, TmdbDeps, TmdbStack, build};

/// 32자 hex = V3 키 (시험 전용 값)
pub const KEY: &str = "0123456789abcdef0123456789abcdef";
pub const T0: i64 = 1_700_000_000_000;

pub struct TestClock(AtomicI64);

impl TestClock {
    pub fn advance(&self, ms: i64) {
        self.0.fetch_add(ms, Ordering::SeqCst);
    }
}

impl mam_db::Clock for TestClock {
    fn now_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

/// 받은 요청 하나 — 렌더된 경로와 쿼리 (키·URL 은 기록하지 않는다)
pub type Call = (String, Vec<(String, String)>);

/// 렌더된 경로별 응답 표 — 표에 없으면 404. 받은 요청을 기록한다
#[derive(Default)]
pub struct StubHttp {
    routes: Mutex<HashMap<String, Result<TmdbResponse, TransportError>>>,
    calls: Mutex<Vec<Call>>,
}

pub fn json(status: u16, body: &serde_json::Value) -> Result<TmdbResponse, TransportError> {
    Ok(TmdbResponse {
        status,
        retry_after: None,
        body: serde_json::to_vec(body).unwrap(),
    })
}

pub fn status(code: u16) -> Result<TmdbResponse, TransportError> {
    Ok(TmdbResponse {
        status: code,
        retry_after: None,
        body: Vec::new(),
    })
}

impl StubHttp {
    pub fn set(&self, path: &str, r: Result<TmdbResponse, TransportError>) {
        self.routes.lock().unwrap().insert(path.to_owned(), r);
    }

    pub fn count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }

    pub fn count_path(&self, path: &str) -> usize {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| c.0 == path)
            .count()
    }

    pub fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }
}

impl TmdbHttp for StubHttp {
    fn get(&self, req: &TmdbRequest<'_>) -> Result<TmdbResponse, TransportError> {
        let path = req.rendered_path();
        self.calls.lock().unwrap().push((
            path.clone(),
            req.query
                .iter()
                .map(|(k, v)| ((*k).to_owned(), v.clone()))
                .collect(),
        ));
        self.routes
            .lock()
            .unwrap()
            .get(&path)
            .cloned()
            .unwrap_or_else(|| status(404))
    }
}

/// 이미지 응답 — 기본은 실패(`Other`), 시험이 PNG 를 넣는다
pub struct StubFetcher {
    pub calls: AtomicUsize,
    result: Mutex<Result<Vec<u8>, FetchError>>,
}

impl Default for StubFetcher {
    fn default() -> Self {
        Self {
            calls: AtomicUsize::new(0),
            result: Mutex::new(Err(FetchError::Other)),
        }
    }
}

impl StubFetcher {
    pub fn set(&self, r: Result<Vec<u8>, FetchError>) {
        *self.result.lock().unwrap() = r;
    }
}

impl ImageFetcher for StubFetcher {
    fn get(&self, _: &AllowedUrl, _: u64, _: Duration) -> Result<Vec<u8>, FetchError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.result.lock().unwrap().clone()
    }
}

/// 작은 PNG (픽셀 단색)
pub fn png() -> Vec<u8> {
    let img = image::RgbImage::from_pixel(20, 20, image::Rgb([3, 3, 3]));
    let mut out = Vec::new();
    image::DynamicImage::ImageRgb8(img)
        .write_to(&mut io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

/// 열린 URL 을 기록하는 오프너 (`fail` 이면 열기 실패)
#[derive(Default)]
pub struct FakeOpener {
    pub urls: Mutex<Vec<String>>,
    pub fail: AtomicBool,
}

impl UrlOpener for FakeOpener {
    fn open(&self, url: &str) -> io::Result<()> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(io::Error::other("no browser"));
        }
        self.urls.lock().unwrap().push(url.to_owned());
        Ok(())
    }
}

pub struct TEnv {
    pub s: SEnv,
    pub clock: Arc<TestClock>,
    pub http: Arc<StubHttp>,
    pub fetcher: Arc<StubFetcher>,
    pub opener: Arc<FakeOpener>,
    pub jobs: Arc<PluginJobs>,
    pub paused: Arc<AtomicBool>,
    pub stack: TmdbStack,
}

impl TEnv {
    /// `meta.tmdb` 를 선언·허용한 플러그인 + TMDB 스택. 동의·키는 없다(게이트 닫힘) — [`Self::open_gate`] 로 연다
    pub fn new() -> Self {
        Self::with_prepare(|_| {})
    }

    /// 스택을 만들기 **전에** DB 를 준비한다 (예: 이전 실행이 남긴 동의 행 — 부팅 때 읽는지 확인)
    pub fn with_prepare(prepare: impl FnOnce(&SEnv)) -> Self {
        let s = SEnv::new_tmdb();
        prepare(&s);
        Self::from_env(s)
    }

    /// 노드 소유자(`PLUGIN`, `tv` 구성이 shape `series`)와 메타 소유자(`ENRICHER`, 켜짐·동의 없음)가 다른 플러그인인 환경 — 분리 경로
    pub fn split() -> Self {
        let s = SEnv::new_with(crate::struct_test_env::MANIFEST_SHAPED);
        s.install_enricher(ENRICHER);
        Self::from_env(s)
    }

    fn from_env(s: SEnv) -> Self {
        let clock = Arc::new(TestClock(AtomicI64::new(T0)));
        let (http, fetcher, opener) = (
            Arc::new(StubHttp::default()),
            Arc::new(StubFetcher::default()),
            Arc::new(FakeOpener::default()),
        );
        let queue = JobQueue::new(Arc::clone(&s.pool), clock.clone());
        let jobs = PluginJobs::new(PluginJobsDeps {
            pool: Arc::clone(&s.pool),
            clock: clock.clone(),
            queue,
            invoker: Arc::clone(&s.rt) as _,
            gateway: s.rt.gateway(),
            protected: vec![],
            on_struct_change: Arc::new(|_| {}),
        });
        let paused = Arc::new(AtomicBool::new(false));
        let p2 = Arc::clone(&paused);
        let stack = build(
            TmdbDeps {
                pool: Arc::clone(&s.pool),
                clock: clock.clone(),
                plugin_data_root: s.dir.path().join("MAMData").join("plugin-data"),
                runtime: Arc::clone(&s.rt),
                jobs: Arc::clone(&jobs),
                structs: Arc::clone(&s.svc),
                sink: s.sink.clone() as _,
                http: http.clone(),
                fetcher: fetcher.clone(),
                opener: opener.clone(),
                keys: Arc::new(CachedKeys::from_runtime_with(&s.rt, Duration::ZERO)),
                app_language: Arc::new(|| "ko".to_owned()),
                paused: Arc::new(move || p2.load(Ordering::SeqCst)),
                tuning: WorkerTuning::default(),
                notify_gap: Duration::ZERO,
            },
            false,
        );
        Self {
            s,
            clock,
            http,
            fetcher,
            opener,
            jobs,
            paused,
            stack,
        }
    }

    /// 플러그인 설정 파일의 `tmdbApiKey` 를 쓴다 (사용자가 파일을 편집한 것과 같다)
    pub fn set_key(&self, key: &str) {
        self.set_key_of(PLUGIN, key);
    }

    /// [`Self::set_key`] 의 지정 플러그인 판 — 키는 메타 소유자(보강 플러그인)의 설정 파일에 있다
    pub fn set_key_of(&self, plugin: &str, key: &str) {
        let dir = self
            .s
            .dir
            .path()
            .join("MAMData")
            .join("plugin-data")
            .join(plugin);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("settings.json"),
            format!("{{\n  \"tmdbApiKey\": \"{key}\"\n}}\n"),
        )
        .unwrap();
    }

    /// 키 + 동의 — 게이트 ON
    pub fn open_gate(&self) {
        self.open_gate_of(PLUGIN);
    }

    /// [`Self::open_gate`] 의 지정 플러그인 판 (분리 환경에서는 보강 플러그인)
    pub fn open_gate_of(&self, plugin: &str) {
        self.set_key_of(plugin, KEY);
        self.stack.api.set_consent(plugin, true).unwrap();
    }

    pub fn advance(&self, ms: i64) {
        self.clock.advance(ms);
    }

    pub fn core(&self) -> &Arc<mam_core::tmdb::WorkerCore> {
        self.stack.core.as_ref().expect("worker core")
    }

    /// 방출된 `tmdb://changed` 페이로드의 플러그인 id 들 (이벤트 큐를 비운다)
    pub fn changed_events(&self) -> Vec<String> {
        self.s
            .sink
            .take()
            .into_iter()
            .filter(|(name, _)| name == crate::tmdb_notify::TMDB_CHANGED_EVENT)
            .map(|(_, v)| v["pluginId"].as_str().unwrap_or("").to_owned())
            .collect()
    }

    /// 활성 자산 + 노드 소속 (`tv` 구성) — 1단 노드 id 와 자산 id
    pub fn member(&self, key: &str, rel: &str) -> (i64, i64) {
        let node = self.s.node(&[key]);
        let asset = self.s.asset_of(rel, "video");
        self.s.member(asset, Some(node), "", 1.0);
        (node, asset)
    }

    /// 끝난(`done`) 구성 작업 한 건 — 재대기 시험용
    pub fn seed_done_task(&self, asset: i64) {
        self.s.exec(&format!(
            "INSERT INTO plugin_tasks (plugin_ref, provider_ref, asset_id, target_revision, done_revision, status, updated_at)
             VALUES ({}, {}, {asset}, 1, 1, 'done', 1)",
            self.s.pr, self.s.vr
        ));
    }

    pub fn pending_tasks(&self) -> i64 {
        self.s
            .count("SELECT COUNT(*) FROM plugin_tasks WHERE status = 'pending'")
    }
}

pub fn recorded(sink: &RecSink) -> usize {
    sink.0.lock().unwrap().len()
}
