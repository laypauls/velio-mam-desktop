//! 구성 보기 시험 공용 (`struct_api`·`search_struct` 시험) — 실제 SQLite(마이그레이션 적용) + 실제 `PluginRuntime`(워커 없이 설치·켜기·끄기)
//! + 실제 `StructService`. 플러그인 폴더는 임시 폴더에 직접 만든다(사용자 폴더 접근 없음). 자산·노드·소속은 SQL/mam-db 로 심는다.
#![allow(dead_code)]

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use mam_core::SharedClock;
use mam_core::library_groups::LibraryGroups;
use mam_core::plugin_struct::StructService;
use mam_core::query::QueryService;
use mam_db::plugin_registry::{ensure, ensure_provider};
use mam_db::plugin_struct::members::{MemberRecord, record_member};
use mam_db::plugin_struct::nodes::{PathStep, ensure_path};
use mam_db::{DbPool, Priority, SystemClock, migrate, open, path_key};
use mam_plugin_runtime::{GatewayConfig, HostSystemClock, PluginRuntime, RuntimeDeps};
use tempfile::TempDir;

use crate::ai::EventSink;
use crate::search_service::SearchService;
use crate::struct_api::StructApi;
use crate::struct_dto::resolve_params;

pub const PLUGIN: &str = "com.example.structfix";
pub const TV: &str = "tv";
pub const MOVIES: &str = "movies";

const MANIFEST: &str = r#"{
  "apiVersion": 1,
  "id": "com.example.structfix",
  "version": "1.0.0",
  "engines": { "mam": ">=0.1.0" },
  "main": "main.js",
  "displayName": "plugin.name",
  "permissions": ["asset.read.metadata"],
  "contributes": {
    "providers": {
      "structure": [
        { "id": "tv", "title": "provider.tv", "assetKinds": ["image", "video"], "maxDepth": 2, "minMembers": 1, "minConfidence": 0.6 },
        { "id": "movies", "title": "provider.movies", "assetKinds": ["video"], "maxDepth": 1, "minMembers": 2, "minConfidence": 0.6 }
      ]
    }
  }
}"#;

/// [`MANIFEST`] + 서로 제외(`excludeClassifiedBy`)
pub const MANIFEST_XS: &str = r#"{
  "apiVersion": 1,
  "id": "com.example.structfix",
  "version": "1.0.0",
  "engines": { "mam": ">=0.1.0" },
  "main": "main.js",
  "displayName": "plugin.name",
  "permissions": ["asset.read.metadata"],
  "contributes": {
    "providers": {
      "structure": [
        { "id": "tv", "title": "provider.tv", "assetKinds": ["image", "video"], "maxDepth": 2, "minMembers": 1, "minConfidence": 0.6, "excludeClassifiedBy": ["movies"] },
        { "id": "movies", "title": "provider.movies", "assetKinds": ["video"], "maxDepth": 1, "minMembers": 2, "minConfidence": 0.6, "excludeClassifiedBy": ["tv"] }
      ]
    }
  }
}"#;

/// [`MANIFEST`] + TMDB 메타 권한 (`meta.tmdb` 는 설정 파일·비밀 `tmdbApiKey` 선언이 함께 필요하다)
pub const MANIFEST_TMDB: &str = r#"{
  "apiVersion": 1,
  "id": "com.example.structfix",
  "version": "1.0.0",
  "engines": { "mam": ">=0.1.0" },
  "main": "main.js",
  "displayName": "plugin.name",
  "permissions": ["asset.read.metadata", "meta.tmdb"],
  "settings": "settings.json",
  "secrets": ["tmdbApiKey"],
  "contributes": {
    "providers": {
      "structure": [
        { "id": "tv", "title": "provider.tv", "assetKinds": ["image", "video"], "maxDepth": 2, "minMembers": 1, "minConfidence": 0.6 },
        { "id": "movies", "title": "provider.movies", "assetKinds": ["video"], "maxDepth": 1, "minMembers": 2, "minConfidence": 0.6 }
      ]
    }
  }
}"#;

