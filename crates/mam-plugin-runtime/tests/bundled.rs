//! 동봉(기본 제공) 플러그인 시험 (T-pbundled-01..11, 13, 14) — 분류: Happy / Business rule(제거 기억·사용자 수정본 보호·동의 게이트 ON) /
//! Validation(복사 대상 거부) / External(동봉 손상) / Concurrency(재시작 멱등). 실제 SQLite·실제 설치 흐름·임시 폴더 동봉 루트.
//! T-pbundled-12(복원)는 `src-tauri/src/restore/plugin_tests.rs`.
use crate::common_rt;

use std::fs;
use std::path::{Path, PathBuf};

use common_rt::{EN, Rt, snapshot};
use mam_plugin_runtime::install::bundled_copy::{
    MSG_BAD_DEST, MSG_EXISTS, MSG_OVERLAPS_DATA, MSG_OVERLAPS_MANAGED,
};
use mam_plugin_runtime::{ChangeReason, InstallError, Origin, Permission, PluginStatus};

const BASIC: &str = "com.example.basic";
const OTHER: &str = "com.example.other";

/// 동봉 루트 `src/bundled` 에 픽스처 `other`(kv.read 1개, 0.5.0)를 복사한다
fn setup() -> (Rt, PathBuf, PathBuf) {
    let rt = Rt::with(None, "0.2.0");
    let root = rt.src_root.join("bundled");
    fs::create_dir_all(&root).unwrap();
    let other = rt.fixture("other", "bundled/other");
    (rt, root, other)
}

fn bump(rt: &Rt, dir: &Path, from: &str, to: &str) {
    rt.patch(dir, "plugin.json", |t| {
        t.replace(
            &format!("\"version\": \"{from}\""),
            &format!("\"version\": \"{to}\""),
        )
    });
}

fn add_perm(rt: &Rt, dir: &Path) {
    rt.patch(dir, "plugin.json", |t| {
        t.replace("\"kv.read\"", "\"kv.read\", \"tag.write\"")
    });
}

fn add_managed_root(rt: &Rt, root: &Path, hidden: bool) {
    let (mount, rel) = (
        root.parent().unwrap().to_string_lossy().into_owned(),
        root.file_name().unwrap().to_string_lossy().into_owned(),
    );
    let key = format!("vol-{}", root.display());
    rt.exec(&format!(
        "INSERT INTO volumes (kind, volume_key, label, last_mount_point, last_seen_at) VALUES ('fixed', '{}', 'M', '{}', 1);
         INSERT INTO managed_folders (volume_id, rel_root, path_key, display_path, created_at, hidden)
         SELECT volume_id, '{rel}', '{rel}', '{}', 1, {} FROM volumes WHERE volume_key = '{}'",
        key.replace('\'', "''"),
        mount.replace('\'', "''"),
        root.display().to_string().replace('\'', "''"),
        i32::from(hidden),
        key.replace('\'', "''"),
    ));
}

fn info(rt: &Rt, id: &str) -> mam_plugin_runtime::PluginInfo {
    rt.rt.list(EN).into_iter().find(|p| p.id == id).unwrap()
}

fn row(rt: &Rt, prefix: &str, id: &str) -> Option<String> {
    rt.setting(&format!("{prefix}:{id}"))
}

fn no_protected() -> Vec<PathBuf> {
    Vec::new()
}

