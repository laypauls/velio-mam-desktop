//! 동봉 보강 플러그인 `app.velio.tmdb` 의 **실제 QuickJS 워커** 시험 (T-tmdbrt-01 ~ 05) — 저장소의 `bundled-plugins/tmdb` 를 실제 동봉 reconcile 로 설치하고,
//! 실제 디스패처가 노드 입력으로 실제 JS 핸들러를 부른다. TMDB 서비스는 실제 `TmdbService`(캐시만 — HTTP 는 항상 Offline 대역)를 게이트웨이에 연결한다.
//! V8 하네스(`scripts/tmdb-plugin.test.ts`)는 개발용이고, 이 시험이 정규식·유니코드·호스트 계약(노드 범위 `meta.search`)의 권위 있는 확인이다.
//!
//! 분류: Happy(캐시 히트 → 연결 기록) / Boundary(캐시 미스 → 보류·대기자, `[tmdbid-N]` 키는 검색 없이 연결) /
//! Business rule(설정 `episodeTitles` 가 시즌 조회 여부로 전달) / External(HTTP 호출 0건 — 캐시만 읽는다)
//! 원본 보호: 번들 폴더는 읽기만 한다(시험이 내용·수정 시각 불변을 단언).

use crate::common_integ::Integ;
use crate::common_rt::{EN, FixedClock, T0, copy_dir, snapshot};

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mam_core::SharedClock;
use mam_core::plugin_files::PluginDataLayout;
use mam_core::plugin_files::images::{
    AllowedUrl, FetchError, ImageFetcher, ImageLimits, PluginImageStore,
};
use mam_core::tmdb::dto::{Candidate, SearchBody};
use mam_core::tmdb::{
    ApiKey, Limiter, MissBuffer, TmdbGate, TmdbHttp, TmdbKeySource, TmdbRequest, TmdbResponse,
    TmdbService, TmdbShared, TransportError,
};
use mam_db::plugin_struct::nodes::{PathStep, ensure_path};
use mam_db::tmdb::MediaType;
use mam_db::{Priority, plugin_registry};
use mam_plugin_runtime::Permission;

const SM: &str = "app.velio.series-mapper";
const E: &str = "app.velio.tmdb";
const KEY: &str = "0123456789abcdef0123456789abcdef";

#[derive(Default)]
struct CountHttp(AtomicUsize);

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
struct Keys(Mutex<HashMap<String, String>>);

impl TmdbKeySource for Keys {
    fn key(&self, plugin_id: &str) -> Option<ApiKey> {
        self.0.lock().unwrap().get(plugin_id).map(ApiKey::new)
    }
}

struct World {
    it: Integ,
    svc: Arc<TmdbService>,
    http: Arc<CountHttp>,
    bundled: PathBuf,
}

fn repo_bundled() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("bundled-plugins")
}

/// 임시 동봉 루트에 두 플러그인의 설치 파일만 복사한다(`test/` 제외) → 실제 reconcile 로 설치 → TMDB 서비스 연결 → 동의·키·켜기
fn world() -> World {
    let it = Integ::new();
    let root = it.rt.src_root.join("bundled");
    for name in ["series-mapper", "tmdb"] {
        let (src, dst) = (repo_bundled().join(name), root.join(name));
        copy_dir(&src.join("l10n"), &dst.join("l10n"));
        for f in ["plugin.json", "main.js", "settings.json"] {
            fs::copy(src.join(f), dst.join(f)).unwrap();
        }
    }
    it.rt.rt.reconcile_bundled(&root);

    let gw = it.rt.rt.gateway();
    let images = it.rt.tmp.path().join("images");
    let clock: SharedClock = Arc::new(FixedClock(T0));
    let (http, keys) = (Arc::new(CountHttp::default()), Arc::new(Keys::default()));
    keys.0.lock().unwrap().insert(E.to_owned(), KEY.to_owned());
    let grants = gw.grants_handle();
    let svc = Arc::new(TmdbService::new(TmdbShared {
        pool: Arc::clone(&it.rt.pool),
        clock: clock.clone(),
        http: http.clone(),
        images: Arc::new(PluginImageStore::new(
            Arc::clone(&it.rt.pool),
            clock.clone(),
            PluginDataLayout::new(images.join("plugin-data")),
            Arc::new(NoFetch),
            ImageLimits::default(),
        )),
        gate: Arc::new(TmdbGate::new(keys)),
        miss: Arc::new(MissBuffer::new()),
        limiter: Arc::new(Limiter::new(clock)),
        grants: Arc::new(move |id| grants.allows(id, Permission::MetaTmdb)),
        app_language: Arc::new(|| "ko".to_owned()),
    }));
    assert!(gw.set_meta(Arc::clone(&svc)));
    svc.set_meta_targets(gw.enrich_targets());

    // 동의(허용 행 + 동의 행) → 런타임 반영 → 켜기. `tmdb_set_consent` + `plugin_set_enabled` 와 같은 결과
    svc.set_consent(E, true).unwrap();
    it.rt.rt.reload_granted(E).unwrap();
    it.rt.rt.set_enabled(E, true, EN).unwrap();
    World {
        it,
        svc,
        http,
        bundled: root,
    }
}

