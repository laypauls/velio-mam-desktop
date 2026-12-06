//! TMDB 게이트웨이 시험 공용 — 실제 SQLite(마이그레이션 적용) 위에 게이트웨이 + `TmdbService`(스텁 `TmdbHttp`·`ImageFetcher`)를 얹는다.
//! 스텁은 호출을 세고 항상 `Offline` 을 돌려준다 — 게이트웨이 경로는 TMDB 를 부르면 안 되므로 **호출 수 0** 이 단언 대상이다. 실제 네트워크 없음.
#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mam_core::plugin_files::PluginDataLayout;
use mam_core::plugin_files::images::{
    AllowedUrl, FetchError, ImageFetcher, ImageLimits, PluginImageStore,
};
use mam_core::tmdb::dto::{Candidate, Detail, SearchBody, SeasonSummary};
use mam_core::tmdb::{
    ApiKey, Limiter, MissBuffer, TmdbGate, TmdbHttp, TmdbKeySource, TmdbRequest, TmdbResponse,
    TmdbService, TmdbShared, TransportError, store,
};
use mam_db::tmdb::MediaType;
use mam_db::{Priority, plugin_registry};
use mam_plugin_manifest::{Permission, PluginId};
use tempfile::TempDir;

use crate::common::{ALL_PERMS, FixedClock, Fx, T0, granted_json};

pub const P: &str = "com.example.tmdbmap";
/// 32자 hex = V3 키 형식 (시험 전용 값)
pub const KEY: &str = "0123456789abcdef0123456789abcdef";
pub const DAY: i64 = 86_400_000;

#[derive(Default)]
pub struct CountHttp(pub AtomicUsize);

impl TmdbHttp for CountHttp {
    fn get(&self, _req: &TmdbRequest<'_>) -> Result<TmdbResponse, TransportError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(TransportError::Offline)
    }
}

struct NoFetch;

impl ImageFetcher for NoFetch {
    fn get(&self, _: &AllowedUrl, _: u64, _: Duration) -> Result<Vec<u8>, FetchError> {
        Err(FetchError::Offline)
    }
}

#[derive(Default)]
pub struct Keys(Mutex<HashMap<String, String>>);

impl Keys {
    pub fn set(&self, plugin: &str, key: Option<&str>) {
        let mut m = self.0.lock().unwrap();
        match key {
            Some(k) => m.insert(plugin.to_owned(), k.to_owned()),
            None => m.remove(plugin),
        };
    }
}

impl TmdbKeySource for Keys {
    fn key(&self, plugin_id: &str) -> Option<ApiKey> {
        self.0.lock().unwrap().get(plugin_id).map(ApiKey::new)
    }
}

pub struct MetaFx {
    pub fx: Fx,
    pub svc: Arc<TmdbService>,
    pub http: Arc<CountHttp>,
    pub keys: Arc<Keys>,
    _images: TempDir,
}

impl MetaFx {
    /// TMDB 서비스가 연결된 게이트웨이. 게이트는 닫혀 있다(동의·키 없음) — `open_gate` 로 연다
    pub fn new() -> Self {
        Self::with(true)
    }

    /// 서비스를 만들되 게이트웨이에는 연결하지 않는다 — `fx.gw.set_meta(svc)` 로 나중에 연결하는 경로 시험용
    pub fn late() -> Self {
        Self::with(false)
    }

    fn with(attach: bool) -> Self {
        let images = TempDir::new().unwrap();
        let (http, keys) = (Arc::new(CountHttp::default()), Arc::new(Keys::default()));
        let slot: Arc<Mutex<Option<Arc<TmdbService>>>> = Arc::default();
        let (h2, k2, s2, root) = (
            http.clone(),
            keys.clone(),
            slot.clone(),
            images.path().join("plugin-data"),
        );
        let fx = Fx::build(
            |_| {},
            move |gw, pool| {
                let clock: mam_core::SharedClock = Arc::new(FixedClock(T0));
                let grants = gw.grants_handle();
                let store = Arc::new(PluginImageStore::new(
                    Arc::clone(pool),
                    clock.clone(),
                    PluginDataLayout::new(root),
                    Arc::new(NoFetch),
                    ImageLimits::default(),
                ));
                let svc = Arc::new(TmdbService::new(TmdbShared {
                    pool: Arc::clone(pool),
                    clock: clock.clone(),
                    http: h2,
                    images: store,
                    gate: Arc::new(TmdbGate::new(k2)),
                    miss: Arc::new(MissBuffer::new()),
                    limiter: Arc::new(Limiter::new(clock)),
                    grants: Arc::new(move |id| grants.allows(id, Permission::MetaTmdb)),
                    app_language: Arc::new(|| "ko".to_owned()),
                }));
                *s2.lock().unwrap() = Some(svc.clone());
                if attach { gw.with_meta(svc) } else { gw }
            },
        );
        let svc = slot.lock().unwrap().clone().unwrap();
        Self {
            fx,
            svc,
            http,
            keys,
            _images: images,
        }
    }

