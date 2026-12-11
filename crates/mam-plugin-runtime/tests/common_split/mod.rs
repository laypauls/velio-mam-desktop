//! `split_enrichment`(series-mapper 3.x → tmdb 분리 이관) 시험 공용 — "이전 앱의 상태"를 만들고 4.0.0 동봉으로 올린다.
//! 이전 앱 = 3.0.0 시험 고정본(`tests/fixtures/series-mapper-3.0.0`)을 동봉 출처로 설치 → 켬 + TMDB 동의·허용 + 데이터·설정 파일.
//! 올린 앱 = 저장소의 실제 `bundled-plugins/series-mapper`(4.0.0)와 `bundled-plugins/tmdb`(1.0.1)를 동봉 루트에 두고 reconcile.
#![allow(dead_code)]

use crate::common_rt::{EN, Rt, copy_dir};

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use mam_plugin_runtime::PluginInfo;

pub const SM: &str = "app.velio.series-mapper";
pub const E: &str = "app.velio.tmdb";
pub const OLD_TMDB_MAPPER: &str = "app.velio.tmdb-mapper";
pub const SECRET: &str = "SECRET-KEY-0123456789abcdef";
pub const CONSENT_AT: i64 = 1234;
pub const MARKER: &str = "plugin_split:app.velio.series-mapper";

pub fn repo_plugin(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("bundled-plugins")
        .join(name)
}

pub fn sm3_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("series-mapper-3.0.0")
}

/// 설치에 쓰이는 파일만 복사한다 (`test/`·README 제외)
pub fn copy_plugin(src: &Path, dst: &Path) {
    copy_dir(&src.join("l10n"), &dst.join("l10n"));
    for f in ["plugin.json", "main.js", "settings.json"] {
        fs::copy(src.join(f), dst.join(f)).unwrap();
    }
}

pub struct World {
    pub rt: Rt,
    pub root: PathBuf,
}

/// 사용자가 3.0.0 시절에 만든 상태의 옵션
#[derive(Clone, Copy)]
pub struct Old {
    /// series-mapper 에 TMDB 동의가 있다
    pub consent: bool,
    /// series-mapper 가 켜져 있다
    pub enabled: bool,
}

impl Default for Old {
    fn default() -> Self {
        Self {
            consent: true,
            enabled: true,
        }
    }
}

pub const SM_SETTINGS: &str = "// series-mapper 3.x user file
{
  \"tmdbApiKey\": \"SECRET-KEY-0123456789abcdef\",
  \"language\": \"ja-JP\",
  \"minConfidence\": 0.8,
  \"excludeTitlePatterns\": [\"^fc2\"],
  \"excludeFolders\": [\"Personal\"],
  \"episodeTitles\": false,
  \"aliases\": { \"x\": \"Y\" },
}
";

pub fn settings_path(rt: &Rt, id: &str) -> PathBuf {
    rt.data_root
        .join("plugin-data")
        .join(id)
        .join("settings.json")
}

