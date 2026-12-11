//! 은퇴한 동봉 플러그인(tmdb-mapper)의 시작 시 자동 제거 `remove_retired` (T-tretire-01 ~ 07) — 실제 SQLite·실제 설치 흐름·임시 동봉 루트.
//!
//! 분류: Happy (이관 + 분리 표지 → 폴더·설정 행·소유 데이터 제거) / Business rule (도착·보강 플러그인 데이터 무변경, 사용자 설치본 보존) /
//! Boundary (분리 표지 없음 → 남는다) / Concurrency (2회째 무변경·표지 유지) / External (폴더 삭제 실패에도 시작 계속) / Security (키는 로그에 없다).
//! 이관 표지가 없는데 분리 표지만 있는 상태는 시작 흐름으로 만들 수 없다 — `merge_retired` 가 같은 시작에서 표지를 먼저 쓴다(보고 참조).
//! 이전 앱의 상태는 `common_split::old_app` 이 만들고, tmdb-mapper 는 픽스처 대역(id 만 바꾼 동봉 플러그인)을 동봉 출처로 설치한다.

use crate::common_rt::EN;
use crate::common_split::*;

use std::fs;
use std::path::PathBuf;

use mam_db::plugin_settings::ALL_PREFIXES;
use mam_plugin_runtime::{ChangeReason, Origin};

const FROM: &str = OLD_TMDB_MAPPER;
const MERGED: &str = "plugin_merged";
const DISMISSED: &str = "plugin_merge_notice_dismissed";

/// 데이터를 가진 표 — 모두 `plugin_ref` 로 소유자가 갈린다
const TABLES: [&str; 10] = [
    "tmdb_links",
    "tmdb_cache",
    "tmdb_requests",
    "plugin_images",
    "plugin_struct_nodes",
    "plugin_struct_members",
    "plugin_struct_gens",
    "plugin_struct_remaps",
    "plugin_kv",
    "plugin_tasks",
];

fn counts(w: &World, id: &str) -> Vec<(&'static str, i64)> {
    TABLES.iter().map(|t| (*t, w.count_of(t, id))).collect()
}

/// 플러그인 `id` 의 구성 트리·이미지·캐시·요청 행 (노드 3 + 재매핑 1 + 소속 1 + 세대 1, 이미지 1, 캐시 1, 요청 1)
fn seed_rows(w: &World, id: &str, asset: i64) {
    let pr = format!("(SELECT plugin_ref FROM plugins WHERE plugin_id = '{id}')");
    let vr = format!(
        "(SELECT provider_ref FROM plugin_providers WHERE plugin_ref = {pr} AND name = 'series')"
    );
    // `k` 는 SQL 식 (자식 key 는 구분자 char(31) 로 잇는다)
    let node = |k: &str| {
        format!(
            "(SELECT node_id FROM plugin_struct_nodes WHERE plugin_ref = {pr} AND key_path = {k})"
        )
    };
    w.rt.exec(&format!(
        "INSERT OR IGNORE INTO plugins (plugin_id) VALUES ('{id}');
         INSERT OR IGNORE INTO plugin_providers (plugin_ref, name) SELECT plugin_ref, 'series' FROM plugins WHERE plugin_id = '{id}';
         INSERT INTO plugin_struct_nodes (plugin_ref, provider_ref, parent_id, depth, key_path, title, updated_at) VALUES
           ({pr}, {vr}, NULL, 1, 'a', 'a', 1), ({pr}, {vr}, NULL, 1, 'b', 'b', 1);
         INSERT INTO plugin_struct_nodes (plugin_ref, provider_ref, parent_id, depth, key_path, title, updated_at)
           VALUES ({pr}, {vr}, {a}, 2, 'a' || char(31) || 'c', 'c', 1);
         INSERT INTO plugin_struct_members (plugin_ref, provider_ref, asset_id, node_id, updated_at)
           VALUES ({pr}, {vr}, {asset}, {c}, 1);
         INSERT INTO plugin_struct_remaps (from_node_id, to_node_id, origin_from, orig_to, plugin_ref, provider_ref, created_at)
           VALUES ({a}, {b}, {a}, {b}, {pr}, {vr}, 1);
         INSERT INTO plugin_struct_gens (plugin_ref, provider_ref, generation) VALUES ({pr}, {vr}, 3);
         INSERT INTO plugin_images (plugin_ref, image_id, source, source_ref, bytes, width, height, fetched_at, last_used_at)
           VALUES ({pr}, '{img}', 'tmdb', 'w342/a.jpg', 10, 5, 5, 1, 1);
         INSERT INTO tmdb_cache (plugin_ref, cache_key, kind, status, body, poster_image_id, fetched_at, refresh_after, expires_at)
           VALUES ({pr}, 'c-{id}', 'tv', 'ok', '{{}}', '{img}', 1, 2, 3);
         INSERT INTO tmdb_requests (plugin_ref, request_key, kind, params, state, reason, priority, attempts, next_at, created_at, updated_at)
           VALUES ({pr}, 'r-{id}', 'search', '{{}}', 'queued', NULL, 50, 0, 1, 1, 1);",
        a = node("'a'"),
        b = node("'b'"),
        c = node("'a' || char(31) || 'c'"),
        img = "b".repeat(32),
    ));
}