#[test]
fn t_pbundled_01_first_run_installs_disabled_with_no_grants_and_origin_bundled() {
    // Arrange
    let (rt, root, other) = setup();
    let before = snapshot(&root);

    // Act
    let changed = rt.rt.reconcile_bundled(&root);

    // Assert
    assert_eq!(changed, 1);
    let p = info(&rt, OTHER);
    assert_eq!(
        (p.status, p.enabled, p.origin, p.bundled_available),
        (PluginStatus::Ok, false, Origin::Bundled, true)
    );
    assert!(p.granted.is_empty());
    assert_eq!(row(&rt, "plugin_enabled", OTHER).as_deref(), Some("false"));
    assert_eq!(row(&rt, "plugin_granted", OTHER).as_deref(), Some("[]"));
    assert_eq!(row(&rt, "plugin_origin", OTHER).as_deref(), Some("bundled"));
    assert!(
        rt.plugins_dir
            .join(OTHER)
            .join("0.5.0")
            .join("plugin.json")
            .is_file()
    );
    assert_eq!(
        rt.events(),
        vec![(OTHER.to_owned(), ChangeReason::Installed)]
    );
    assert_eq!(
        *rt.hooks.installed.lock().unwrap(),
        vec![(OTHER.to_owned(), true)]
    );
    assert_eq!(snapshot(&root), before, "the bundled source is only read");
    let _ = other;
}

#[test]
fn t_pbundled_02_restart_is_idempotent_and_origin_survives_boot() {
    // Arrange
    let (mut rt, root, _o) = setup();
    rt.rt.reconcile_bundled(&root);
    let events = rt.events().len();

    // Act
    rt.reboot(None, "0.2.0");
    let changed = rt.rt.reconcile_bundled(&root);

    // Assert
    assert_eq!(changed, 0);
    assert_eq!(rt.rt.list(EN).len(), 1);
    assert_eq!(info(&rt, OTHER).origin, Origin::Bundled);
    assert_eq!(rt.events().len(), events, "no extra change events");
    assert_eq!(
        rt.count("SELECT COUNT(*) FROM settings WHERE key LIKE 'plugin_installed:%'"),
        1
    );
}

#[test]
fn t_pbundled_03_uninstall_is_remembered_and_reconcile_skips() {
    // Arrange
    let (rt, root, _o) = setup();
    rt.rt.reconcile_bundled(&root);

    // Act
    rt.rt.uninstall(OTHER, true).unwrap();
    let changed = rt.rt.reconcile_bundled(&root);

    // Assert
    assert_eq!(changed, 0);
    assert!(rt.rt.list(EN).is_empty());
    assert_eq!(
        row(&rt, "plugin_bundled_removed", OTHER).as_deref(),
        Some("true")
    );
    assert_eq!(
        row(&rt, "plugin_origin", OTHER),
        None,
        "origin goes with the plugin"
    );
    let listed = rt.rt.list_bundled(EN);
    assert_eq!(
        (
            listed[0].id.as_str(),
            listed[0].installed,
            listed[0].removed
        ),
        (OTHER, false, true)
    );
}

#[test]
fn t_pbundled_03b_uninstalling_a_non_bundled_plugin_writes_no_removed_record() {
    // Arrange — 동봉본이 아닌 id
    let (rt, root, _o) = setup();
    rt.rt.set_bundled_root(&root);
    let dir = rt.fixture("basic", "basic");
    rt.install_basic(&dir);

    // Act
    rt.rt.uninstall(BASIC, true).unwrap();

    // Assert
    assert_eq!(row(&rt, "plugin_bundled_removed", BASIC), None);
}

#[test]
fn t_pbundled_04_reinstall_clears_the_removed_record_and_installs_disabled() {
    // Arrange
    let (rt, root, _o) = setup();
    rt.rt.reconcile_bundled(&root);
    rt.rt.uninstall(OTHER, true).unwrap();

    // Act
    let p = rt.rt.reinstall_bundled(OTHER, EN).unwrap();

    // Assert
    assert_eq!(
        (p.enabled, p.origin, p.version.as_str()),
        (false, Origin::Bundled, "0.5.0")
    );
    assert!(p.granted.is_empty());
    assert_eq!(row(&rt, "plugin_bundled_removed", OTHER), None);
    assert!(!rt.rt.list_bundled(EN)[0].removed);
}