pub fn write_settings(rt: &Rt, id: &str, text: &str) {
    let p = settings_path(rt, id);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

/// 3.0.0 설치 + 이전 앱 상태. 동봉 루트에는 3.0.0 고정본만 있다 (`upgrade` 로 올린다)
pub fn old_app(o: Old) -> World {
    let rt = Rt::with(None, "0.2.0");
    let root = rt.src_root.join("bundled");
    copy_plugin(&sm3_dir(), &root.join("series-mapper"));
    rt.rt.reconcile_bundled(&root); // 3.0.0 은 동의 전용 권한을 선언 → 꺼짐·권한 0 (기존 B1)
    rt.rt
        .grant_permissions(
            SM,
            vec!["asset.read.metadata".into(), "asset.read.location".into()],
            EN,
        )
        .unwrap();
    if o.consent {
        rt.exec(&format!(
            "INSERT INTO settings (key, value) VALUES ('plugin_meta_consent:{SM}', '{{\"v\":1,\"source\":\"tmdb\",\"at\":{CONSENT_AT}}}');
             UPDATE settings SET value = '[\"asset.read.location\",\"asset.read.metadata\",\"meta.tmdb\"]' WHERE key = 'plugin_granted:{SM}'"
        ));
        rt.rt.reload_granted(SM).unwrap();
    }
    if o.enabled {
        rt.rt.set_enabled(SM, true, EN).unwrap();
    }
    write_settings(&rt, SM, SM_SETTINGS);
    rt.events.lock().unwrap().clear();
    World { rt, root }
}

impl World {
    /// 4.0.0 series-mapper 로 올리고, `with_tmdb` 면 동봉 tmdb 를 둔다 (실제 파일)
    pub fn upgrade(&self, with_tmdb: bool) {
        copy_plugin(
            &repo_plugin("series-mapper"),
            &self.root.join("series-mapper"),
        );
        if with_tmdb {
            copy_plugin(&repo_plugin("tmdb"), &self.root.join("tmdb"));
        }
    }

    pub fn reconcile(&self) -> usize {
        self.rt.rt.reconcile_bundled(&self.root)
    }

    pub fn info(&self, id: &str) -> PluginInfo {
        self.rt
            .rt
            .list(EN)
            .into_iter()
            .find(|p| p.id == id)
            .unwrap()
    }

    pub fn marker(&self) -> Option<serde_json::Value> {
        self.rt
            .setting(MARKER)
            .map(|raw| serde_json::from_str(&raw).unwrap())
    }

    pub fn row(&self, prefix: &str, id: &str) -> Option<String> {
        self.rt.setting(&format!("{prefix}:{id}"))
    }

    /// 플러그인 `id` 의 `tmdb_links` — `(key_path, origin, state, tmdb_id, 작성자 plugin_id)` key 순
    #[allow(clippy::type_complexity)]
    pub fn links(&self, id: &str) -> Vec<(String, String, String, Option<i64>, Option<String>)> {
        let id = id.to_owned();
        self.rt
            .pool
            .read(move |c| {
                let mut st = c.prepare(
                    "SELECT l.key_path, l.origin, l.state, l.tmdb_id,
                            (SELECT w.plugin_id FROM plugins w WHERE w.plugin_ref = l.enrich_plugin_ref)
                       FROM tmdb_links l JOIN plugins p ON p.plugin_ref = l.plugin_ref
                      WHERE p.plugin_id = ?1 ORDER BY l.key_path",
                )?;
                let rows = st.query_map([id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })?;
                Ok(rows.collect::<Result<Vec<_>, _>>()?)
            })
            .unwrap()
    }

    /// 플러그인 `id` 의 `tmdb_cache` — `(cache_key, kind, poster_image_id, fetched_at, refresh_after, expires_at)` 키 순
    #[allow(clippy::type_complexity)]
    pub fn cache(&self, id: &str) -> Vec<(String, String, Option<String>, i64, i64, i64)> {
        let id = id.to_owned();
        self.rt
            .pool
            .read(move |c| {
                let mut st = c.prepare(
                    "SELECT k.cache_key, k.kind, k.poster_image_id, k.fetched_at, k.refresh_after, k.expires_at
                       FROM tmdb_cache k JOIN plugins p ON p.plugin_ref = k.plugin_ref
                      WHERE p.plugin_id = ?1 ORDER BY k.cache_key",
                )?;
                let rows = st.query_map([id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
                })?;
                Ok(rows.collect::<Result<Vec<_>, _>>()?)
            })
            .unwrap()
    }

    pub fn count_of(&self, table: &str, id: &str) -> i64 {
        self.rt.count(&format!(
            "SELECT COUNT(*) FROM {table} t JOIN plugins p ON p.plugin_ref = t.plugin_ref WHERE p.plugin_id = '{id}'"
        ))
    }
}

/// 3.0.0 시절 데이터 — 사용자 고정 3 + 자동 linked 4 + review 1 + unlinked 1, 캐시 3행(포스터 있는 tv 1), 요청 2 + 대기 자산 1
pub fn seed_old_data(w: &World) {
    let rt = &w.rt;
    rt.exec(&format!(
        "INSERT OR IGNORE INTO plugins (plugin_id) VALUES ('{SM}');
         INSERT OR IGNORE INTO plugin_providers (plugin_ref, name) SELECT plugin_ref, 'series' FROM plugins WHERE plugin_id = '{SM}';"
    ));
    let link = |key: &str, origin: &str, state: &str, tmdb: Option<i64>| {
        let (mt, id) = match tmdb {
            Some(i) => ("'tv'".to_owned(), i.to_string()),
            None => ("NULL".to_owned(), "NULL".to_owned()),
        };
        rt.exec(&format!(
            "INSERT INTO tmdb_links (plugin_ref, provider_ref, key_path, origin, state, media_type, tmdb_id, updated_at)
               SELECT p.plugin_ref, v.provider_ref, '{key}', '{origin}', '{state}', {mt}, {id}, 1
                 FROM plugins p JOIN plugin_providers v ON v.plugin_ref = p.plugin_ref AND v.name = 'series'
                WHERE p.plugin_id = '{SM}'"
        ));
    };
    for i in 0..3 {
        link(&format!("u{i}"), "user", "linked", Some(1000 + i));
    }
    for i in 0..4 {
        link(&format!("a{i}"), "auto", "linked", Some(2000 + i));
    }
    link("r0", "auto", "review", Some(3000));
    link("n0", "auto", "unlinked", None);
    let poster = "a".repeat(32);
    rt.exec(&format!(
        "INSERT INTO tmdb_cache (plugin_ref, cache_key, kind, status, body, poster_image_id, fetched_at, refresh_after, expires_at)
           SELECT plugin_ref, 's1:multi:ko-KR:alpha', 'search', 'ok', '{{\"results\":[]}}', NULL, 100, 200, 300 FROM plugins WHERE plugin_id = '{SM}';
         INSERT INTO tmdb_cache (plugin_ref, cache_key, kind, status, body, poster_image_id, fetched_at, refresh_after, expires_at)
           SELECT plugin_ref, 'd1:tv:2000:ko-KR', 'tv', 'ok', '{{\"id\":2000}}', '{poster}', 110, 210, 400 FROM plugins WHERE plugin_id = '{SM}';
         INSERT INTO tmdb_cache (plugin_ref, cache_key, kind, status, body, poster_image_id, fetched_at, refresh_after, expires_at)
           SELECT plugin_ref, 'd1:movie:5:ko-KR', 'movie', 'not_found', NULL, NULL, 120, 220, 500 FROM plugins WHERE plugin_id = '{SM}';
         INSERT INTO tmdb_requests (plugin_ref, request_key, kind, params, state, reason, priority, attempts, next_at, created_at, updated_at)
           SELECT plugin_ref, 'req1', 'search', '{{}}', 'queued', NULL, 50, 0, 1, 1, 1 FROM plugins WHERE plugin_id = '{SM}';
         INSERT INTO tmdb_requests (plugin_ref, request_key, kind, params, state, reason, priority, attempts, next_at, created_at, updated_at)
           SELECT plugin_ref, 'req2', 'tv', '{{}}', 'deferred', 'gate', 50, 0, 1, 1, 1 FROM plugins WHERE plugin_id = '{SM}';"
    ));
    let asset = rt.add_asset("Shows/a.png");
    rt.exec(&format!(
        "INSERT INTO tmdb_waiters (plugin_ref, request_key, asset_id, created_at)
           SELECT plugin_ref, 'req1', {asset}, 1 FROM plugins WHERE plugin_id = '{SM}'"
    ));
}

#[derive(Clone, Default)]
pub struct LogBuf(Arc<Mutex<Vec<u8>>>);

impl LogBuf {
    pub fn bytes(&self) -> Vec<u8> {
        self.0.lock().unwrap().clone()
    }
}

impl Write for LogBuf {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for LogBuf {
    type Writer = LogBuf;
    fn make_writer(&'a self) -> LogBuf {
        self.clone()
    }
}

/// reconcile(= 이관 단계 포함)을 실행하고 그 동안 호출 스레드가 남긴 모든 tracing 출력을 돌려준다
pub fn reconcile_logged(w: &World) -> String {
    let log = LogBuf::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(log.clone())
        .with_max_level(tracing::Level::TRACE)
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        w.reconcile();
    });
    String::from_utf8_lossy(&log.bytes()).into_owned()
}