/// tmdb-mapper 의 연결 — 사용자 고정 2 + 자동 linked 2 (일부는 series-mapper 의 `u0`·`a0` 와 같은 key)
fn seed_links(w: &World) {
    for (k, o, s, t) in [
        ("x0", "user", "linked", 7000),
        ("x1", "user", "linked", 7001),
        ("a0", "auto", "linked", 7002),
        ("x3", "auto", "linked", 7003),
    ] {
        w.rt.exec(&format!(
            "INSERT INTO tmdb_links (plugin_ref, provider_ref, key_path, origin, state, media_type, tmdb_id, updated_at)
               SELECT p.plugin_ref, v.provider_ref, '{k}', '{o}', '{s}', 'tv', {t}, 1
                 FROM plugins p JOIN plugin_providers v ON v.plugin_ref = p.plugin_ref AND v.name = 'series'
                WHERE p.plugin_id = '{FROM}'"
        ));
    }
}

fn settings_rows(w: &World, id: &str) -> i64 {
    let keys: Vec<String> = ALL_PREFIXES.iter().map(|p| format!("'{p}:{id}'")).collect();
    w.rt.count(&format!(
        "SELECT COUNT(*) FROM settings WHERE key IN ({})",
        keys.join(",")
    ))
}

fn listed(w: &World, id: &str) -> bool {
    w.rt.rt.list(EN).iter().any(|p| p.id == id)
}

fn uninstalled(w: &World) -> usize {
    w.rt.events()
        .iter()
        .filter(|(id, r)| id == FROM && *r == ChangeReason::Uninstalled)
        .count()
}

fn package_dir(w: &World) -> PathBuf {
    w.rt.plugins_dir.join(FROM)
}

fn data_dir(w: &World) -> PathBuf {
    w.rt.data_root.join("plugin-data").join(FROM)
}

/// 시작 직전 세계 — series-mapper(3.0.0 + 데이터) 와 동봉 출처 tmdb-mapper(데이터·설정 파일·동의·허용)가 설치돼 있고, 이관(merge)은 끝나 꺼졌다.
/// 분리 이관은 아직이다(`with_tmdb` 면 4.0.0 + tmdb 동봉을 올려 다음 reconcile 에서 이관된다)
fn world(with_tmdb: bool) -> World {
    let w = old_app(Old::default());
    let t = w.rt.fixture("other", "bundled/tmdb-mapper");
    w.rt.patch(&t, "plugin.json", |s| s.replace("com.example.other", FROM));
    w.reconcile(); // tmdb-mapper 설치(꺼짐) — 이관 표지가 생기므로 지우고 데이터를 넣은 뒤 다시 이관한다
    w.rt.exec(&format!(
        "DELETE FROM settings WHERE key = 'plugin_merged:{FROM}'"
    ));
    w.rt.rt
        .grant_permissions(FROM, vec!["kv.read".into()], EN)
        .unwrap();
    w.rt.rt.set_enabled(FROM, true, EN).unwrap();
    fs::remove_dir_all(w.root.join("tmdb-mapper")).unwrap(); // 동봉 목록에서 은퇴
    seed_old_data(&w);
    let asset = w.rt.add_asset("Shows/b.png");
    seed_rows(&w, SM, asset);
    seed_rows(&w, FROM, asset);
    seed_links(&w);
    w.rt.seed_data(FROM, 3, &[asset]);
    w.rt.exec(&format!(
        "INSERT INTO settings (key, value) VALUES ('plugin_meta_consent:{FROM}', '{{\"v\":1,\"source\":\"tmdb\",\"at\":1}}')"
    ));
    write_settings(&w.rt, FROM, SM_SETTINGS);
    w.upgrade(with_tmdb);
    if !with_tmdb {
        w.reconcile(); // 이관만 — 끄기까지
        assert!(!w.info(FROM).enabled && w.row("plugin_merged", FROM).is_some());
    }
    w.rt.events.lock().unwrap().clear();
    w
}