#[test]
fn t_pbundled_04b_reinstall_over_a_user_copy_downgrades_and_keeps_granted_intersection() {
    // Arrange — 사용자 설치본(더 높은 버전·권한 2개)이 동봉본(0.5.0, kv.read)을 덮고 있다
    let (rt, root, _o) = setup();
    rt.rt.set_bundled_root(&root);
    let user = rt.fixture("other", "mine");
    bump(&rt, &user, "0.5.0", "9.0.0");
    add_perm(&rt, &user);
    rt.rt
        .install(
            &user,
            OTHER,
            "9.0.0",
            vec!["kv.read".into(), "tag.write".into()],
            EN,
        )
        .unwrap();
    assert_eq!(info(&rt, OTHER).origin, Origin::User);

    // Act
    let p = rt.rt.reinstall_bundled(OTHER, EN).unwrap();

    // Assert
    assert_eq!(
        (p.version.as_str(), p.origin, p.enabled),
        ("0.5.0", Origin::Bundled, false)
    );
    assert_eq!(
        p.granted,
        vec![Permission::KvRead],
        "granted ∩ bundled declared"
    );
    assert!(!rt.plugins_dir.join(OTHER).join("9.0.0").exists());
}

#[test]
fn t_pbundled_04c_reinstall_of_an_unknown_id_is_not_found() {
    let (rt, root, _o) = setup();
    rt.rt.set_bundled_root(&root);
    assert!(matches!(
        rt.rt.reinstall_bundled("com.example.nope", EN),
        Err(InstallError::NotInstalled)
    ));
}

#[test]
fn t_pbundled_05_newer_bundled_upgrades_and_keeps_enabled_and_grants() {
    // Arrange — 사용자가 허용 후 켰다
    let (rt, root, other) = setup();
    rt.rt.reconcile_bundled(&root);
    rt.rt
        .grant_permissions(OTHER, vec!["kv.read".into()], EN)
        .unwrap();
    rt.rt.set_enabled(OTHER, true, EN).unwrap();
    bump(&rt, &other, "0.5.0", "0.6.0");

    // Act
    let changed = rt.rt.reconcile_bundled(&root);

    // Assert
    assert_eq!(changed, 1);
    let p = info(&rt, OTHER);
    assert_eq!(
        (p.version.as_str(), p.enabled, p.origin),
        ("0.6.0", true, Origin::Bundled)
    );
    assert_eq!(p.granted, vec![Permission::KvRead]);
    assert!(!rt.plugins_dir.join(OTHER).join("0.5.0").exists());
    assert_eq!(
        rt.events().last(),
        Some(&(OTHER.to_owned(), ChangeReason::Upgraded))
    );
}

#[test]
fn t_pbundled_06_upgrade_with_new_permission_disables_and_does_not_grant_it() {
    // Arrange
    let (rt, root, other) = setup();
    rt.rt.reconcile_bundled(&root);
    rt.rt
        .grant_permissions(OTHER, vec!["kv.read".into()], EN)
        .unwrap();
    rt.rt.set_enabled(OTHER, true, EN).unwrap();
    bump(&rt, &other, "0.5.0", "0.6.0");
    add_perm(&rt, &other);

    // Act
    rt.rt.reconcile_bundled(&root);

    // Assert
    let p = info(&rt, OTHER);
    assert_eq!((p.version.as_str(), p.enabled), ("0.6.0", false));
    assert_eq!(
        p.granted,
        vec![Permission::KvRead],
        "the new permission is not granted"
    );
    assert_eq!(row(&rt, "plugin_enabled", OTHER).as_deref(), Some("false"));
    let tail: Vec<_> = rt.events().into_iter().rev().take(2).collect();
    assert_eq!(
        tail,
        vec![
            (OTHER.to_owned(), ChangeReason::Disabled),
            (OTHER.to_owned(), ChangeReason::Upgraded)
        ]
    );
    // 게이트: 새 권한을 허용해야 다시 켠다
    assert!(matches!(
        rt.rt.set_enabled(OTHER, true, EN),
        Err(InstallError::ConsentRequired)
    ));
}