/// [`MANIFEST`] + `tv` 구성만 `shape: "series"` (보강 provider 의 대상) — `movies` 는 shape 없음
pub const MANIFEST_SHAPED: &str = r#"{
  "apiVersion": 1,
  "id": "com.example.structfix",
  "version": "1.0.0",
  "engines": { "mam": ">=0.1.0" },
  "main": "main.js",
  "displayName": "plugin.name",
  "permissions": ["asset.read.metadata"],
  "contributes": {
    "providers": {
      "structure": [
        { "id": "tv", "title": "provider.tv", "assetKinds": ["image", "video"], "maxDepth": 2, "minMembers": 1, "minConfidence": 0.6, "shape": "series" },
        { "id": "movies", "title": "provider.movies", "assetKinds": ["video"], "maxDepth": 1, "minMembers": 2, "minConfidence": 0.6 }
      ]
    }
  }
}"#;

/// 시험용 보강 플러그인 (`targetShape: series`, 원천 `tmdb`) — id 는 시험이 정한다
pub const ENRICHER: &str = "app.test.enricher";

fn enricher_manifest(id: &str) -> String {
    format!(
        r#"{{
  "apiVersion": 1,
  "id": "{id}",
  "version": "1.0.0",
  "engines": {{ "mam": ">=0.1.0" }},
  "main": "main.js",
  "displayName": "plugin.name",
  "permissions": ["meta.tmdb"],
  "settings": "settings.json",
  "secrets": ["tmdbApiKey"],
  "activationEvents": ["onProvider:tmdb"],
  "contributes": {{ "providers": {{ "enrichment": [
    {{ "id": "tmdb", "title": "provider.tmdb", "targetShape": "series", "source": "tmdb" }}
  ] }} }}
}}"#
    )
}

/// 방출된 이벤트를 모은다
#[derive(Default)]
pub struct RecSink(pub Mutex<Vec<(String, serde_json::Value)>>);

impl EventSink for RecSink {
    fn emit(&self, event: &str, payload: serde_json::Value) {
        self.0.lock().unwrap().push((event.to_owned(), payload));
    }
}

impl RecSink {
    pub fn take(&self) -> Vec<(String, serde_json::Value)> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

/// [`SEnv::seed`] 가 만든 자산·노드 id
pub struct D {
    pub e1: i64,
    pub e2: i64,
    pub e3: i64,
    pub b1: i64,
    pub hid: i64,
    pub rev: i64,
    pub un: i64,
    pub a: i64,
    pub s1: i64,
    pub s2: i64,
    pub b: i64,
    pub hidden_node: i64,
    /// 숨김 폴더 id
    pub secret: i64,
}

pub struct SEnv {
    pub dir: TempDir,
    pub pool: Arc<DbPool>,
    pub rt: Arc<PluginRuntime>,
    pub svc: Arc<StructService>,
    pub api: StructApi,
    pub groups: Arc<LibraryGroups>,
    pub sink: Arc<RecSink>,
    pub vol: i64,
    pub pr: i64,
    /// `tv` 구성의 provider_ref
    pub vr: i64,
    /// `movies` 구성의 provider_ref
    pub vm: i64,
}

impl SEnv {
    /// 플러그인 설치 + 활성 상태 (사용자 설치는 기본으로 켜진다). 끄기는 [`Self::set_enabled`]
    pub fn new() -> Self {
        Self::new_with(MANIFEST)
    }

    /// 지정한 manifest 로 설치한다 (`MANIFEST_XS` 등)
    pub fn new_with(manifest: &str) -> Self {
        Self::build(manifest, &["asset.read.metadata"], false)
    }

    /// TMDB 시험용 — [`MANIFEST_TMDB`] 를 설치하고 `meta.tmdb` 도 허용한다 (설정 파일 템플릿 포함)
    pub fn new_tmdb() -> Self {
        Self::build(MANIFEST_TMDB, &["asset.read.metadata", "meta.tmdb"], true)
    }

    /// [`Self::new_tmdb`] 와 같되 `meta.tmdb` 는 선언만 하고 허용하지 않는다 (동의 전 상태)
    pub fn new_tmdb_ungranted() -> Self {
        Self::build(MANIFEST_TMDB, &["asset.read.metadata"], true)
    }

