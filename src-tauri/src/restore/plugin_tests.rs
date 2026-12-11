// Categories: Business rule (01 설정 병합 매트릭스, 02 설치되지 않은 플러그인 데이터 삭제, 04 철회) /
// Validation (03 구 표지 호환·로그 안전, 05 V26 이전 스키마 백업) / Concurrency (06 재적용 멱등).
// 실제 SQLite 임시 파일 + 주입 시계. 사용자 복원은 표지 + `apply_pending` 으로 실제 경로를 탄다.
use std::collections::{BTreeMap, BTreeSet};

use mam_core::storage::DataPaths;
use mam_db::plugin_settings::{
    BUNDLED_REMOVED, ENABLED, FEED_CURSOR, GRANTED, INSTALLED, ORIGIN, PKG_HASH, REPROCESS,
    granted_to_raw, load_prefixed, put,
};
use mam_db::{BackupInfo, BackupKind, create_backup};
use rusqlite::Connection;

use super::post::read_kept;
use super::test_support::*;
use super::{KeptState, RestoreMarker, StartupRestore, apply_pending, write_marker};
use crate::startup::Boot;

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

fn state(
    c: &Connection,
    id: &str,
    version: &str,
    enabled: bool,
    granted: &[&str],
    cursor: Option<i64>,
) {
    put(
        c,
        INSTALLED,
        id,
        &format!("{{\"version\":\"{version}\",\"installedAt\":1}}"),
    )
    .unwrap();
    put(c, ENABLED, id, &enabled.to_string()).unwrap();
    put(c, GRANTED, id, &granted_to_raw(&set(granted))).unwrap();
    if let Some(n) = cursor {
        put(c, FEED_CURSOR, id, &n.to_string()).unwrap();
    }
}

fn wipe_plugin_settings(c: &Connection) {
    c.execute(
        "DELETE FROM settings WHERE key LIKE 'plugin\\_%' ESCAPE '\\'",
        [],
    )
    .unwrap();
}

fn plugin_data(c: &Connection, plugin: &str, assets: &[i64]) {
    let plugin_ref = mam_db::plugin_registry::ensure(c, plugin).unwrap();
    let provider_ref = mam_db::plugin_registry::ensure_provider(c, plugin_ref, "p").unwrap();
    for a in assets {
        c.execute(
            "INSERT INTO plugin_kv (plugin_ref, asset_id, key, value, updated_at) VALUES (?1, ?2, 'k', '1', 0)",
            (plugin_ref, a),
        )
        .unwrap();
        c.execute(
            "INSERT INTO plugin_tasks (plugin_ref, provider_ref, asset_id, target_revision, updated_at) VALUES (?1, ?2, ?3, 1, 0)",
            (plugin_ref, provider_ref, a),
        )
        .unwrap();
    }
    c.execute(
        "INSERT INTO plugin_kv (plugin_ref, asset_id, key, value, updated_at) VALUES (?1, NULL, 'g', '1', 0)",
        [plugin_ref],
    )
    .unwrap();
}

fn backup_now(paths: &DataPaths) -> BackupInfo {
    create_backup(
        &paths.db(),
        &paths.backups(),
        BackupKind::Auto,
        7,
        &[],
        &TestClock::new(),
    )
    .unwrap()
}

/// 현재 값을 읽어 표지를 쓰고 기동 경로로 복원을 적용한다
fn restore_with_current(paths: &DataPaths, info: &BackupInfo, kept: KeptState) {
    let marker = RestoreMarker {
        requested_at: T0,
        backup: paths.backups().join(&info.file_name),
        backup_file: info.file_name.clone(),
        backup_created_at: info.created_at,
        kept,
        attempts: 0,
    };
    write_marker(paths, &marker).unwrap();
    assert_eq!(run_boot(paths, &TestClock::new()), Boot::Run);
}

fn raw(paths: &DataPaths, prefix: &str) -> BTreeMap<String, String> {
    load_prefixed(&conn(paths), prefix).unwrap()
}