#[test]
fn t_pbundled_06b_upgrade_drops_granted_permissions_the_new_version_no_longer_declares() {
    // Arrange — 0.5.0 은 kv.read + tag.write, 0.6.0 은 kv.read 만
    let (rt, root, other) = setup();
    add_perm(&rt, &other);
    rt.rt.reconcile_bundled(&root);
    rt.rt
        .grant_permissions(OTHER, vec!["kv.read".into(), "tag.write".into()], EN)
        .unwrap();
    rt.rt.set_enabled(OTHER, true, EN).unwrap();
    bump(&rt, &other, "0.5.0", "0.6.0");
    rt.patch(&other, "plugin.json", |t| {
        t.replace("\"kv.read\", \"tag.write\"", "\"kv.read\"")
    });

    // Act
    rt.rt.reconcile_bundled(&root);

    // Assert — 권한은 줄었으므로 켜진 채 유지된다
    let p = info(&rt, OTHER);
    assert_eq!((p.enabled, p.granted), (true, vec![Permission::KvRead]));
}

#[test]
fn t_pbundled_07_user_origin_is_never_upgraded_and_user_install_flips_origin() {
    // Arrange — 동봉본 설치 뒤 사용자가 같은 id 를 폴더에서 설치(출처 -> user)
    let (rt, root, other) = setup();
    rt.rt.reconcile_bundled(&root);
    assert_eq!(info(&rt, OTHER).origin, Origin::Bundled);
    let mine = rt.fixture("other", "mine");
    rt.rt
        .install(&mine, OTHER, "0.5.0", vec!["kv.read".into()], EN)
        .unwrap();
    let after_install = info(&rt, OTHER);
    assert_eq!(after_install.origin, Origin::User);
    assert_eq!(row(&rt, "plugin_origin", OTHER).as_deref(), Some("user"));
    bump(&rt, &other, "0.5.0", "7.0.0");

    // Act
    let changed = rt.rt.reconcile_bundled(&root);

    // Assert
    assert_eq!(changed, 0);
    let p = info(&rt, OTHER);
    assert_eq!(
        (p.version.as_str(), p.origin, p.enabled),
        ("0.5.0", Origin::User, true)
    );
}

#[test]
fn t_pbundled_07b_missing_origin_row_means_user_and_is_not_touched() {
    // Arrange — 출처 기록 이전에 설치된 패키지
    let (mut rt, root, other) = setup();
    rt.rt.reconcile_bundled(&root);
    rt.exec(&format!(
        "DELETE FROM settings WHERE key = 'plugin_origin:{OTHER}'"
    ));
    rt.reboot(None, "0.2.0");
    bump(&rt, &other, "0.5.0", "0.6.0");

    // Act
    let changed = rt.rt.reconcile_bundled(&root);

    // Assert
    assert_eq!(changed, 0);
    assert_eq!(info(&rt, OTHER).origin, Origin::User);
    assert_eq!(info(&rt, OTHER).version, "0.5.0");
}

#[test]
fn t_pbundled_08_consent_gate_blocks_enabling_a_bundled_plugin_until_all_permissions_are_granted() {
    // Arrange — 게이트 ON: 출처 bundled + 선언 권한 2개 중 허용 0/1개
    let (rt, root, other) = setup();
    add_perm(&rt, &other);
    rt.rt.reconcile_bundled(&root);

    // Act / Assert — 허용 없음
    assert!(matches!(
        rt.rt.set_enabled(OTHER, true, EN),
        Err(InstallError::ConsentRequired)
    ));
    // 일부만 허용
    rt.rt
        .grant_permissions(OTHER, vec!["kv.read".into()], EN)
        .unwrap();
    assert!(matches!(
        rt.rt.set_enabled(OTHER, true, EN),
        Err(InstallError::ConsentRequired)
    ));
    assert_eq!(row(&rt, "plugin_enabled", OTHER).as_deref(), Some("false"));
    assert!(!info(&rt, OTHER).enabled);
    // 전부 허용하면 켜진다
    rt.rt
        .grant_permissions(OTHER, vec!["kv.read".into(), "tag.write".into()], EN)
        .unwrap();
    assert!(rt.rt.set_enabled(OTHER, true, EN).unwrap().enabled);
    // 끄기는 언제나 가능
    assert!(!rt.rt.set_enabled(OTHER, false, EN).unwrap().enabled);
}