#[test]
fn t_tretire_01_merged_and_split_remove_the_retired_plugin_with_its_files_rows_and_data() {
    // Arrange
    let w = world(true);
    assert!(w.info(FROM).enabled && w.info(FROM).origin == Origin::Bundled);
    let owned = counts(&w, FROM);
    assert!(
        owned.iter().all(|(_, n)| *n > 0),
        "시험이 모든 표를 채웠다: {owned:?}"
    );
    assert!(settings_rows(&w, FROM) >= 5);
    assert!(package_dir(&w).is_dir() && data_dir(&w).is_dir());
    let before_providers = w.rt.count(&format!(
        "SELECT COUNT(*) FROM plugin_providers v JOIN plugins p USING (plugin_ref) WHERE p.plugin_id = '{FROM}'"
    ));

    // Act
    let log = reconcile_logged(&w);

    // Assert — 폴더·설정 행(동의·허용 포함)·소유 데이터 0, 목록에서 사라지고 Uninstalled 1회
    assert!(!package_dir(&w).exists() && !data_dir(&w).exists());
    assert_eq!(settings_rows(&w, FROM), 0);
    assert_eq!(w.row("plugin_meta_consent", FROM), None);
    assert_eq!(w.row("plugin_granted", FROM), None);
    assert!(
        counts(&w, FROM).iter().all(|(_, n)| *n == 0),
        "{:?}",
        counts(&w, FROM)
    );
    assert!(!listed(&w, FROM));
    assert_eq!(uninstalled(&w), 1);
    // Assert — 표지·레지스트리는 남고, 동봉 목록 밖이라 "제거함" 기록은 없다
    assert!(w.row(MERGED, FROM).is_some() && w.marker().is_some());
    assert_eq!(w.row("plugin_bundled_removed", FROM), None);
    assert_eq!(
        w.rt.count(&format!(
            "SELECT COUNT(*) FROM plugins WHERE plugin_id = '{FROM}'"
        )),
        1
    );
    assert_eq!(
        w.rt.count(&format!(
            "SELECT COUNT(*) FROM plugin_providers v JOIN plugins p USING (plugin_ref) WHERE p.plugin_id = '{FROM}'"
        )),
        before_providers
    );
    // Assert — 로그에 id 만, 키는 없다
    assert!(log.contains("retired bundled plugin removed"));
    assert!(!log.contains(SECRET));
}

#[test]
fn t_tretire_02_series_mapper_and_tmdb_data_are_untouched_and_both_stay_enabled() {
    // Arrange — 이관(merge)이 끝난 뒤·분리 전 series-mapper 의 행 수·연결 내용. 분리 이관은 원본의 요청 행을 지우므로(설계) 그 표만 비교에서 뺀다
    let w = world(false);
    let sm_counts = || -> Vec<_> {
        counts(&w, SM)
            .into_iter()
            .filter(|(t, _)| *t != "tmdb_requests")
            .collect()
    };
    let sm_before = sm_counts();
    w.upgrade(true);
    let links = |w: &World| -> Vec<_> {
        w.links(SM)
            .into_iter()
            .map(|(k, o, s, t, _)| (k, o, s, t))
            .collect()
    };
    let sm_links = links(&w);
    assert!(sm_links.iter().any(|l| l.1 == "user"));

    // Act
    w.reconcile();

    // Assert — series-mapper: 모든 표 행 수·연결(사용자 고정 포함, 작성자만 채택으로 바뀐다)이 같다
    assert!(!listed(&w, FROM), "제거가 실제로 일어났다");
    assert_eq!(sm_counts(), sm_before);
    assert_eq!(links(&w), sm_links);
    // Assert — 보강 채택(`enrich_plugin_ref` → tmdb)이 살아 있고 tmdb 소유 캐시도 그대로다
    let adopted = w
        .links(SM)
        .iter()
        .filter(|l| l.4.as_deref() == Some(E))
        .count() as i64;
    let m = w.marker().expect("split marker");
    assert!(adopted > 0 && adopted == m["adopted"].as_i64().unwrap());
    assert_eq!(w.count_of("tmdb_cache", E), m["cache"].as_i64().unwrap());
    assert!(!w.cache(E).is_empty());
    assert!(w.info(SM).enabled && w.info(E).enabled);
    assert!(!listed(&w, FROM));
}