#[test]
fn t_restore_plugin_01_settings_merge_follows_the_most_restrictive_side() {
    // Arrange: 백업 시점 상태 -> 백업 -> 현재 상태 (설치 목록·버전·활성·권한이 다르다)
    let (_d, paths) = data_dir();
    {
        let c = conn(&paths);
        state(&c, "tt", "1.0.0", true, &["a", "b", "c"], Some(42));
        state(&c, "tf", "1.0.0", false, &["a"], Some(7)); // 백업은 꺼짐
        state(&c, "ft", "1.0.0", true, &["a"], None); // 현재는 꺼짐
        state(&c, "ff", "1.0.0", false, &[], None);
        state(&c, "old", "1.0.0", true, &["a"], Some(9)); // 현재 설치되지 않음
    }
    let info = backup_now(&paths);
    {
        let c = conn(&paths);
        wipe_plugin_settings(&c);
        state(&c, "tt", "2.0.0", true, &["b", "c", "d"], Some(1000)); // 현재: 새 버전, 권한 b c d
        state(&c, "tf", "2.0.0", true, &["a"], None);
        state(&c, "ft", "2.0.0", false, &["a"], None);
        state(&c, "ff", "2.0.0", false, &[], None);
        state(&c, "newer", "1.0.0", true, &["x"], None); // 백업에 없는 플러그인
    }
    let kept = read_kept(&conn(&paths)).unwrap();

    // Act
    restore_with_current(&paths, &info, kept);

    // Assert: installed = 현재 값, enabled = 현재 && 백업, granted = 현재 ∩ 백업, cursor = 백업 값
    let installed = raw(&paths, INSTALLED);
    assert_eq!(
        installed.keys().cloned().collect::<Vec<_>>(),
        ["ff", "ft", "newer", "tf", "tt"]
    );
    assert!(installed["tt"].contains("2.0.0") && installed["newer"].contains("1.0.0"));
    let enabled: BTreeMap<_, _> = raw(&paths, ENABLED).into_iter().collect();
    assert_eq!(
        enabled,
        BTreeMap::from([
            ("ff".to_owned(), "false".to_owned()),
            ("ft".to_owned(), "false".to_owned()),
            ("newer".to_owned(), "false".to_owned()), // 백업에 키 없음 = false
            ("tf".to_owned(), "false".to_owned()),
            ("tt".to_owned(), "true".to_owned()),
        ])
    );
    let granted = raw(&paths, GRANTED);
    assert_eq!(granted["tt"], "[\"b\",\"c\"]");
    assert_eq!(granted["tf"], "[\"a\"]");
    assert_eq!(granted["newer"], "[]", "nothing was granted in the backup");
    assert_eq!(granted["ff"], "[]");
    let cursors = raw(&paths, FEED_CURSOR);
    assert_eq!(cursors.get("tt").map(String::as_str), Some("42"));
    assert_eq!(cursors.get("tf").map(String::as_str), Some("7"));
    assert!(!cursors.contains_key("old") && !cursors.contains_key("newer"));
    assert!(
        !installed.contains_key("old")
            && !enabled.contains_key("old")
            && !granted.contains_key("old")
    );
}