#[test]
fn t_pbundled_08b_user_origin_can_be_enabled_with_partial_grants() {
    // Arrange — 대조군: 같은 권한 상태라도 출처 user 는 켤 수 있다
    let (rt, _root, other) = setup();
    add_perm(&rt, &other);
    rt.rt
        .install(&other, OTHER, "0.5.0", vec!["kv.read".into()], EN)
        .unwrap();
    rt.rt.set_enabled(OTHER, false, EN).unwrap();

    // Act
    let p = rt.rt.set_enabled(OTHER, true, EN).unwrap();

    // Assert
    assert_eq!(
        (p.origin, p.enabled, p.granted.len()),
        (Origin::User, true, 1)
    );
}

#[test]
fn t_pbundled_09_copy_source_succeeds_without_touching_the_bundled_source() {
    // Arrange
    let (rt, root, other) = setup();
    fs::write(other.join("README.md"), "# readme").unwrap();
    fs::write(other.join("plugin-api.d.ts"), "export {};").unwrap();
    rt.rt.reconcile_bundled(&root);
    let dest = rt.tmp.path().join("work");
    fs::create_dir_all(&dest).unwrap();
    let before = snapshot(&root);

    // Act
    let target = rt
        .rt
        .copy_bundled_source(OTHER, &dest, &no_protected)
        .unwrap();

    // Assert
    assert_eq!(target, dest.join("other"));
    assert_eq!(
        common_rt::file_list(&target),
        vec!["README.md", "main.js", "plugin-api.d.ts", "plugin.json"]
    );
    assert_eq!(
        fs::read(target.join("plugin-api.d.ts")).unwrap(),
        b"export {};",
        "the type definitions are copied so the edit copy type-checks with ./plugin-api.d.ts"
    );
    assert_eq!(
        fs::read(target.join("plugin.json")).unwrap(),
        fs::read(other.join("plugin.json")).unwrap()
    );
    assert_eq!(
        snapshot(&root),
        before,
        "bundled source bytes and mtimes unchanged"
    );
    let leftovers: Vec<_> = fs::read_dir(&dest).unwrap().flatten().collect();
    assert_eq!(leftovers.len(), 1, "no temporary folder remains");
}

#[test]
fn t_pbundled_09b_copy_source_never_overwrites_an_existing_target() {
    // Arrange
    let (rt, root, _o) = setup();
    rt.rt.set_bundled_root(&root);
    let dest = rt.tmp.path().join("work");
    fs::create_dir_all(dest.join("other")).unwrap();
    fs::write(dest.join("other").join("mine.txt"), "keep").unwrap();

    // Act
    let folder = rt.rt.copy_bundled_source(OTHER, &dest, &no_protected);
    assert_eq!(common_rt::file_list(&dest.join("other")), vec!["mine.txt"]);
    fs::remove_dir_all(dest.join("other")).unwrap();
    fs::write(dest.join("other"), "a file").unwrap();
    let file = rt.rt.copy_bundled_source(OTHER, &dest, &no_protected);

    // Assert
    assert!(
        matches!(folder, Err(InstallError::InvalidDest(m)) if m == MSG_EXISTS),
        "{folder:?}"
    );
    assert!(
        matches!(file, Err(InstallError::InvalidDest(m)) if m == MSG_EXISTS),
        "{file:?}"
    );
    assert_eq!(fs::read(dest.join("other")).unwrap(), b"a file");
}

