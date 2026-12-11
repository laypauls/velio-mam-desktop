//! `meta.tmdb` = 동의로만 허용되는 권한 (ADR-1, T-pconsent-01 ~ 07) — 분류: Business rule(B2 켜기·B4 업그레이드에서 제외, 허용 요청에서 걸러짐)
//! / Validation(모르는 권한 문자열은 여전히 거부) / Concurrency(허용 행을 바꾼 뒤 런타임 반영) / Boundary(다른 권한이 늘면 여전히 끈다).
//! 실제 SQLite·실제 설치 흐름·임시 폴더 동봉 루트.
use crate::common_rt;

use std::fs;
use std::path::{Path, PathBuf};

use common_rt::{EN, Rt};
use mam_plugin_runtime::{InstallError, Origin, Permission};

const OTHER: &str = "com.example.other";
const TMDB: &str = "meta.tmdb";

fn setup() -> (Rt, PathBuf, PathBuf) {
    let rt = Rt::with(None, "0.2.0");
    let root = rt.src_root.join("bundled");
    fs::create_dir_all(&root).unwrap();
    let other = rt.fixture("other", "bundled/other");
    (rt, root, other)
}

/// manifest 에 `meta.tmdb`(+ 요구되는 settings·비밀 `tmdbApiKey`)를 선언한다
fn declare_tmdb(rt: &Rt, dir: &Path, extra: &str) {
    rt.patch(dir, "plugin.json", |t| {
        t.replace(
            "\"permissions\": [\"kv.read\"],",
            &format!(
                "\"permissions\": [\"kv.read\", \"meta.tmdb\"{extra}], \"settings\": \"settings.json\", \"secrets\": [\"tmdbApiKey\"],"
            ),
        )
    });
    fs::write(dir.join("settings.json"), "{\n  \"tmdbApiKey\": \"\"\n}\n").unwrap();
}

fn bump(rt: &Rt, dir: &Path) {
    rt.patch(dir, "plugin.json", |t| {
        t.replace("\"version\": \"0.5.0\"", "\"version\": \"0.6.0\"")
    });
}

fn info(rt: &Rt) -> mam_plugin_runtime::PluginInfo {
    rt.rt.list(EN).into_iter().find(|p| p.id == OTHER).unwrap()
}

/// 동의가 하는 일 — 허용 행에 `meta.tmdb` 를 더하고 런타임에 반영 (`tmdb_set_consent` 와 같은 결과)
fn consent(rt: &Rt, granted: &str) {
    rt.exec(&format!(
        "INSERT INTO settings (key, value) VALUES ('plugin_granted:{OTHER}', '{granted}')
         ON CONFLICT(key) DO UPDATE SET value = excluded.value"
    ));
    rt.rt.reload_granted(OTHER).unwrap();
}

#[test]
fn t_pconsent_01_bundled_upgrade_that_only_adds_meta_tmdb_keeps_the_plugin_enabled() {
    // Arrange — 사용자가 kv.read 를 허용하고 켰다. 새 버전은 meta.tmdb 만 더 선언한다
    let (rt, root, other) = setup();
    rt.rt.reconcile_bundled(&root);
    rt.rt
        .grant_permissions(OTHER, vec!["kv.read".into()], EN)
        .unwrap();
    rt.rt.set_enabled(OTHER, true, EN).unwrap();
    bump(&rt, &other);
    declare_tmdb(&rt, &other, "");

    // Act
    let changed = rt.rt.reconcile_bundled(&root);

    // Assert — 켜짐 유지, meta.tmdb 는 허용되지 않음(동의 전)
    assert_eq!(changed, 1);
    let p = info(&rt);
    assert_eq!((p.version.as_str(), p.enabled), ("0.6.0", true));
    assert_eq!(p.granted, vec![Permission::KvRead]);
    assert_eq!(
        rt.setting(&format!("plugin_enabled:{OTHER}")).as_deref(),
        Some("true")
    );
}

#[test]
fn t_pconsent_02_bundled_upgrade_that_adds_another_permission_with_meta_tmdb_still_disables() {
    // Arrange — meta.tmdb 와 tag.write 가 함께 늘었다
    let (rt, root, other) = setup();
    rt.rt.reconcile_bundled(&root);
    rt.rt
        .grant_permissions(OTHER, vec!["kv.read".into()], EN)
        .unwrap();
    rt.rt.set_enabled(OTHER, true, EN).unwrap();
    bump(&rt, &other);
    declare_tmdb(&rt, &other, ", \"tag.write\"");

    // Act
    rt.rt.reconcile_bundled(&root);

    // Assert — tag.write 때문에 꺼진다. 다시 켜려면 tag.write 만 허용하면 된다(meta.tmdb 는 요구되지 않음)
    assert!(!info(&rt).enabled);
    assert!(matches!(
        rt.rt.set_enabled(OTHER, true, EN),
        Err(InstallError::ConsentRequired)
    ));
    rt.rt
        .grant_permissions(OTHER, vec!["kv.read".into(), "tag.write".into()], EN)
        .unwrap();
    assert!(rt.rt.set_enabled(OTHER, true, EN).unwrap().enabled);
}