#[test]
fn t_restore_plugin_02_rows_of_plugins_that_are_not_installed_now_are_deleted_after_restore() {
    // Arrange: 백업에는 old·tt 의 KV·작업이 있다 (자산 3개, 전역 KV 포함). 현재 설치: tt 만
    let (_d, paths) = data_dir();
    {
        let c = conn(&paths);
        let assets: Vec<i64> = (0..3).map(|_| insert_asset(&c)).collect();
        plugin_data(&c, "old", &assets);
        plugin_data(&c, "tt", &assets[..2]);
        state(&c, "old", "1.0.0", true, &[], None);
        state(&c, "tt", "1.0.0", true, &[], None);
    }
    let info = backup_now(&paths);
    {
        let c = conn(&paths);
        wipe_plugin_settings(&c);
        state(&c, "tt", "1.0.0", true, &[], None);
    }
    let kept = read_kept(&conn(&paths)).unwrap();

    // Act
    restore_with_current(&paths, &info, kept);

    // Assert: old 는 두 표에서 모두 사라지고 tt 는 그대로
    for table in ["plugin_kv", "plugin_tasks"] {
        assert_eq!(
            count(
                &paths,
                &format!(
                    "SELECT COUNT(*) FROM {table} JOIN plugins USING (plugin_ref) WHERE plugin_id = 'old'"
                )
            ),
            0,
            "{table}"
        );
    }
    assert_eq!(
        count(
            &paths,
            "SELECT COUNT(*) FROM plugin_kv JOIN plugins USING (plugin_ref) WHERE plugin_id = 'tt'"
        ),
        3,
        "2 asset rows + 1 global"
    );
    assert_eq!(
        count(
            &paths,
            "SELECT COUNT(*) FROM plugin_tasks JOIN plugins USING (plugin_ref) WHERE plugin_id = 'tt'"
        ),
        2
    );
    assert_eq!(
        count(&paths, "SELECT COUNT(*) FROM media_assets"),
        3,
        "assets are never touched"
    );
}

#[test]
fn t_restore_plugin_03_old_markers_without_plugins_still_deserialize_and_debug_hides_values() {
    // Arrange: `plugins` 키가 없는 구 표지 (ai_keys 도 없는 더 오래된 형태)
    let json = r#"{"passwordHash":null,"authExemptMinutes":null,"consent":{"given":false,"at":null},"sequences":{}}"#;

    // Act
    let kept: KeptState = serde_json::from_str(json).unwrap();

    // Assert: 설치 없음 -> 복원 시 모든 플러그인 데이터가 정리 대상이다 (fail closed)
    assert!(kept.plugins.installed.is_empty() && kept.plugins.enabled.is_empty());
    let mut with = kept.clone();
    with.plugins
        .installed
        .insert("p".into(), "{\"version\":\"SECRET-1.2.3\"}".into());
    let shown = format!("{with:?}");
    assert!(!shown.contains("SECRET-1.2.3"), "{shown}");
    // 직렬화 왕복
    let back: KeptState = serde_json::from_str(&serde_json::to_string(&with).unwrap()).unwrap();
    assert_eq!(back, with);
}

#[test]
fn t_restore_plugin_04_auto_recovery_disables_every_plugin_and_clears_grants_keeping_installs() {
    // Arrange: 활성 + 권한이 있는 플러그인 2개를 담은 백업, 그 뒤 DB 손상
    let (_d, paths) = data_dir();
    {
        let c = conn(&paths);
        state(&c, "a", "1.0.0", true, &["x"], Some(5));
        state(&c, "b", "1.0.0", false, &["y"], None);
    }
    backup_now(&paths);
    overwrite_with_garbage(&paths);

    // Act
    assert_eq!(run_boot(&paths, &TestClock::new()), Boot::Run);

    // Assert
    assert_eq!(
        raw(&paths, ENABLED),
        BTreeMap::from([("a".into(), "false".into()), ("b".into(), "false".into())])
    );
    assert!(raw(&paths, GRANTED).is_empty());
    assert_eq!(
        raw(&paths, INSTALLED).len(),
        2,
        "installs and cursors stay; the user re-enables and re-grants"
    );
    assert_eq!(raw(&paths, FEED_CURSOR).len(), 1);
}