#[test]
fn t_pbundled_09c_copy_source_rejects_bad_destinations() {
    // Arrange
    let (rt, root, _o) = setup();
    rt.rt.set_bundled_root(&root);
    let file = rt.tmp.path().join("a-file");
    fs::write(&file, "x").unwrap();

    // Act / Assert
    for (label, dest) in [
        ("relative", PathBuf::from("work")),
        ("missing", rt.tmp.path().join("missing")),
        ("file", file),
        ("nul", PathBuf::from("C:\\x\0y")),
    ] {
        let r = rt.rt.copy_bundled_source(OTHER, &dest, &no_protected);
        assert!(
            matches!(r, Err(InstallError::InvalidDest(m)) if m == MSG_BAD_DEST),
            "{label}: {r:?}"
        );
    }
    assert!(matches!(
        rt.rt
            .copy_bundled_source("com.example.nope", rt.tmp.path(), &no_protected),
        Err(InstallError::NotInstalled)
    ));
}

#[test]
fn t_pbundled_09d_copy_source_refuses_managed_folders_in_both_directions_including_hidden() {
    // Arrange — 관리 폴더 2개(하나는 숨김). 대상은 그 안쪽·바깥쪽(포함)·같은 경로
    let (rt, root, _o) = setup();
    rt.rt.set_bundled_root(&root);
    let lib = rt.tmp.path().join("Media").join("Library");
    let hidden = rt.tmp.path().join("Media2").join("Secret");
    fs::create_dir_all(lib.join("sub")).unwrap();
    fs::create_dir_all(&hidden).unwrap();
    add_managed_root(&rt, &lib, false);
    add_managed_root(&rt, &hidden, true);
    let before_lib = snapshot(&lib);

    // Act / Assert
    for (label, dest) in [
        ("inside", lib.join("sub")),
        ("same", lib.clone()),
        (
            "parent contains the managed root",
            rt.tmp.path().join("Media"),
        ),
        ("hidden root", hidden.clone()),
    ] {
        let r = rt.rt.copy_bundled_source(OTHER, &dest, &no_protected);
        assert!(
            matches!(r, Err(InstallError::InvalidDest(m)) if m == MSG_OVERLAPS_MANAGED),
            "{label}: {r:?}"
        );
    }
    assert_eq!(
        snapshot(&lib),
        before_lib,
        "nothing was written into the originals"
    );
    assert!(!rt.tmp.path().join("Media").join("other").exists());
    assert!(!hidden.join("other").exists() && !lib.join("sub").join("other").exists());
    // 대조군: 겹치지 않는 폴더는 성공한다 (거부 이유가 다른 것이 아님)
    let free = rt.tmp.path().join("Free");
    fs::create_dir_all(&free).unwrap();
    rt.rt
        .copy_bundled_source(OTHER, &free, &no_protected)
        .unwrap();
}

#[test]
fn t_pbundled_09e_copy_source_refuses_the_app_data_folder_and_the_current_backup_folder() {
    // Arrange
    let (rt, root, _o) = setup();
    rt.rt.set_bundled_root(&root);
    let backups = rt.tmp.path().join("MyBackups");
    fs::create_dir_all(&backups).unwrap();
    let protected = {
        let b = backups.clone();
        move || vec![b.clone()]
    };

    // Act / Assert
    for (label, dest) in [
        ("MAMData", rt.data_root.clone()),
        ("inside MAMData", rt.plugins_dir.clone()),
        ("backup folder", backups.clone()),
        ("parent of MAMData", rt.tmp.path().to_path_buf()),
    ] {
        fs::create_dir_all(&dest).unwrap();
        let r = rt.rt.copy_bundled_source(OTHER, &dest, &protected);
        assert!(
            matches!(r, Err(InstallError::InvalidDest(m)) if m == MSG_OVERLAPS_DATA),
            "{label}: {r:?}"
        );
    }
    assert!(!backups.join("other").exists() && !rt.data_root.join("other").exists());
}