    pub fn build(manifest: &str, granted: &[&str], settings_file: bool) -> Self {
        let dir = TempDir::new().unwrap();
        let data_root = dir.path().join("MAMData");
        fs::create_dir_all(&data_root).unwrap();
        let db_path = data_root.join("mam.sqlite");
        let (vol, pr, vr, vm) = {
            let mut conn = open(&db_path).unwrap();
            migrate(&mut conn, &data_root.join("backups"), &SystemClock).unwrap();
            conn.execute(
                "INSERT INTO volumes (kind, volume_key, label, last_mount_point, availability, last_seen_at)
                 VALUES ('fixed', 'vol-a', 'A', 'C:\\Media', 'online', 1)",
                [],
            )
            .unwrap();
            let vol = conn.last_insert_rowid();
            let pr = ensure(&conn, PLUGIN).unwrap();
            let vr = ensure_provider(&conn, pr, TV).unwrap();
            let vm = ensure_provider(&conn, pr, MOVIES).unwrap();
            (vol, pr, vr, vm)
        };
        let pool = Arc::new(DbPool::open(&db_path, 2).unwrap());
        let src = dir.path().join("src").join("structfix");
        fs::create_dir_all(src.join("l10n")).unwrap();
        fs::write(src.join("plugin.json"), manifest).unwrap();
        fs::write(
            src.join("main.js"),
            "mam.providers.register('tv', () => null);\n",
        )
        .unwrap();
        if settings_file {
            fs::write(src.join("settings.json"), "{\n  \"tmdbApiKey\": \"\"\n}\n").unwrap();
        }
        fs::write(
            src.join("l10n").join("en.json"),
            r#"{"plugin.name":"Struct Fixture","provider.tv":"TV series","provider.movies":"Movie series"}"#,
        )
        .unwrap();
        fs::write(
            src.join("l10n").join("ko.json"),
            r#"{"plugin.name":"구성 시험","provider.tv":"TV 시리즈","provider.movies":"영화 시리즈"}"#,
        )
        .unwrap();
        let rt = PluginRuntime::boot(RuntimeDeps {
            pool: Arc::clone(&pool),
            clock: Arc::new(SystemClock),
            host_clock: Arc::new(HostSystemClock),
            data_root: data_root.clone(),
            plugins_dir: data_root.join("plugins"),
            worker_exe: None,
            app_version: semver::Version::new(0, 2, 0),
            gateway: GatewayConfig::new(data_root.join("cache")),
            on_change: Arc::new(|_| {}),
        });
        rt.install(
            &src,
            PLUGIN,
            "1.0.0",
            granted.iter().map(|p| (*p).to_owned()).collect(),
            "en",
        )
        .unwrap();
        if granted.contains(&"meta.tmdb") {
            // `meta.tmdb` 는 설치 요청으로는 허용되지 않는다(동의 전용) — 이전에 동의한 상태(허용 행)를 DB 로 직접 만든 뒤 런타임에 반영한다
            pool.write(mam_db::Priority::High, |c| {
                mam_db::plugin_settings::put(
                    c,
                    mam_db::plugin_settings::GRANTED,
                    PLUGIN,
                    r#"["asset.read.metadata","meta.tmdb"]"#,
                )
                .map_err(|e| mam_db::DbError::Io(std::io::Error::other(e.to_string())))
            })
            .unwrap();
            rt.reload_granted(PLUGIN).unwrap();
        }
        let clock: SharedClock = Arc::new(SystemClock);
        let svc = Arc::new(StructService::new(Arc::clone(&pool), clock));
        let sink = Arc::new(RecSink::default());
        let groups = Arc::new(LibraryGroups::new(Arc::clone(&pool), Arc::new(SystemClock)));
        let api = StructApi::new(
            Arc::clone(&rt),
            Arc::clone(&svc),
            Arc::clone(&groups),
            sink.clone() as _,
        );
        Self {
            dir,
            pool,
            rt,
            svc,
            api,
            groups,
            sink,
            vol,
            pr,
            vr,
            vm,
        }
    }