fn candidate(id: i64, media: MediaType, title: &str) -> Candidate {
    Candidate {
        id,
        media_type: media,
        title: title.to_owned(),
        original_title: title.to_owned(),
        original_language: "ko".to_owned(),
        year: Some(2020),
        origin_country: vec!["KR".to_owned()],
        vote_count: 120,
        popularity: 7.5,
    }
}

impl World {
    /// E 의 캐시에 검색 응답을 넣는다 — 키 `s1:multi:<언어>:<정규화 질의>` (앱 언어 `ko` → `ko-KR`)
    fn seed_search(&self, norm: &str, results: Vec<Candidate>) {
        let (key, body) = (
            format!("s1:multi:ko-KR:{norm}"),
            serde_json::to_string(&SearchBody { results }).unwrap(),
        );
        self.it
            .rt
            .pool
            .write(Priority::High, move |c| {
                let pr = plugin_registry::ensure(c, E).unwrap();
                mam_core::tmdb::store::write_ok(c, pr, &key, "search", &body, T0)?;
                Ok(())
            })
            .unwrap();
    }

    /// 구성 플러그인의 1단 노드를 DB 에 직접 만든다 (구성 기록을 거치지 않아 touch 없음 — 디스패처 시드가 작업을 만든다)
    fn add_node(&self, key: &str, title: &str) {
        let (key, title) = (key.to_owned(), title.to_owned());
        self.it
            .rt
            .pool
            .write(Priority::High, move |c| {
                let tx = c.transaction()?;
                let pr = plugin_registry::ensure(&tx, SM).unwrap();
                let vr = plugin_registry::ensure_provider(&tx, pr, "series")?;
                ensure_path(
                    &tx,
                    pr,
                    vr,
                    &[PathStep {
                        key: &key,
                        title: &title,
                        sort_key: None,
                    }],
                    1,
                )
                .unwrap();
                tx.commit()?;
                Ok(())
            })
            .unwrap();
    }

    /// `(origin, state, media_type, tmdb_id, 노드 소유자, 작성자)` — 노드 key 의 연결
    #[allow(clippy::type_complexity)]
    fn link(
        &self,
        key: &str,
    ) -> Option<(
        String,
        String,
        Option<String>,
        Option<i64>,
        String,
        Option<String>,
    )> {
        let key = key.to_owned();
        self.it
            .rt
            .pool
            .read(move |c| {
                Ok(c.query_row(
                    "SELECT l.origin, l.state, l.media_type, l.tmdb_id, o.plugin_id,
                            (SELECT w.plugin_id FROM plugins w WHERE w.plugin_ref = l.enrich_plugin_ref)
                       FROM tmdb_links l JOIN plugins o ON o.plugin_ref = l.plugin_ref WHERE l.key_path = ?1",
                    [key],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
                )
                .ok())
            })
            .unwrap()
    }

    /// `(key_path, status, seasons)` — E 의 보강 작업
    fn tasks(&self) -> Vec<(String, String, i64)> {
        self.it
            .rt
            .pool
            .read(|c| {
                let mut st = c.prepare(
                    "SELECT key_path, status, seasons FROM plugin_enrich_tasks ORDER BY key_path",
                )?;
                let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
                Ok(rows.collect::<Result<Vec<_>, _>>()?)
            })
            .unwrap()
    }

    fn run_dispatcher(&self) {
        // 시드(작업 행 생성)와 호출이 한 번에 끝나지 않을 수 있어 두 번 돈다 — 둘 다 결정적이다(스레드 없음)
        self.it.jobs.enrich_tick();
        self.it.jobs.enrich_tick();
    }
}

#[test]
fn t_tmdbrt_01_cache_hit_links_the_node_through_the_real_quickjs_handler_and_records_the_writer() {
    // Arrange — 노드 "Forest" 와 그 검색 캐시(TV 후보 1건, 제목 일치). 번들 폴더의 내용을 기억한다
    let w = world();
    let before = snapshot(&repo_bundled().join("tmdb"));
    w.seed_search("forest", vec![candidate(777, MediaType::Tv, "Forest")]);
    w.add_node("forest", "Forest");

    // Act
    w.run_dispatcher();

    // Assert — 연결: 노드 소유자 = series-mapper, 작성자 = tmdb, 자동·연결됨. 작업 완료, HTTP 0건, 대기자 없음
    assert_eq!(
        w.link("forest"),
        Some((
            "auto".into(),
            "linked".into(),
            Some("tv".into()),
            Some(777),
            SM.into(),
            Some(E.into())
        ))
    );
    assert_eq!(w.tasks(), vec![("forest".into(), "done".into(), 1)]);
    assert_eq!(
        w.http.0.load(Ordering::SeqCst),
        0,
        "the plugin only reads the cache"
    );
    assert!(w.svc.miss().is_empty(), "a hit records no waiter");
    assert_eq!(
        snapshot(&repo_bundled().join("tmdb")),
        before,
        "the bundle is only read"
    );
    let _ = &w.bundled;
}