#[test]
fn t_restore_plugin_05_backup_from_before_the_plugin_tables_restores_without_error() {
    // T-pref-10 (pre-V26 backup: purge_uninstalled is a no-op; all four plugin tables are dropped below)
    // Arrange: V26 표가 없는 백업을 흉내 낸다 (표를 지운 뒤 백업) — 현재는 플러그인이 설치돼 있다
    let (_d, paths) = data_dir();
    {
        let c = conn(&paths);
        c.execute_batch("DROP TABLE plugin_tasks; DROP TABLE plugin_kv; DROP TABLE plugin_providers; DROP TABLE plugins;").unwrap();
    }
    let info = backup_now(&paths);
    let kept = {
        let c = conn(&paths);
        state(&c, "p", "1.0.0", true, &["x"], None);
        read_kept(&c).unwrap()
    };

    // Act: 복원 후처리는 표 유무를 확인하고 건너뛴다
    let marker = RestoreMarker {
        requested_at: T0,
        backup: paths.backups().join(&info.file_name),
        backup_file: info.file_name.clone(),
        backup_created_at: info.created_at,
        kept,
        attempts: 0,
    };
    write_marker(&paths, &marker).unwrap();
    let applied = apply_pending(&paths).unwrap();

    // Assert
    assert_eq!(applied, StartupRestore::Applied(info.file_name));
    assert_eq!(
        raw(&paths, INSTALLED).keys().cloned().collect::<Vec<_>>(),
        ["p"]
    );
    assert_eq!(
        raw(&paths, ENABLED).get("p").map(String::as_str),
        Some("false"),
        "not enabled in the backup"
    );
}

#[test]
fn t_restore_plugin_06_applying_the_same_marker_twice_gives_the_same_result() {
    // Arrange
    let (_d, paths) = data_dir();
    {
        let c = conn(&paths);
        let a = insert_asset(&c);
        plugin_data(&c, "old", &[a]);
        state(&c, "tt", "1.0.0", true, &["a", "b"], Some(3));
    }
    let info = backup_now(&paths);
    let kept = {
        let c = conn(&paths);
        wipe_plugin_settings(&c);
        state(&c, "tt", "1.0.0", true, &["b"], None);
        read_kept(&c).unwrap()
    };
    let marker = RestoreMarker {
        requested_at: T0,
        backup: paths.backups().join(&info.file_name),
        backup_file: info.file_name.clone(),
        backup_created_at: info.created_at,
        kept: kept.clone(),
        attempts: 0,
    };

    // Act: 두 번 적용 (중단 후 재시도 흉내) — 두 번째는 이미 복원된 DB 위에 후처리만 다시
    write_marker(&paths, &marker).unwrap();
    apply_pending(&paths).unwrap();
    let first = (
        raw(&paths, GRANTED),
        raw(&paths, ENABLED),
        raw(&paths, FEED_CURSOR),
    );
    super::post::finish_user_restore(&paths, &kept).unwrap();

    // Assert
    assert_eq!(
        (
            raw(&paths, GRANTED),
            raw(&paths, ENABLED),
            raw(&paths, FEED_CURSOR)
        ),
        first
    );
    assert_eq!(first.0["tt"], "[\"b\"]");
    assert_eq!(count(&paths, "SELECT COUNT(*) FROM plugin_kv"), 0);
}