#[test]
fn t_pconsent_03_a_bundled_meta_tmdb_plugin_enables_without_the_grant() {
    // Arrange — 처음부터 meta.tmdb 를 선언한 동봉본: 허용 0
    let (rt, root, other) = setup();
    declare_tmdb(&rt, &other, "");
    rt.rt.reconcile_bundled(&root);
    assert!(matches!(
        rt.rt.set_enabled(OTHER, true, EN),
        Err(InstallError::ConsentRequired)
    ));
    rt.rt
        .grant_permissions(OTHER, vec!["kv.read".into()], EN)
        .unwrap();

    // Act
    let p = rt.rt.set_enabled(OTHER, true, EN).unwrap();

    // Assert — 켜졌고 허용에 meta.tmdb 는 없다. 게이트웨이도 meta.tmdb 를 허용하지 않는다
    assert!(p.enabled);
    assert_eq!(p.granted, vec![Permission::KvRead]);
    assert!(p.permissions.contains(&Permission::MetaTmdb));
    assert!(!rt.rt.gateway().grants().allows(OTHER, Permission::MetaTmdb));
}

#[test]
fn t_pconsent_04_grant_request_strips_meta_tmdb_but_still_rejects_unknown_strings() {
    // Arrange
    let (rt, root, other) = setup();
    declare_tmdb(&rt, &other, "");
    rt.rt.reconcile_bundled(&root);

    // Act — meta.tmdb 가 섞인 허용 요청
    let p = rt
        .rt
        .grant_permissions(OTHER, vec!["kv.read".into(), TMDB.into()], EN)
        .unwrap();

    // Assert — 오류 없이 걸러진다
    assert_eq!(p.granted, vec![Permission::KvRead]);
    assert_eq!(
        rt.setting(&format!("plugin_granted:{OTHER}")).as_deref(),
        Some(r#"["kv.read"]"#)
    );
    // 모르는 문자열·선언하지 않은 권한은 그대로 거부
    for bad in ["nope.perm", "tag.write"] {
        assert!(matches!(
            rt.rt.grant_permissions(OTHER, vec![bad.into()], EN),
            Err(InstallError::UnknownPermission)
        ));
    }
}

#[test]
fn t_pconsent_05_user_install_strips_meta_tmdb_from_the_requested_grants() {
    // Arrange — 사용자 설치본(출처 user)
    let rt = Rt::with(None, "0.2.0");
    let dir = rt.fixture("other", "mine");
    declare_tmdb(&rt, &dir, "");

    // Act — 설치 Dialog 가 meta.tmdb 허용을 요청했다
    let p = rt
        .rt
        .install(
            &dir,
            OTHER,
            "0.5.0",
            vec!["kv.read".into(), TMDB.into()],
            EN,
        )
        .unwrap();

    // Assert — 켜졌고(사용자 설치본) meta.tmdb 는 허용되지 않았다
    assert_eq!(p.origin, Origin::User);
    assert!(p.enabled);
    assert_eq!(p.granted, vec![Permission::KvRead]);
    assert!(!rt.rt.gateway().grants().allows(OTHER, Permission::MetaTmdb));
}

#[test]
fn t_pconsent_06_a_consent_grant_survives_grant_requests_and_same_id_reinstalls() {
    // Arrange — 동의로 meta.tmdb 가 허용된 상태
    let rt = Rt::with(None, "0.2.0");
    let dir = rt.fixture("other", "mine");
    declare_tmdb(&rt, &dir, "");
    rt.rt
        .install(&dir, OTHER, "0.5.0", vec!["kv.read".into()], EN)
        .unwrap();
    consent(&rt, r#"["kv.read","meta.tmdb"]"#);
    assert!(rt.rt.gateway().grants().allows(OTHER, Permission::MetaTmdb));
    assert!(info(&rt).granted.contains(&Permission::MetaTmdb));

    // Act 1 — "정확히 이 집합" 허용 요청에 meta.tmdb 가 없다
    let p = rt
        .rt
        .grant_permissions(OTHER, vec!["kv.read".into()], EN)
        .unwrap();

    // Assert 1 — 동의로 얻은 허용은 지워지지 않는다
    assert!(p.granted.contains(&Permission::MetaTmdb));
    assert!(rt.rt.gateway().grants().allows(OTHER, Permission::MetaTmdb));

    // Act 2 — 같은 id 를 사용자가 다시 설치(요청에는 meta.tmdb 없음)
    let p = rt
        .rt
        .install(&dir, OTHER, "0.5.0", vec!["kv.read".into()], EN)
        .unwrap();

    // Assert 2
    assert!(p.granted.contains(&Permission::MetaTmdb));
    assert!(rt.rt.gateway().grants().allows(OTHER, Permission::MetaTmdb));
}

#[test]
fn t_pconsent_07_reload_granted_follows_the_stored_row_and_ignores_unknown_plugins() {
    // Arrange
    let rt = Rt::with(None, "0.2.0");
    let dir = rt.fixture("other", "mine");
    declare_tmdb(&rt, &dir, "");
    rt.rt
        .install(&dir, OTHER, "0.5.0", vec!["kv.read".into()], EN)
        .unwrap();

    // Act / Assert — 추가 → 반영, 제거(철회) → 해제
    consent(&rt, r#"["kv.read","meta.tmdb"]"#);
    assert!(rt.rt.gateway().grants().allows(OTHER, Permission::MetaTmdb));
    consent(&rt, r#"["kv.read"]"#);
    assert!(!rt.rt.gateway().grants().allows(OTHER, Permission::MetaTmdb));
    assert_eq!(info(&rt).granted, vec![Permission::KvRead]);
    // 설치되지 않은 id 는 조용히 건너뛴다
    assert!(rt.rt.reload_granted("com.example.absent").is_ok());
}