#[test]
fn t_tmdbrt_02_cache_miss_returns_empty_keeps_the_task_waiting_on_a_node_waiter_and_leaves_the_link_alone()
 {
    // Arrange — 캐시 없음(이 노드), 다른 노드는 이미 연결돼 있다
    let w = world();
    w.seed_search("forest", vec![candidate(777, MediaType::Tv, "Forest")]);
    w.add_node("forest", "Forest");
    w.add_node("ghost", "Ghost");

    // Act
    w.run_dispatcher();

    // Assert — ghost: 연결 행 없음(보류 = `{}`), 작업은 끝났고(done) 미스의 대기자는 그 작업이다. forest 는 연결됨
    assert_eq!(w.link("ghost"), None);
    assert_eq!(w.link("forest").map(|l| l.3), Some(Some(777)));
    let statuses: Vec<(String, String)> = w.tasks().into_iter().map(|(k, s, _)| (k, s)).collect();
    assert_eq!(
        statuses,
        vec![
            ("forest".into(), "done".into()),
            ("ghost".into(), "done".into())
        ]
    );
    let task_of = |key: &str| -> i64 {
        let key = key.to_owned();
        w.it.rt
            .pool
            .read(move |c| {
                Ok(c.query_row(
                    "SELECT task_id FROM plugin_enrich_tasks WHERE key_path = ?1",
                    [key],
                    |r| r.get(0),
                )?)
            })
            .unwrap()
    };
    let misses = w.svc.miss().drain();
    assert!(
        !misses.is_empty(),
        "the miss is recorded for the dispatcher to wait on"
    );
    assert!(
        misses.iter().all(|m| m.tasks == vec![task_of("ghost")]),
        "the waiter is the node task of ghost: {misses:?}"
    );
    assert_eq!(w.http.0.load(Ordering::SeqCst), 0);
}

#[test]
fn t_tmdbrt_03_tmdbid_key_links_directly_without_any_search() {
    // Arrange — 구성 플러그인이 `[tmdbid-1399]` 이름에서 만든 노드 key `tmdb:1399`. 캐시 없음
    let w = world();
    w.add_node("tmdb:1399", "Game of Thrones");

    // Act
    w.run_dispatcher();

    // Assert — TV 직접 연결, `meta.search` 를 부르지 않았다(미스·대기자 0), 작성자 tmdb
    assert_eq!(
        w.link("tmdb:1399"),
        Some((
            "auto".into(),
            "linked".into(),
            Some("tv".into()),
            Some(1399),
            SM.into(),
            Some(E.into())
        ))
    );
    assert!(
        w.svc.miss().is_empty(),
        "no meta.search was made for a tagged node"
    );
    assert_eq!(w.tasks(), vec![("tmdb:1399".into(), "done".into(), 1)]);
}

#[test]
fn t_tmdbrt_04_settings_episode_titles_false_is_passed_as_no_season_lookup() {
    // Arrange — 사용자 설정 파일(JSONC)에 `episodeTitles: false` — 실제 `settings.get` 경로로 JS 가 읽는다
    let w = world();
    let dir = w.it.rt.data_root.join("plugin-data").join(E);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("settings.json"),
        "// mine\n{ \"episodeTitles\": false, }\n",
    )
    .unwrap();
    w.seed_search("forest", vec![candidate(777, MediaType::Tv, "Forest")]);
    w.add_node("forest", "Forest");

    // Act
    w.run_dispatcher();

    // Assert — 연결은 그대로 쓰이고 작업의 `seasons` 가 0 (시즌 조회를 만들지 않는다)
    assert_eq!(w.link("forest").map(|l| l.3), Some(Some(777)));
    assert_eq!(w.tasks(), vec![("forest".into(), "done".into(), 0)]);
}

#[test]
fn t_tmdbrt_05_no_consent_means_no_calls_and_no_tasks_with_the_real_worker() {
    // Arrange — 같은 세계에서 동의를 철회한다(허용 해제 + 게이트 닫기)
    let w = world();
    w.seed_search("forest", vec![candidate(777, MediaType::Tv, "Forest")]);
    w.svc.set_consent(E, false).unwrap();
    it_reload(&w);
    w.add_node("forest", "Forest");

    // Act
    w.run_dispatcher();

    // Assert — 호출도 연결도 없다 (게이트 OFF)
    assert_eq!(w.link("forest"), None);
    assert!(w.svc.miss().is_empty());
    assert_eq!(w.http.0.load(Ordering::SeqCst), 0);
}

fn it_reload(w: &World) {
    w.it.rt.rt.reload_granted(E).unwrap();
}
