//! 플러그인 이미지 시험 공용 — 실제 SQLite(마이그레이션 적용) + 임시 `plugin-data/` + 주입 시계 + `StubFetcher`.
//! 실제 네트워크 호출은 없다.
#![allow(dead_code)]

use std::collections::HashMap;
use std::fs;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mam_core::plugin_files::PluginDataLayout;
use mam_core::plugin_files::images::{
    AllowedUrl, FetchError, ImageFetcher, ImageLimits, ImageSource, PluginImageStore,
    SourceRefError,
};
use mam_db::{DbPool, Priority, migrate, open, plugin_settings};
use tempfile::TempDir;

use crate::common::env::AtomicClock;

pub const P: &str = "com.example.p";
pub const Q: &str = "com.example.q";

/// URL → 응답 표 + 호출 수 + 동시 진행 수 계수
#[derive(Default)]
pub struct StubFetcher {
    table: Mutex<HashMap<String, Result<Vec<u8>, FetchError>>>,
    pub calls: AtomicUsize,
    in_flight: AtomicUsize,
    pub peak: AtomicUsize,
    delay: Mutex<Duration>,
}

impl StubFetcher {
    pub fn set(&self, url: &str, response: Result<Vec<u8>, FetchError>) {
        self.table.lock().unwrap().insert(url.to_owned(), response);
    }
    pub fn set_delay(&self, d: Duration) {
        *self.delay.lock().unwrap() = d;
    }
    pub fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl ImageFetcher for StubFetcher {
    fn get(&self, url: &AllowedUrl, _max: u64, _timeout: Duration) -> Result<Vec<u8>, FetchError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let now = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(now, Ordering::SeqCst);
        let delay = *self.delay.lock().unwrap();
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
        self.table
            .lock()
            .unwrap()
            .get(url.as_str())
            .cloned()
            .unwrap_or(Err(FetchError::Status(404)))
    }
}

/// `resolve("a.png") -> https://img.test/a.png` — 소문자·숫자·`.` 만 인정
pub struct TestSource;

impl ImageSource for TestSource {
    fn name(&self) -> &'static str {
        "test"
    }
    fn resolve(&self, source_ref: &str) -> Result<AllowedUrl, SourceRefError> {
        if source_ref.is_empty()
            || !source_ref
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.')
        {
            return Err(SourceRefError);
        }
        AllowedUrl::https("img.test", &format!("/{source_ref}")).ok_or(SourceRefError)
    }
}

pub fn url(source_ref: &str) -> String {
    format!("https://img.test/{source_ref}")
}

/// 단색 PNG (색이 다르면 재인코딩 결과도 다르다)
pub fn png(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(w, h, image::Rgb(rgb));
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

pub struct Env {
    pub _tmp: TempDir,
    pub root: PathBuf,
    pub pool: Arc<DbPool>,
    pub clock: Arc<AtomicClock>,
    pub fetcher: Arc<StubFetcher>,
    pub layout: PluginDataLayout,
    pub store: PluginImageStore,
}

impl Env {
    pub fn new() -> Self {
        Self::with_limits(ImageLimits::default())
    }

    /// 플러그인 `P` 를 설치된 것으로 표시하고 `TestSource` 를 등록한다
    pub fn with_limits(limits: ImageLimits) -> Self {
        let tmp = TempDir::new().unwrap();
        let base = fs::canonicalize(tmp.path()).unwrap();
        let db_path = base.join("mam.sqlite");
        let clock = Arc::new(AtomicClock::new());
        let mut conn = open(&db_path).unwrap();
        migrate(&mut conn, &base.join("backups"), &*clock).unwrap();
        drop(conn);
        let pool = Arc::new(DbPool::open(&db_path, 2).unwrap());
        let root = base.join("plugin-data");
        let layout = PluginDataLayout::new(root.clone());
        let fetcher = Arc::new(StubFetcher::default());
        let store = PluginImageStore::new(
            Arc::clone(&pool),
            clock.clone(),
            layout.clone(),
            fetcher.clone(),
            limits,
        );
        assert!(store.sources().register(Arc::new(TestSource)));
        let env = Self {
            _tmp: tmp,
            root,
            pool,
            clock,
            fetcher,
            layout,
            store,
        };
        env.install(P);
        env
    }

    pub fn install(&self, plugin_id: &'static str) {
        self.pool
            .write(Priority::High, move |conn| {
                plugin_settings::put(
                    conn,
                    plugin_settings::INSTALLED,
                    plugin_id,
                    r#"{"version":"1.0.0","installedAt":1}"#,
                )
                .unwrap();
                Ok(())
            })
            .unwrap();
    }

    /// `ref` 의 URL 에 단색 PNG 를 등록하고 저장한다
    pub fn put(
        &self,
        plugin_id: &str,
        source_ref: &str,
        rgb: [u8; 3],
    ) -> mam_core::plugin_files::images::StoredImage {
        self.fetcher.set(&url(source_ref), Ok(png(16, 16, rgb)));
        self.store
            .fetch_and_store(plugin_id, "test", source_ref)
            .unwrap()
    }

    pub fn rows(&self, plugin_id: &str) -> Vec<mam_db::plugin_images::ImageRow> {
        let id = plugin_id.to_owned();
        self.pool
            .read(|conn| {
                let Some(r) = mam_db::plugin_registry::lookup(conn, &id)? else {
                    return Ok(Vec::new());
                };
                let mut rows = Vec::new();
                for image_id in mam_db::plugin_images::list_ids(conn, r)? {
                    rows.extend(mam_db::plugin_images::find_by_id(conn, r, &image_id)?);
                }
                Ok(rows)
            })
            .unwrap()
    }

    /// `images/` 안 파일 이름 (정렬)
    pub fn files(&self, plugin_id: &str) -> Vec<String> {
        let dir = self.layout.images_dir(plugin_id).unwrap();
        let mut names: Vec<String> = match fs::read_dir(dir) {
            Ok(it) => it
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect(),
            Err(_) => Vec::new(),
        };
        names.sort();
        names
    }
}