#[test]
fn t_pbundled_10_data_reset_reinstalls_disabled_on_next_start() {
    // Arrange — 제거 기록까지 있는 상태에서 DB 설정과 plugins 폴더를 지운다(데이터 초기화)
    let (mut rt, root, _o) = setup();
    rt.rt.reconcile_bundled(&root);
    rt.rt.uninstall(OTHER, true).unwrap();
    assert_eq!(
        row(&rt, "plugin_bundled_removed", OTHER).as_deref(),
        Some("true")
    );
    rt.exec("DELETE FROM settings WHERE key LIKE 'plugin_%'");
    if rt.plugins_dir.exists() {
        fs::remove_dir_all(&rt.plugins_dir).unwrap();
    }
    rt.reboot(None, "0.2.0");
    assert!(rt.rt.list(EN).is_empty());

    // Act
    let changed = rt.rt.reconcile_bundled(&root);

    // Assert
    assert_eq!(changed, 1);
    let p = info(&rt, OTHER);
    assert_eq!(
        (p.enabled, p.origin, p.granted.len()),
        (false, Origin::Bundled, 0)
    );
}

#[test]
fn t_pbundled_11_a_broken_bundled_plugin_does_not_stop_the_others() {
    // Arrange — 동봉 폴더 3개: 정상, plugin.json 손상, main 없음
    let (rt, root, _o) = setup();
    let bad = root.join("a-broken");
    fs::create_dir_all(&bad).unwrap();
    fs::write(bad.join("plugin.json"), "{ not json").unwrap();
    let nomain = rt.fixture("other", "bundled/b-nomain");
    rt.patch(&nomain, "plugin.json", |t| {
        t.replace("com.example.other", "com.example.nomain")
    });
    fs::remove_file(nomain.join("main.js")).unwrap();
    fs::create_dir_all(root.join("c-empty")).unwrap(); // plugin.json 없는 폴더는 무시

    // Act
    let changed = rt.rt.reconcile_bundled(&root);

    // Assert
    assert_eq!(changed, 1);
    assert_eq!(rt.rt.list(EN).len(), 1);
    assert_eq!(rt.rt.list_bundled(EN).len(), 1);
    // 존재하지 않는 동봉 루트도 패닉하지 않는다
    assert_eq!(rt.rt.reconcile_bundled(&rt.tmp.path().join("nope")), 0);
    assert!(rt.rt.list_bundled(EN).is_empty());
}

#[test]
fn t_pbundled_13_a_lower_bundled_version_keeps_the_newer_installed_one() {
    // Arrange — 0.6.0 이 설치된 뒤 앱이 롤백돼 동봉본이 0.5.0 으로 돌아왔다
    let (rt, root, other) = setup();
    bump(&rt, &other, "0.5.0", "0.6.0");
    rt.rt.reconcile_bundled(&root);
    bump(&rt, &other, "0.6.0", "0.5.0");

    // Act
    let changed = rt.rt.reconcile_bundled(&root);

    // Assert
    assert_eq!(changed, 0);
    assert_eq!(info(&rt, OTHER).version, "0.6.0");
    assert!(rt.plugins_dir.join(OTHER).join("0.6.0").is_dir());
}

#[test]
fn t_pbundled_14_same_version_broken_package_is_repaired_keeping_enabled_and_grants() {
    // Arrange — 켜고 허용한 뒤 설치된 패키지 파일이 사라졌다
    let (mut rt, root, _o) = setup();
    rt.rt.reconcile_bundled(&root);
    rt.rt
        .grant_permissions(OTHER, vec!["kv.read".into()], EN)
        .unwrap();
    rt.rt.set_enabled(OTHER, true, EN).unwrap();
    fs::remove_file(rt.plugins_dir.join(OTHER).join("0.5.0").join("plugin.json")).unwrap();
    rt.reboot(None, "0.2.0");
    assert_eq!(info(&rt, OTHER).status, PluginStatus::Broken);

    // Act
    let changed = rt.rt.reconcile_bundled(&root);

    // Assert
    assert_eq!(changed, 1);
    let p = info(&rt, OTHER);
    assert_eq!(
        (p.status, p.enabled, p.origin),
        (PluginStatus::Ok, true, Origin::Bundled)
    );
    assert_eq!(p.granted, vec![Permission::KvRead]);
    assert!(
        rt.plugins_dir
            .join(OTHER)
            .join("0.5.0")
            .join("plugin.json")
            .is_file()
    );
}