#[test]
fn t_pref_08_restore_uses_the_backups_own_registry_even_when_the_integer_refs_differ_from_the_current_db()
 {
    // Arrange: 백업 레지스트리 B=1, A=2 (둘 다 데이터 있음). 현재 DB 는 A=1, B=2 로 다시 만든 상태 — 현재 설치: A 만
    let (_d, paths) = data_dir();
    {
        let c = conn(&paths);
        let asset = insert_asset(&c);
        for id in ["com.b", "com.a"] {
            plugin_data(&c, id, &[asset]);
            mam_db::plugin_kv::upsert(&c, id, None, "marker", "\"backup\"", 0).unwrap();
        }
        state(&c, "com.a", "1.0.0", true, &[], None);
        assert_eq!(
            mam_db::plugin_registry::lookup(&c, "com.b").unwrap(),
            Some(1)
        );
        assert_eq!(
            mam_db::plugin_registry::lookup(&c, "com.a").unwrap(),
            Some(2)
        );
    }
    let info = backup_now(&paths);
    let kept = {
        let c = conn(&paths);
        c.execute_batch("DELETE FROM plugin_tasks; DELETE FROM plugin_kv; DELETE FROM plugin_providers; DELETE FROM plugins;").unwrap();
        for id in ["com.a", "com.b"] {
            mam_db::plugin_kv::upsert(&c, id, None, "marker", "\"current\"", 0).unwrap();
        }
        assert_eq!(
            mam_db::plugin_registry::lookup(&c, "com.a").unwrap(),
            Some(1)
        );
        wipe_plugin_settings(&c);
        state(&c, "com.a", "1.0.0", true, &[], None);
        read_kept(&c).unwrap()
    };

    // Act
    restore_with_current(&paths, &info, kept);

    // Assert: A 는 백업 데이터(문자열 API 로 읽는다), B 는 지워지고, 레지스트리 행은 남으며, FK 위반 없음
    let c = conn(&paths);
    assert_eq!(
        mam_db::plugin_kv::get(&c, "com.a", None, "marker")
            .unwrap()
            .as_deref(),
        Some("\"backup\"")
    );
    assert_eq!(
        mam_db::plugin_kv::get(&c, "com.b", None, "marker").unwrap(),
        None
    );
    assert_eq!(
        mam_db::plugin_registry::lookup(&c, "com.a").unwrap(),
        Some(2),
        "백업 DB 의 정수 키 그대로"
    );
    assert_eq!(
        mam_db::plugin_data::data_plugin_ids(&c).unwrap(),
        set(&["com.a"])
    );
    assert_eq!(count(&paths, "SELECT COUNT(*) FROM plugin_tasks"), 1);
    assert_eq!(
        count(&paths, "SELECT COUNT(*) FROM pragma_foreign_key_check"),
        0
    );
}

#[test]
fn t_pref_09_a_plugin_installed_now_but_absent_from_the_backup_registry_gets_a_fresh_ref_on_first_write()
 {
    // Arrange: 백업에는 레지스트리 행이 없다 (플러그인 데이터 없음). 현재는 `new` 가 설치돼 있다
    let (_d, paths) = data_dir();
    let info = backup_now(&paths);
    let kept = {
        let c = conn(&paths);
        state(&c, "new", "1.0.0", true, &["kv.write"], None);
        read_kept(&c).unwrap()
    };
    restore_with_current(&paths, &info, kept);

    // Act: 복원 뒤 첫 쓰기 (게이트웨이 `kv.set` 과 같은 함수)
    let c = conn(&paths);
    assert_eq!(
        mam_db::plugin_registry::lookup(&c, "new").unwrap(),
        None,
        "읽기만으로는 행이 생기지 않는다"
    );
    mam_db::plugin_kv::upsert(&c, "new", None, "k", "1", 0).unwrap();

    // Assert
    assert_eq!(
        mam_db::plugin_kv::get(&c, "new", None, "k")
            .unwrap()
            .as_deref(),
        Some("1")
    );
    assert_eq!(
        count(&paths, "SELECT COUNT(*) FROM pragma_foreign_key_check"),
        0
    );
}

#[test]
fn t_pbundled_12_restore_keeps_the_current_origin_and_removed_records() {
    // Arrange: 백업 시점 — a 는 사용자 설치본(user), b 는 기본 제공(bundled), c 는 제거 기록 없음
    let (_d, paths) = data_dir();
    {
        let c = conn(&paths);
        state(&c, "a", "1.0.0", false, &[], None);
        put(&c, ORIGIN, "a", "user").unwrap();
        state(&c, "b", "1.0.0", false, &[], None);
        put(&c, ORIGIN, "b", "bundled").unwrap();
    }
    let info = backup_now(&paths);
    // 현재 — a 는 기본 제공으로 되돌렸고, b 는 사용자가 제거했으며(기록 남김), c 는 기본 제공으로 새로 설치됐다
    {
        let c = conn(&paths);
        wipe_plugin_settings(&c);
        state(&c, "a", "2.0.0", false, &[], None);
        put(&c, ORIGIN, "a", "bundled").unwrap();
        put(&c, BUNDLED_REMOVED, "b", "true").unwrap();
        state(&c, "c", "1.0.0", false, &[], None);
        put(&c, ORIGIN, "c", "bundled").unwrap();
    }
    let kept = read_kept(&conn(&paths)).unwrap();
    assert_eq!(kept.plugins.bundled_removed, set(&["b"]));

    // Act
    restore_with_current(&paths, &info, kept);

    // Assert: 출처·제거 기록 모두 현재 값 — 백업 값으로 되감기지 않는다
    assert_eq!(
        raw(&paths, ORIGIN),
        BTreeMap::from([
            ("a".into(), "bundled".into()),
            ("c".into(), "bundled".into())
        ])
    );
    assert_eq!(
        raw(&paths, BUNDLED_REMOVED),
        BTreeMap::from([("b".into(), "true".into())])
    );
}