    /// 검색 서비스 (Tantivy 워커 포함) — 구성 분기가 이 환경의 서비스·런타임에 연결된다
    pub fn search(&self) -> Arc<SearchService> {
        let clock: SharedClock = Arc::new(SystemClock);
        let query = Arc::new(QueryService::new(
            Arc::clone(&self.pool),
            Arc::clone(&clock),
        ));
        let search = SearchService::start(
            Arc::clone(&self.pool),
            clock,
            self.dir.path().join("indexes").join("tantivy"),
            query,
        );
        let rt = Arc::clone(&self.rt);
        search.set_struct_view(
            Arc::clone(&self.svc),
            Arc::new(move |p, v| resolve_params(&rt, p, v)),
        );
        search
    }

    pub fn exec(&self, sql: &str) {
        let sql = sql.to_owned();
        self.pool
            .write(Priority::High, move |c| Ok(c.execute_batch(&sql)))
            .unwrap()
            .unwrap();
    }

    pub fn count(&self, sql: &str) -> i64 {
        let sql = sql.to_owned();
        self.pool
            .read(|c| Ok(c.query_row(&sql, [], |r| r.get(0))))
            .unwrap()
            .unwrap()
    }

    /// 관리 폴더 (`rel_root` 는 볼륨 기준)
    pub fn folder(&self, rel_root: &str, hidden: bool) -> i64 {
        let (vol, key, rel, hidden) = (
            self.vol,
            path_key(rel_root).unwrap_or_default(),
            rel_root.to_owned(),
            i64::from(hidden),
        );
        self.pool
            .write(Priority::High, move |c| {
                c.execute(
                    "INSERT INTO managed_folders (volume_id, rel_root, path_key, display_path, created_at, hidden, enabled)
                     VALUES (?1, ?2, ?3, ?2, 1, ?4, 1)",
                    rusqlite::params![vol, rel, key, hidden],
                )?;
                Ok(c.last_insert_rowid())
            })
            .unwrap()
    }

    pub fn set_hidden(&self, folder_id: i64, hidden: bool) {
        self.exec(&format!(
            "UPDATE managed_folders SET hidden = {} WHERE folder_id = {folder_id}",
            i64::from(hidden)
        ));
    }

    /// 활성 자산 + 활성 위치 (`rel_path` 는 볼륨 기준). 종류는 `image`
    pub fn asset(&self, rel_path: &str) -> i64 {
        self.asset_of(rel_path, "image")
    }

    pub fn asset_of(&self, rel_path: &str, media_type: &str) -> i64 {
        let (vol, rel, key, kind) = (
            self.vol,
            rel_path.to_owned(),
            path_key(rel_path).unwrap(),
            media_type.to_owned(),
        );
        self.pool
            .write(Priority::High, move |c| {
                c.execute(
                    "INSERT INTO media_assets (media_type, file_size, modified_at, created_at, updated_at)
                     VALUES (?1, 1234, 1, 1, 1)",
                    [&kind],
                )?;
                let id = c.last_insert_rowid();
                c.execute(
                    "INSERT INTO file_locations (asset_id, volume_id, rel_path, path_key, last_seen_at)
                     VALUES (?1, ?2, ?3, ?4, 1)",
                    rusqlite::params![id, vol, rel, key],
                )?;
                Ok(id)
            })
            .unwrap()
    }

    /// 키 = 제목인 경로의 잎 노드 (`tv` 구성)
    pub fn node(&self, keys: &[&str]) -> i64 {
        self.node_in(self.vr, keys)
    }

    /// 지정한 구성(provider_ref)의 잎 노드
    pub fn node_in(&self, vr: i64, keys: &[&str]) -> i64 {
        let keys: Vec<String> = keys.iter().map(|k| (*k).to_owned()).collect();
        let pr = self.pr;
        self.pool
            .write(Priority::High, move |c| {
                let tx = c.transaction()?;
                let steps: Vec<PathStep<'_>> = keys
                    .iter()
                    .map(|k| PathStep {
                        key: k,
                        title: k,
                        sort_key: None,
                    })
                    .collect();
                let id = ensure_path(&tx, pr, vr, &steps, 1).unwrap();
                tx.commit()?;
                Ok(id)
            })
            .unwrap()
    }

    /// 소속 기록 (`tv` 구성 — 세대가 오른다)
    pub fn member(&self, asset: i64, node: Option<i64>, sort: &str, confidence: f64) {
        self.member_in(self.vr, asset, node, sort, confidence);
    }