#[test]
fn t_tretire_03_without_the_split_marker_the_plugin_stays_installed_and_disabled() {
    // Arrange — tmdb 가 동봉되지 않아 분리 이관이 연기된다
    let w = world(false);

    // Act — 두 번 시작해도
    w.reconcile();
    w.reconcile();

    // Assert — 키 보충 원천(설정 파일)·설치본·데이터가 그대로
    assert_eq!(w.marker(), None);
    assert!(listed(&w, FROM) && !w.info(FROM).enabled);
    assert!(package_dir(&w).is_dir() && data_dir(&w).is_dir());
    assert!(settings_rows(&w, FROM) >= 5);
    assert!(counts(&w, FROM).iter().all(|(_, n)| *n > 0));
    assert_eq!(uninstalled(&w), 0);
}

#[test]
fn t_tretire_04_a_user_installed_copy_with_the_same_id_is_left_alone_and_enabled() {
    // Arrange — 사용자가 직접 설치한 같은 id (켜짐) + 분리 이관 조건 충족
    let w = old_app(Old::default());
    seed_old_data(&w);
    let dir = w.rt.fixture("other", "mine/tmdb-mapper");
    w.rt.patch(&dir, "plugin.json", |s| {
        s.replace("com.example.other", FROM)
    });
    w.rt.rt
        .install(&dir, FROM, "0.5.0", vec!["kv.read".into()], EN)
        .unwrap();
    assert_eq!(w.info(FROM).origin, Origin::User);
    w.upgrade(true);
    w.rt.events.lock().unwrap().clear();

    // Act
    w.reconcile();
    w.reconcile();

    // Assert — 이관·분리 표지는 있지만 제거되지 않고 켜진 채
    assert!(w.marker().is_some() && w.row(MERGED, FROM).is_some());
    let p = w.info(FROM);
    assert!(p.enabled && p.origin == Origin::User);
    assert!(package_dir(&w).is_dir());
    assert!(w.row("plugin_installed", FROM).is_some());
    assert_eq!(uninstalled(&w), 0);
}

#[test]
fn t_tretire_05_the_second_start_changes_nothing_and_never_re_runs_the_merge() {
    // Arrange — 안내를 닫고(표지) 첫 시작에서 제거
    let w = world(true);
    w.rt.rt.dismiss_merge_notice(SM, EN).unwrap();
    w.reconcile();
    assert!(!listed(&w, FROM));
    let (merged, split, dismissed) = (w.row(MERGED, FROM), w.marker(), w.row(DISMISSED, FROM));
    assert!(merged.is_some() && split.is_some() && dismissed.is_some());
    let (events, sm_counts) = (w.rt.events().len(), counts(&w, SM));
    let registry =
        w.rt.count("SELECT COUNT(*) FROM plugins WHERE plugin_id LIKE 'app.velio.%'");
    let links = w.links(SM);

    // Act
    let changed = w.reconcile();

    // Assert — 알림·데이터·표지 모두 그대로, 이관이 다시 돌아 연결을 되살리지 않는다
    assert_eq!(changed, 0);
    assert_eq!(w.rt.events().len(), events);
    assert_eq!(uninstalled(&w), 1);
    assert_eq!(
        (w.row(MERGED, FROM), w.marker(), w.row(DISMISSED, FROM)),
        (merged, split, dismissed)
    );
    assert_eq!(counts(&w, SM), sm_counts);
    assert_eq!(w.links(SM), links);
    assert_eq!(counts(&w, FROM).iter().map(|(_, n)| n).sum::<i64>(), 0);
    assert_eq!(
        w.rt.count("SELECT COUNT(*) FROM plugins WHERE plugin_id LIKE 'app.velio.%'"),
        registry
    );
    assert!(!listed(&w, FROM));
}

#[cfg(windows)]
#[test]
fn t_tretire_06_a_locked_package_folder_does_not_stop_the_start() {
    use std::os::windows::fs::OpenOptionsExt;

    // Arrange — 패키지 파일 하나를 배타적으로 열어 둔다(폴더 삭제가 실패한다)
    let w = world(true);
    let version_dir = fs::read_dir(package_dir(&w))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.is_dir())
        .expect("version folder");
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(version_dir.join("plugin.json"))
        .unwrap();

    // Act
    let log = reconcile_logged(&w);
    drop(held);

    // Assert — 시작은 계속되고(패닉 없음) DB 쪽 제거는 끝났다. 폴더 잔재는 부팅 정리가 지운다
    assert!(log.contains("plugin folder not removed"), "{log}");
    assert_eq!(w.row("plugin_installed", FROM), None);
    assert!(!listed(&w, FROM));
    assert_eq!(uninstalled(&w), 1);
    assert!(counts(&w, FROM).iter().all(|(_, n)| *n == 0));
    assert!(w.info(SM).enabled && w.info(E).enabled);
}