#[test]
fn t_pbundled_12b_marker_from_an_older_app_without_origin_fields_still_parses() {
    // Arrange: 출처·제거 기록 필드가 없는 구 표지의 plugins 문서
    let doc = r#"{"installed":{"a":"{}"},"enabled":["a"],"granted":{"a":["x"]}}"#;

    // Act
    let kept: super::KeptPlugins = serde_json::from_str(doc).unwrap();

    // Assert
    assert!(kept.origin.is_empty() && kept.bundled_removed.is_empty());
    assert_eq!(kept.installed.len(), 1);
}

#[test]
fn t_preproc_restore_01_package_hash_follows_the_current_install_and_the_reprocess_marker_follows_the_backup()
 {
    // Arrange: 백업 시점 — a·b 설치, 해시 h-old, 재처리 표지(진행 중) 둘 다 있음
    let (_d, paths) = data_dir();
    {
        let c = conn(&paths);
        for id in ["a", "b"] {
            state(&c, id, "1.0.0", false, &[], Some(1));
            put(&c, PKG_HASH, id, "h-old").unwrap();
            put(&c, REPROCESS, id, r#"{"since":1,"p":null,"a":0}"#).unwrap();
        }
    }
    let info = backup_now(&paths);
    // 현재 — a 는 새 패키지(h-new), b 는 제거됐고 c 가 새로 설치됐다
    {
        let c = conn(&paths);
        wipe_plugin_settings(&c);
        state(&c, "a", "1.1.0", false, &[], None);
        put(&c, PKG_HASH, "a", "h-new").unwrap();
        state(&c, "c", "1.0.0", false, &[], None);
        put(&c, PKG_HASH, "c", "h-c").unwrap();
    }
    let kept = read_kept(&conn(&paths)).unwrap();
    assert_eq!(kept.plugins.pkg_hash.len(), 2);

    // Act
    restore_with_current(&paths, &info, kept);

    // Assert: 해시는 현재 값(디스크 패키지는 되감지 않는다), 설치되지 않은 b 의 해시·표지는 지워지고 a 의 표지는 백업 값 유지
    assert_eq!(
        raw(&paths, PKG_HASH),
        BTreeMap::from([("a".into(), "h-new".into()), ("c".into(), "h-c".into())])
    );
    assert_eq!(
        raw(&paths, REPROCESS),
        BTreeMap::from([("a".into(), r#"{"since":1,"p":null,"a":0}"#.into())])
    );
}

#[test]
fn t_preproc_restore_02_marker_from_an_older_app_without_pkg_hash_still_parses() {
    let kept: super::KeptPlugins =
        serde_json::from_str(r#"{"installed":{"a":"{}"},"enabled":["a"]}"#).unwrap();
    assert!(kept.pkg_hash.is_empty());
}

/// 플러그인 이미지 행 하나 (`plugin_images` — 파일은 따로 만든다)
fn image_row(c: &Connection, plugin: &str, image_id: &str, source_ref: &str) {
    let plugin_ref = mam_db::plugin_registry::ensure(c, plugin).unwrap();
    c.execute(
        "INSERT INTO plugin_images (plugin_ref, image_id, source, source_ref, bytes, width, height, fetched_at, last_used_at)
         VALUES (?1, ?2, 'test', ?3, 4, 1, 1, 1, 1)",
        (plugin_ref, image_id, source_ref),
    )
    .unwrap();
}

#[test]
fn t_pdata_14_restore_removes_plugin_data_of_uninstalled_ids_and_reconciles_installed_ones() {
    // Categories: Business rule / Concurrency(멱등 — 같은 표지를 한 번 더 적용해도 같은 결과는 t_restore_plugin_06 이 다룬다)
    // Arrange: 백업에는 old·tt 의 이미지 행이 있다. 디스크: old(설정+이미지), tt(행 있는 파일·행 없는 파일·파일 없는 행·설정·임시 파일), .trash
    let (_d, paths) = data_dir();
    let (kept_img, orphan_img, missing_img, old_img) = (
        "11111111111111111111111111111111",
        "22222222222222222222222222222222",
        "33333333333333333333333333333333",
        "44444444444444444444444444444444",
    );
    {
        let c = conn(&paths);
        image_row(&c, "com.example.old", old_img, "o.png");
        image_row(&c, "com.example.tt", kept_img, "k.png");
        image_row(&c, "com.example.tt", missing_img, "m.png");
        state(&c, "com.example.old", "1.0.0", true, &[], None);
        state(&c, "com.example.tt", "1.0.0", true, &[], None);
    }
    let layout = mam_core::plugin_files::PluginDataLayout::new(paths.plugin_data());
    let old_dir = layout.ensure_images_dir("com.example.old").unwrap();
    std::fs::write(old_dir.join(format!("{old_img}.webp")), b"old!").unwrap();
    std::fs::write(
        layout.settings_file("com.example.old").unwrap(),
        b"{\"k\":1}",
    )
    .unwrap();
    let tt_images = layout.ensure_images_dir("com.example.tt").unwrap();
    std::fs::write(tt_images.join(format!("{kept_img}.webp")), b"keep").unwrap();
    std::fs::write(tt_images.join(format!("{orphan_img}.webp")), b"orph").unwrap();
    std::fs::write(tt_images.join(".left.tmp"), b"tmp").unwrap();
    // 크래시 잔여물 — 쓰는 중으로 보호되지 않도록 수정 시각을 보호 시간(TMP_GRACE) 밖으로 돌린다
    std::fs::OpenOptions::new()
        .write(true)
        .open(tt_images.join(".left.tmp"))
        .unwrap()
        .set_modified(
            std::time::SystemTime::now()
                - mam_core::plugin_files::images::TMP_GRACE
                - std::time::Duration::from_secs(60),
        )
        .unwrap();
    std::fs::write(
        layout.settings_file("com.example.tt").unwrap(),
        b"{\"k\":2}",
    )
    .unwrap();
    let trash = paths.plugin_data().join(".trash");
    std::fs::create_dir_all(&trash).unwrap();
    let info = backup_now(&paths);
    let kept = {
        let c = conn(&paths);
        wipe_plugin_settings(&c);
        state(&c, "com.example.tt", "1.0.0", true, &[], None);
        read_kept(&c).unwrap()
    };

    // Act
    restore_with_current(&paths, &info, kept);

    // Assert: 미설치 id 폴더(설정 포함)는 사라지고 휴지통 폴더는 그대로
    assert!(!paths.plugin_data().join("com.example.old").exists());
    assert!(trash.is_dir());
    // 설치된 id: 짝이 맞는 이미지·설정은 유지, 고아 파일·임시 파일·파일 없는 행은 정리
    assert!(tt_images.join(format!("{kept_img}.webp")).is_file());
    assert!(!tt_images.join(format!("{orphan_img}.webp")).exists());
    assert!(!tt_images.join(".left.tmp").exists());
    assert_eq!(
        std::fs::read(layout.settings_file("com.example.tt").unwrap()).unwrap(),
        b"{\"k\":2}",
        "settings files are never rewound or edited"
    );
    let ids: Vec<String> = conn(&paths)
        .prepare(
            "SELECT image_id FROM plugin_images JOIN plugins USING (plugin_ref) ORDER BY image_id",
        )
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        ids,
        [kept_img.to_owned()],
        "row without file and rows of old are gone"
    );
}

#[test]
fn t_pdata_14b_missing_plugin_data_root_is_not_an_error() {
    // Arrange: plugin-data 폴더가 아직 없다 (지연 생성)
    let (_d, paths) = data_dir();
    let kept = read_kept(&conn(&paths)).unwrap();

    // Act
    let removed = super::plugins::reconcile_plugin_files(&paths, &conn(&paths), &kept.plugins);

    // Assert
    assert_eq!(removed.unwrap(), 0);
}

/// 폴더 트리의 (상대 경로, 내용) 목록 — 정션 시험에서 "대상이 그대로"를 단언한다
fn tree(root: &std::path::Path) -> Vec<(String, Option<Vec<u8>>)> {
    fn walk(
        dir: &std::path::Path,
        base: &std::path::Path,
        out: &mut Vec<(String, Option<Vec<u8>>)>,
    ) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            let rel = p.strip_prefix(base).unwrap().to_string_lossy().into_owned();
            if p.is_dir() {
                out.push((rel, None));
                walk(&p, base, out);
            } else {
                out.push((rel, Some(std::fs::read(&p).unwrap())));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

#[test]
fn t_pdata_14c_restore_cleanup_only_touches_folders_named_like_plugin_ids() {
    // Categories: Business rule / Validation(폴더 이름) — `is_valid_plugin_id` 만으로는 단일 세그먼트 이름이 통과한다
    // Arrange: 설치된 플러그인이 없고, plugin-data 아래에 ID 문법이 아닌 이름의 폴더(사용자가 둔 것)와 ID 폴더가 섞여 있다
    let (_d, paths) = data_dir();
    let root = paths.plugin_data();
    for name in ["vacation", "2024", "my-photos", "com.example.gone"] {
        std::fs::create_dir_all(root.join(name)).unwrap();
        std::fs::write(root.join(name).join("f.txt"), name).unwrap();
    }
    let kept = read_kept(&conn(&paths)).unwrap();

    // Act
    let removed = super::plugins::reconcile_plugin_files(&paths, &conn(&paths), &kept.plugins);

    // Assert: 매니페스트 ID 형태의 미설치 폴더만 지운다
    assert_eq!(removed.unwrap(), 1);
    assert!(!root.join("com.example.gone").exists());
    for name in ["vacation", "2024", "my-photos"] {
        assert_eq!(
            std::fs::read(root.join(name).join("f.txt")).unwrap(),
            name.as_bytes()
        );
    }
}

#[cfg(windows)]
#[test]
fn t_pdata_14d_restore_cleanup_does_nothing_when_the_data_root_is_a_junction() {
    // Categories: Business rule(원본 보호) / External(정션)
    // Arrange: plugin-data 자체가 MAMData 밖(원본 폴더 대역)을 가리키는 정션 — 대상에 ID 문법을 만족하는 폴더와 아닌 폴더가 있다
    let (d, paths) = data_dir();
    let out = d.path().join("outside");
    for name in ["vacation", "2024", "com.example.gone", ".trash"] {
        std::fs::create_dir_all(out.join(name)).unwrap();
        std::fs::write(out.join(name).join("f.txt"), name).unwrap();
    }
    std::fs::write(out.join("loose.txt"), "loose").unwrap();
    let st = std::process::Command::new("cmd")
        .args(["/D", "/C", "mklink", "/J"])
        .arg(paths.plugin_data())
        .arg(&out)
        .stdout(std::process::Stdio::null())
        .status()
        .expect("mklink");
    assert!(st.success());
    let before = tree(&out);
    let kept = read_kept(&conn(&paths)).unwrap();

    // Act
    let removed = super::plugins::reconcile_plugin_files(&paths, &conn(&paths), &kept.plugins);

    // Assert: 아무것도 지우지 않는다 (대상 트리가 바이트 단위로 같다)
    assert_eq!(removed.unwrap(), 0);
    assert_eq!(tree(&out), before, "junction target must be unchanged");
}