    /// 모든 권한 허용 + 활성 플러그인 `P`
    pub fn plugin(&self) -> PluginId {
        self.fx.plugin(
            P,
            &ALL_PERMS,
            Some(&granted_json(&ALL_PERMS)),
            Some("true"),
        )
    }

    /// 동의 + 키 — 게이트 ON
    pub fn open_gate(&self) {
        self.keys.set(P, Some(KEY));
        self.svc.set_consent(P, true).unwrap();
    }

    pub fn calls(&self) -> usize {
        self.http.0.load(Ordering::SeqCst)
    }

    pub fn seed_ok(&self, key: &str, kind: &str, body: String, fetched_at: i64) {
        let (key, kind) = (key.to_owned(), kind.to_owned());
        self.fx
            .pool
            .write(Priority::High, move |c| {
                let pr = plugin_registry::ensure(c, P).unwrap();
                store::write_ok(c, pr, &key, &kind, &body, fetched_at)?;
                Ok(())
            })
            .unwrap();
    }

    pub fn seed_not_found(&self, key: &str, kind: &str, fetched_at: i64) {
        let (key, kind) = (key.to_owned(), kind.to_owned());
        self.fx
            .pool
            .write(Priority::High, move |c| {
                let pr = plugin_registry::ensure(c, P).unwrap();
                store::write_not_found(c, pr, &key, &kind, fetched_at)?;
                Ok(())
            })
            .unwrap();
    }

    pub fn seed_search(&self, lang: &str, norm: &str, results: Vec<Candidate>, fetched_at: i64) {
        let body = serde_json::to_string(&SearchBody { results }).unwrap();
        self.seed_ok(
            &format!("s1:multi:{lang}:{norm}"),
            "search",
            body,
            fetched_at,
        );
    }

    pub fn seed_detail(&self, d: &Detail, lang: &str, fetched_at: i64) {
        let key = format!("d1:{}:{}:{lang}", d.media_type.as_str(), d.id);
        let kind = d.media_type.as_str();
        self.seed_ok(&key, kind, serde_json::to_string(d).unwrap(), fetched_at);
    }

    /// 쓰기 연결을 거치지 않았음을 보는 근사 — TMDB 표 행 수 + WAL 길이 (읽기 호출은 둘 다 바꾸지 않는다)
    pub fn write_footprint(&self) -> (i64, Option<u64>) {
        let rows = self.fx.count(
            "SELECT (SELECT COUNT(*) FROM tmdb_requests) + (SELECT COUNT(*) FROM tmdb_waiters)
                  + (SELECT COUNT(*) FROM tmdb_links) + (SELECT COUNT(*) FROM plugins)",
        );
        let wal = std::fs::metadata(self.fx.db_path.with_extension("sqlite-wal"))
            .ok()
            .map(|m| m.len());
        (rows, wal)
    }
}

pub fn candidate(id: i64, media: MediaType, title: &str) -> Candidate {
    Candidate {
        id,
        media_type: media,
        title: title.to_owned(),
        original_title: format!("{title} (orig)"),
        original_language: "ko".to_owned(),
        year: Some(2020),
        origin_country: vec!["KR".to_owned()],
        vote_count: 120,
        popularity: 7.5,
    }
}

pub fn detail(id: i64, media: MediaType, title: &str) -> Detail {
    Detail {
        id,
        media_type: media,
        title: title.to_owned(),
        original_title: format!("{title} (orig)"),
        year: Some(2019),
        genres: vec!["Drama".to_owned()],
        overview: "SECRET OVERVIEW".to_owned(),
        vote_average: 8.1,
        vote_count: 900,
        number_of_seasons: (media == MediaType::Tv).then_some(2),
        seasons: if media == MediaType::Tv {
            vec![
                SeasonSummary {
                    season_number: 1,
                    episode_count: 10,
                    name: "S1".to_owned(),
                },
                SeasonSummary {
                    season_number: 2,
                    episode_count: 8,
                    name: "S2".to_owned(),
                },
            ]
        } else {
            vec![]
        },
        poster_path: Some("abc123.jpg".to_owned()),
        cast: vec!["SECRET ACTOR".to_owned()],
    }
}