#[test]
fn t_pbundled_15_a_healthy_same_version_install_is_left_alone_even_if_it_was_customized_in_state() {
    // Arrange — 켜고 허용한 정상 설치
    let (rt, root, _o) = setup();
    rt.rt.reconcile_bundled(&root);
    rt.rt
        .grant_permissions(OTHER, vec!["kv.read".into()], EN)
        .unwrap();
    rt.rt.set_enabled(OTHER, true, EN).unwrap();
    let events = rt.events().len();

    // Act
    let changed = rt.rt.reconcile_bundled(&root);

    // Assert
    assert_eq!(changed, 0);
    assert_eq!(rt.events().len(), events);
    assert!(info(&rt, OTHER).enabled);
}

// 저장소의 실제 동봉 폴더 — series-mapper(4.0.0)·tmdb(1.0.0)가 실제 설치 점검(manifest·설정 템플릿·secrets·l10n·`engines.mam >=0.2.0`)을 통과한다.
// 동봉 목록은 둘뿐이다(tmdb-mapper 는 은퇴 — 호스트가 이미 설치된 사본만 끄고, 분리 이관까지 끝나면 제거한다 — `retired_remove.rs`). 켬/끔·허용은 T-pbundled-22 계열(`bundled_first_install.rs`)
#[test]
fn t_pbundled_21b_the_repo_bundled_folder_installs_series_mapper_and_tmdb_and_lists_no_tmdb_mapper()
{
    // Arrange
    const SERIES: &str = "app.velio.series-mapper";
    const TMDB_PLUGIN: &str = "app.velio.tmdb";
    const TMDB: &str = "app.velio.tmdb-mapper";
    let rt = Rt::with(None, "0.2.0");
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("bundled-plugins");
    let before = snapshot(&root.join("series-mapper"));
    let before_tmdb = snapshot(&root.join("tmdb"));

    // Act
    let changed = rt.rt.reconcile_bundled(&root);

    // Assert
    assert_eq!(changed, 2, "series-mapper and tmdb are the bundled plugins");
    for id in [SERIES, TMDB_PLUGIN] {
        let p = info(&rt, id);
        assert_eq!(
            (p.status, p.origin, p.bundled_available),
            (PluginStatus::Ok, Origin::Bundled, true),
            "{id}"
        );
    }
    // 구성 전용 4.0.0 — TMDB 권한·비밀이 없다. 보강 플러그인은 동의 전용 권한 하나를 선언한다
    assert!(
        !info(&rt, SERIES)
            .permissions
            .contains(&Permission::MetaTmdb)
    );
    assert_eq!(
        info(&rt, TMDB_PLUGIN).permissions,
        vec![Permission::MetaTmdb]
    );
    let listed: Vec<String> = rt.rt.list_bundled(EN).into_iter().map(|b| b.id).collect();
    assert_eq!(listed, vec![SERIES.to_owned(), TMDB_PLUGIN.to_owned()]);
    assert!(
        rt.rt.list(EN).iter().all(|p| p.id != TMDB),
        "tmdb-mapper is not installed from the bundle"
    );
    assert_eq!(
        snapshot(&root.join("series-mapper")),
        before,
        "the bundled source is only read"
    );
    assert_eq!(
        snapshot(&root.join("tmdb")),
        before_tmdb,
        "the bundled source is only read"
    );
}