    /// 지정한 구성(provider_ref)의 소속 기록
    pub fn member_in(&self, vr: i64, asset: i64, node: Option<i64>, sort: &str, confidence: f64) {
        let (pr, sort) = (self.pr, sort.to_owned());
        self.pool
            .write(Priority::High, move |c| {
                let tx = c.transaction()?;
                record_member(
                    &tx,
                    pr,
                    vr,
                    asset,
                    &MemberRecord {
                        node_id: node,
                        sort_key: &sort,
                        label: None,
                        confidence,
                        seen: None,
                    },
                    1,
                )
                .unwrap();
                tx.commit()?;
                Ok(())
            })
            .unwrap();
    }

    /// A(S1: e1·e2, S2: e3) · B(b1) · 숨김 폴더 `secret` 에만 있는 H(hid) · 확인 필요 rev(제안 A/S1) · 분류되지 않음 un · 처리 전 1건
    pub fn seed(&self) -> D {
        self.folder("shows", false);
        let secret = self.folder("secret", true);
        let (e1, e2) = (
            self.asset("shows/a/s1/e1.png"),
            self.asset("shows/a/s1/e2.png"),
        );
        let e3 = self.asset("shows/a/s2/e1.png");
        let b1 = self.asset("shows/b/e1.png");
        let hid = self.asset("secret/h/e1.png");
        let rev = self.asset("shows/r/e1.png");
        let un = self.asset("shows/u.png");
        self.asset("shows/pending.png"); // 소속 행 없음 = 처리 전
        let (a, s1, s2) = (
            self.node(&["A"]),
            self.node(&["A", "S1"]),
            self.node(&["A", "S2"]),
        );
        let b = self.node(&["B"]);
        let hidden_node = self.node(&["H"]);
        self.member(e1, Some(s1), "001", 1.0);
        self.member(e2, Some(s1), "002", 1.0);
        self.member(e3, Some(s2), "001", 1.0);
        self.member(b1, Some(b), "001", 1.0);
        self.member(hid, Some(hidden_node), "001", 1.0);
        self.member(rev, Some(s1), "003", 0.3);
        self.member(un, None, "", 1.0);
        D {
            e1,
            e2,
            e3,
            b1,
            hid,
            rev,
            un,
            a,
            s1,
            s2,
            b,
            hidden_node,
            secret,
        }
    }

    pub fn plugin_dir(&self) -> PathBuf {
        self.dir.path().join("src").join("structfix")
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.rt.set_enabled(PLUGIN, enabled, "en").unwrap();
    }

    /// 보강 플러그인을 설치한다 (사용자 설치 — 켜짐, 동의 없음 = `meta.tmdb` 허용 없음). 임시 폴더에 패키지를 만든다
    pub fn install_enricher(&self, id: &str) {
        let src = self.dir.path().join("src").join(id);
        fs::create_dir_all(src.join("l10n")).unwrap();
        fs::write(src.join("plugin.json"), enricher_manifest(id)).unwrap();
        fs::write(
            src.join("main.js"),
            "mam.providers.register('tmdb', () => null);
",
        )
        .unwrap();
        fs::write(
            src.join("settings.json"),
            "{
  \"tmdbApiKey\": \"\"
}
",
        )
        .unwrap();
        fs::write(
            src.join("l10n").join("en.json"),
            r#"{"plugin.name":"Enricher","provider.tmdb":"TMDB"}"#,
        )
        .unwrap();
        self.rt.install(&src, id, "1.0.0", vec![], "en").unwrap();
    }

    /// 동의한 상태(`meta.tmdb` 허용 행)를 DB 로 만들고 런타임에 반영한다 (`TmdbApi::set_consent` 를 거치지 않는 구성 시험용)
    pub fn grant_meta_tmdb(&self, id: &str) {
        let id_owned = id.to_owned();
        self.pool
            .write(Priority::High, move |c| {
                mam_db::plugin_settings::put(
                    c,
                    mam_db::plugin_settings::GRANTED,
                    &id_owned,
                    r#"["meta.tmdb"]"#,
                )
                .map_err(|e| mam_db::DbError::Io(std::io::Error::other(e.to_string())))
            })
            .unwrap();
        self.rt.reload_granted(id).unwrap();
    }
}
