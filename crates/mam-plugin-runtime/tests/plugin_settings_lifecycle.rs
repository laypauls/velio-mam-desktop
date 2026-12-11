//! 플러그인 설정 파일·데이터 폴더 수명주기 (T-psettings-30 ~ 36, T-pdata-01 ~ 05) — 실제 SQLite·실제 설치 흐름·실제 파일 시스템(임시 폴더).
//! 플러그인 소스는 `tests/fixtures/jobs/integ` 를 임시 폴더로 복사해 `settings`·`secrets` 를 패치한다(실제 사용자 폴더 접근 없음).
//!
//! 분류: Happy / Business rule(사용자 파일 불변·제거 시 폴더·비밀 비노출) / Validation(잘못된 템플릿 거부) /
//! Time(마지막 실행 이후 변경) / External(폴더 삭제 실패·부팅 정리). 원본 보호(T-pdata-05) — 설치 소스 폴더는 모든 시험에서 불변이다.
use crate::common_integ::{ID as INTEG_ID, Integ, PROVIDER};
use crate::common_rt;

use std::fs;
use std::path::{Path, PathBuf};

use common_rt::{EN, Rt, copy_dir, file_list, snapshot};
use mam_plugin_manifest::ManifestError;
use mam_plugin_runtime::{FileIssueKind, InstallError, SecretState, SettingsCmdError};
use serde_json::json;

const ID: &str = INTEG_ID;
const OTHER: &str = "com.example.second";
const SECRET: &str = "SECRET-ABC-9f3a-7731";

const TEMPLATE_V1: &str = "{\n  // 최소 점수\n  \"minScore\": 0.5,\n  \"apiKey\": \"\"\n}\n";
const TEMPLATE_V2: &str =
    "{\n  // 최소 점수\n  \"minScore\": 0.5,\n  \"extraKey\": 1,\n  \"apiKey\": \"\"\n}\n";

fn perms() -> Vec<String> {
    ["asset.read.metadata", "kv.write", "tag.write"]
        .map(String::from)
        .to_vec()
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
}

/// `integ` 픽스처를 `src/<name>` 로 복사하고 id·버전·(선택) 템플릿을 패치한다. 템플릿이 있으면 비밀 키 `apiKey` 도 선언한다
fn make_pkg(rt: &Rt, name: &str, id: &str, version: &str, template: Option<&str>) -> PathBuf {
    let dir = rt.src_root.join(name);
    copy_dir(&fixtures().join("jobs").join("integ"), &dir);
    rt.patch(&dir, "plugin.json", |t| {
        let t = t
            .replace("com.example.integ", id)
            .replace("\"version\": \"1.0.0\"", &format!("\"version\": \"{version}\""));
        if template.is_some() {
            t.replace(
                "\"main\": \"main.js\",",
                "\"main\": \"main.js\",\n  \"settings\": \"settings.json\",\n  \"secrets\": [\"apiKey\"],",
            )
        } else {
            t
        }
    });
    if let Some(text) = template {
        fs::write(dir.join("settings.json"), text).unwrap();
        assert!(
            fs::read_to_string(dir.join("plugin.json"))
                .unwrap()
                .contains("\"settings\"")
        );
    }
    dir
}

fn install(rt: &Rt, dir: &Path, id: &str, version: &str) {
    rt.rt
        .install(dir, id, version, perms(), EN)
        .unwrap_or_else(|e| panic!("install {id} {version}: {e}"));
}

fn plugin_data(rt: &Rt) -> PathBuf {
    rt.data_root.join("plugin-data")
}

fn user_file(rt: &Rt, id: &str) -> PathBuf {
    plugin_data(rt).join(id).join("settings.json")
}

fn status(rt: &Rt, id: &str) -> mam_plugin_runtime::SettingsStatus {
    rt.rt.settings_status(id).unwrap()
}

fn image_rows(rt: &Rt, id: &str) -> i64 {
    rt.count(&format!(
        "SELECT COUNT(*) FROM plugin_images JOIN plugins USING (plugin_ref) WHERE plugin_id = '{id}'"
    ))
}

/// 이미지 행 1개 + 파일 1개 (플러그인 레지스트리 행이 없으면 만든다)
fn seed_image(rt: &Rt, id: &str) {
    let hex = "ab".repeat(16);
    rt.exec(&format!(
        "INSERT OR IGNORE INTO plugins (plugin_id) VALUES ('{id}')"
    ));
    rt.exec(&format!(
        "INSERT INTO plugin_images (plugin_ref, image_id, source, source_ref, bytes, width, height, fetched_at, last_used_at)
         SELECT plugin_ref, '{hex}', 'test', 'a.png', 4, 1, 1, 1, 1 FROM plugins WHERE plugin_id = '{id}'"
    ));
    let images = plugin_data(rt).join(id).join("images");
    fs::create_dir_all(&images).unwrap();
    fs::write(images.join(format!("{hex}.webp")), b"webp").unwrap();
}

// --- T-psettings-30: 템플릿 복사·내용 해시 ---

#[test]
fn t_psettings_30_hash_of_a_package_without_a_template_is_unchanged_by_this_feature() {
    // Arrange: 이 기능을 넣기 전 코드에서 측정한 값 (`basic` 픽스처 — settings 선언 없음)
    let rt = Rt::new();
    let basic = rt.fixture("basic", "basic");
    let before = snapshot(&basic);

    // Act
    rt.install_basic(&basic);

    // Assert: 선언하지 않은 기존 플러그인은 해시가 그대로여야 한다 — 달라지면 모든 플러그인이 한꺼번에 재처리된다
    assert_eq!(
        rt.setting("plugin_pkg_hash:com.example.basic").as_deref(),
        Some("dc08dadb0e14a953f98c0e71cc080166333aecbb20dcfc9450eb108df819426e")
    );
    assert!(!status(&rt, "com.example.basic").declared);
    assert_eq!(snapshot(&basic), before, "source untouched (T-pdata-05)");
}

#[test]
fn t_psettings_30_template_is_copied_into_the_installed_folder_and_enters_the_hash() {
    // Arrange
    let rt = Rt::new();
    let plain = make_pkg(&rt, "plain", "com.example.plain", "1.0.0", None);
    let with = make_pkg(&rt, "with", ID, "1.0.0", Some(TEMPLATE_V1));
    let before = (snapshot(&plain), snapshot(&with));

    // Act
    install(&rt, &plain, "com.example.plain", "1.0.0");
    install(&rt, &with, ID, "1.0.0");

    // Assert: 설치본에 템플릿이 바이트 그대로 (주석 포함) 들어갔다
    let installed = rt.plugins_dir.join(ID).join("1.0.0");
    assert_eq!(
        file_list(&installed),
        vec!["main.js", "plugin.json", "settings.json"]
    );
    assert_eq!(
        fs::read_to_string(installed.join("settings.json")).unwrap(),
        TEMPLATE_V1
    );
    assert!(
        !file_list(&rt.plugins_dir.join("com.example.plain").join("1.0.0"))
            .contains(&"settings.json".to_owned())
    );
    // 해시: 템플릿이 있으면 필드가 더해지고, 템플릿 내용이 바뀌면 달라진다
    let h = |id: &str| rt.setting(&format!("plugin_pkg_hash:{id}")).unwrap();
    assert_ne!(h(ID), h("com.example.plain"));
    let h_v1 = h(ID);
    let v2 = make_pkg(&rt, "with2", ID, "1.0.0", Some(TEMPLATE_V2));
    install(&rt, &v2, ID, "1.0.0");
    assert_ne!(h(ID), h_v1, "a changed template changes the package hash");
    // 같은 내용 재설치는 같은 해시 (CRLF 체크아웃도 같은 패키지)
    let h2 = h(ID);
    let crlf = make_pkg(
        &rt,
        "with3",
        ID,
        "1.0.0",
        Some(&TEMPLATE_V2.replace('\n', "\r\n")),
    );
    install(&rt, &crlf, ID, "1.0.0");
    assert_eq!(h(ID), h2, "line endings are normalized in the hash");
    assert_eq!(
        before,
        (snapshot(&plain), snapshot(&with)),
        "sources untouched (T-pdata-05)"
    );
}

#[test]
fn t_psettings_30_series_mapper_bundle_declares_its_template_and_it_enters_the_hash() {
    // Arrange: 저장소의 실제 동봉 플러그인(1.0.2~ 는 템플릿 선언). 고정 해시 단언은 템플릿 없는 픽스처
    // (위 `basic` 시험)가 맡는다 — 번들은 main.js 가 바뀔 때마다 해시가 달라져 고정값이 시험을 약하게 만든다
    let rt = Rt::new();
    let copy = rt.src_root.join("sm");
    copy_dir(&crate::sample_series::bundle_dir(), &copy);
    let version = rt.version_of(&copy);
    let before = snapshot(&copy);
    let template = fs::read_to_string(copy.join("settings.json")).unwrap();

    // Act
    rt.rt
        .install(
            &copy,
            crate::sample_series::ID,
            &version,
            crate::sample_series::perms(),
            EN,
        )
        .unwrap();

    // Assert: 템플릿이 설치본에 바이트 그대로 들어가고, 선언한 플러그인으로 보이며, 해시가 기록된다
    let id = crate::sample_series::ID;
    assert_eq!(
        fs::read_to_string(rt.plugins_dir.join(id).join(&version).join("settings.json")).unwrap(),
        template
    );
    assert!(status(&rt, id).declared);
    let hash = rt.setting(&format!("plugin_pkg_hash:{id}")).unwrap();
    assert_eq!(hash.len(), 64);
    assert_eq!(snapshot(&copy), before, "source untouched (T-pdata-05)");
}

// --- T-psettings-31: 업그레이드 ---

#[test]
fn t_psettings_31_upgrade_keeps_the_user_file_and_new_keys_appear_with_defaults() {
    // Arrange
    let rt = Rt::new();
    let v1 = make_pkg(&rt, "v1", ID, "1.0.0", Some(TEMPLATE_V1));
    let v2 = make_pkg(&rt, "v2", ID, "1.1.0", Some(TEMPLATE_V2));
    let before = (snapshot(&v1), snapshot(&v2));
    install(&rt, &v1, ID, "1.0.0");
    rt.rt.ensure_settings_file(ID).unwrap();
    let user = "{ \"minScore\": 0.9, // mine\n \"apiKey\": \"x\" }";
    fs::write(user_file(&rt, ID), user).unwrap();
    let mtime = fs::metadata(user_file(&rt, ID))
        .unwrap()
        .modified()
        .unwrap();

    // Act
    install(&rt, &v2, ID, "1.1.0");

    // Assert: 사용자 파일 내용·수정 시각 불변, 새 키는 기본값으로 보인다
    assert_eq!(fs::read_to_string(user_file(&rt, ID)).unwrap(), user);
    assert_eq!(
        fs::metadata(user_file(&rt, ID))
            .unwrap()
            .modified()
            .unwrap(),
        mtime
    );
    let public = rt.rt.gateway().settings().public(ID).unwrap();
    assert_eq!(public.values["minScore"], json!(0.9));
    assert_eq!(public.values["extraKey"], json!(1));
    assert!(public.values.get("apiKey").is_none());
    assert_eq!(
        file_list(&rt.plugins_dir.join(ID).join("1.1.0")),
        vec!["main.js", "plugin.json", "settings.json"]
    );
    assert_eq!(
        before,
        (snapshot(&v1), snapshot(&v2)),
        "sources untouched (T-pdata-05)"
    );
}

// --- T-psettings-32: 잘못된 템플릿 ---

#[test]
fn t_psettings_32_invalid_templates_are_rejected_without_host_paths() {
    // Arrange: (사례, 패키지 변형)
    let rt = Rt::new();
    let host = rt.src_root.to_string_lossy().to_lowercase();
    type Variant = Box<dyn Fn(&Path)>;
    let cases: Vec<(&str, Variant)> = vec![
        (
            "missing",
            Box::new(|d| fs::remove_file(d.join("settings.json")).unwrap()),
        ),
        (
            "too large (64 KiB + 1)",
            Box::new(|d| {
                fs::write(
                    d.join("settings.json"),
                    format!("{{}}{}", " ".repeat(65_535)),
                )
                .unwrap()
            }),
        ),
        (
            "syntax error",
            Box::new(|d| {
                fs::write(
                    d.join("settings.json"),
                    "{\n \"minScore\": ,\n \"apiKey\": \"\"}",
                )
                .unwrap()
            }),
        ),
        (
            "secret not in template",
            Box::new(|d| fs::write(d.join("settings.json"), "{ \"minScore\": 1 }").unwrap()),
        ),
        (
            "secret default not empty",
            Box::new(|d| {
                fs::write(
                    d.join("settings.json"),
                    format!("{{ \"apiKey\": \"{SECRET}\" }}"),
                )
                .unwrap()
            }),
        ),
        (
            "not an object",
            Box::new(|d| fs::write(d.join("settings.json"), "[1]").unwrap()),
        ),
        (
            "not utf-8",
            Box::new(|d| fs::write(d.join("settings.json"), [b'{', 0xff, b'}']).unwrap()),
        ),
        (
            "template path is the manifest itself",
            Box::new(|d| {
                fs::remove_file(d.join("settings.json")).unwrap();
                let t = fs::read_to_string(d.join("plugin.json")).unwrap();
                fs::write(
                    d.join("plugin.json"),
                    t.replace(
                        "\"settings\": \"settings.json\"",
                        "\"settings\": \"plugin.json\"",
                    ),
                )
                .unwrap();
            }),
        ),
    ];

    for (i, (label, mutate)) in cases.iter().enumerate() {
        let dir = make_pkg(&rt, &format!("bad{i}"), ID, "1.0.0", Some(TEMPLATE_V1));
        mutate(&dir);
        let before = snapshot(&dir);

        // Act
        let err = rt.rt.install(&dir, ID, "1.0.0", perms(), EN).unwrap_err();

        // Assert: 설치 거부 (Manifest 오류), 메시지에 호스트 경로·비밀 값 없음, 아무것도 설치되지 않음
        assert!(
            matches!(
                err,
                InstallError::Manifest(
                    ManifestError::SettingsTemplate { .. }
                        | ManifestError::InvalidSettingsPath { .. }
                )
            ),
            "{label}: {err:?}"
        );
        let text = format!("{err} / {err:?}").to_lowercase();
        assert!(!text.contains(&host), "{label}: host path in `{text}`");
        assert!(!text.contains("secret-abc"), "{label}: value in `{text}`");
        assert!(rt.rt.list(EN).is_empty(), "{label}");
        assert!(!rt.plugins_dir.join(ID).exists(), "{label}");
        assert_eq!(
            snapshot(&dir),
            before,
            "{label}: source untouched (T-pdata-05)"
        );
    }
}

// --- T-psettings-33: 편집용 복사본 ---

#[test]
fn t_psettings_33_bundled_edit_copy_contains_the_template() {
    // Arrange: 동봉 루트에 템플릿을 선언한 플러그인
    let rt = Rt::with(None, "0.2.0");
    let root = rt.src_root.join("bundled");
    fs::create_dir_all(&root).unwrap();
    let bundled = root.join("tpl");
    copy_dir(
        &make_pkg(&rt, "tmp-src", ID, "1.0.0", Some(TEMPLATE_V1)),
        &bundled,
    );
    rt.rt.reconcile_bundled(&root);
    let dest = rt.tmp.path().join("work");
    fs::create_dir_all(&dest).unwrap();
    let before = snapshot(&root);

    // Act
    let target = rt.rt.copy_bundled_source(ID, &dest, &Vec::new).unwrap();

    // Assert: 템플릿이 파일 목록·바이트 모두 동일, 동봉 원본 불변
    assert_eq!(
        file_list(&target),
        vec!["main.js", "plugin.json", "settings.json"]
    );
    assert_eq!(
        fs::read(target.join("settings.json")).unwrap(),
        fs::read(bundled.join("settings.json")).unwrap()
    );
    assert_eq!(snapshot(&root), before, "bundled source untouched");
    // 사용자 설정 파일은 만들지도 복사하지도 않는다
    assert!(!plugin_data(&rt).join(ID).join("settings.json").exists());
}

// --- T-psettings-34: 마지막 실행 이후 변경 ---

#[test]
fn t_psettings_34_changed_since_last_run_follows_the_effective_hash() {
    // Arrange: 게이트 ON — 비밀 선언, 설치 직후
    let it = Integ::new();
    let rt = &it.rt;
    let v1 = make_pkg(rt, "v1", ID, "1.0.0", Some(TEMPLATE_V1));
    let v2 = make_pkg(rt, "v2", ID, "1.1.0", Some(TEMPLATE_V2));
    install(rt, &v1, ID, "1.0.0");
    let s = status(rt, ID);
    assert!(
        s.declared && !s.exists && !s.changed_since_last_run,
        "{s:?}"
    );
    assert_eq!(s.path, Some(user_file(rt, ID)));
    assert!(
        rt.setting(&format!("plugin_settings_applied:{ID}"))
            .is_some(),
        "fresh install records the hash"
    );

    // Act / Assert: 파일 생성만 → false
    rt.rt.ensure_settings_file(ID).unwrap();
    let s = status(rt, ID);
    assert!(s.exists && !s.changed_since_last_run && s.error.is_none());
    // 주석·공백만 수정 → false
    let text = fs::read_to_string(user_file(rt, ID)).unwrap();
    fs::write(
        user_file(rt, ID),
        format!(
            "// 메모\n{}\n\n",
            text.replace("  // 최소 점수", "  /* 점수 */")
        ),
    )
    .unwrap();
    assert!(
        !status(rt, ID).changed_since_last_run,
        "comments do not matter"
    );
    // 비밀 값만 수정 → false (비밀은 해시에서 빠진다), 상태에는 Set 만
    fs::write(user_file(rt, ID), format!("{{ \"apiKey\": \"{SECRET}\" }}")).unwrap();
    let s = status(rt, ID);
    assert!(!s.changed_since_last_run);
    assert_eq!(s.secrets.get("apiKey"), Some(&SecretState::Set));
    assert!(
        !format!("{s:?}").contains(SECRET),
        "status carries no secret value"
    );
    // 값 수정 → true
    fs::write(user_file(rt, ID), "{ \"minScore\": 0.9 }").unwrap();
    assert!(status(rt, ID).changed_since_last_run);
    // 전체 실행 시작 → false
    assert!(it.jobs.run_all(ID, PROVIDER).unwrap().started);
    assert!(
        !status(rt, ID).changed_since_last_run,
        "run-all records the applied hash"
    );
    // 다시 수정 → true, 업그레이드(재처리 표지) → false
    fs::write(user_file(rt, ID), "{ \"minScore\": 0.8 }").unwrap();
    assert!(status(rt, ID).changed_since_last_run);
    install(rt, &v2, ID, "1.1.0");
    assert!(
        !status(rt, ID).changed_since_last_run,
        "upgrade records the applied hash"
    );
    // 파일 삭제 → 기본값으로 돌아가며 적용 해시와 달라져 true
    fs::remove_file(user_file(rt, ID)).unwrap();
    assert!(status(rt, ID).changed_since_last_run);
}

#[test]
fn t_psettings_34_file_errors_report_the_issue_and_keep_defaults() {
    // Arrange
    let rt = Rt::new();
    install(
        &rt,
        &make_pkg(&rt, "v1", ID, "1.0.0", Some(TEMPLATE_V1)),
        ID,
        "1.0.0",
    );
    rt.rt.ensure_settings_file(ID).unwrap();

    // Act
    fs::write(
        user_file(&rt, ID),
        format!("{{\n \"apiKey\": \"{SECRET}\",\n \"minScore\": }}"),
    )
    .unwrap();
    let s = status(&rt, ID);

    // Assert: 줄 번호만, 값 없음, 기본값 → changed false
    let issue = s.error.expect("issue");
    assert_eq!((issue.kind, issue.line), (FileIssueKind::Syntax, Some(3)));
    assert!(!s.changed_since_last_run);
    assert_eq!(s.secrets.get("apiKey"), Some(&SecretState::Empty));
    assert!(!format!("{s:?}").contains(SECRET));
}

// --- T-psettings-35: 상태·생성 오류 ---

#[test]
fn t_psettings_35_status_for_broken_undeclared_and_missing_plugins() {
    // Arrange: 선언 플러그인 + 미선언 플러그인
    let mut rt = Rt::new();
    install(
        &rt,
        &make_pkg(&rt, "v1", ID, "1.0.0", Some(TEMPLATE_V1)),
        ID,
        "1.0.0",
    );
    install(
        &rt,
        &make_pkg(&rt, "plain", OTHER, "1.0.0", None),
        OTHER,
        "1.0.0",
    );
    rt.rt.ensure_settings_file(ID).unwrap();

    // Act / Assert: 미설치 → NotInstalled
    assert!(matches!(
        rt.rt.settings_status("com.example.nope"),
        Err(SettingsCmdError::NotInstalled)
    ));
    assert!(matches!(
        rt.rt.ensure_settings_file("com.example.nope"),
        Err(SettingsCmdError::NotInstalled)
    ));
    // 미선언 → declared=false, 생성 거부, 폴더도 만들지 않는다
    let s = status(&rt, OTHER);
    assert!(!s.declared && s.path.is_none() && !s.exists && !s.changed_since_last_run);
    assert!(matches!(
        rt.rt.ensure_settings_file(OTHER),
        Err(SettingsCmdError::NotDeclared)
    ));
    assert!(!plugin_data(&rt).join(OTHER).exists());

    // Act: 패키지를 지우고 재시작 → Broken (사용자 파일은 남아 있다)
    rt.rt.shutdown_all();
    fs::remove_dir_all(rt.plugins_dir.join(ID)).unwrap();
    rt.reboot(None, "0.2.0");

    // Assert: Broken → declared=false (템플릿을 알 수 없다), 생성 거부
    let s = status(&rt, ID);
    assert!(!s.declared && s.path.is_none());
    assert!(matches!(
        rt.rt.ensure_settings_file(ID),
        Err(SettingsCmdError::NotDeclared)
    ));
    assert!(user_file(&rt, ID).exists());
}

#[test]
fn t_psettings_35_declared_after_reboot_and_unsafe_location_is_refused() {
    // Arrange
    let mut rt = Rt::new();
    install(
        &rt,
        &make_pkg(&rt, "v1", ID, "1.0.0", Some(TEMPLATE_V1)),
        ID,
        "1.0.0",
    );
    rt.reboot(None, "0.2.0");

    // Act / Assert: 재시작 뒤에도 선언이 복원된다 (`build_entry` 가 등록)
    assert!(status(&rt, ID).declared);

    // settings.json 자리에 폴더 → Unsafe
    let dir = plugin_data(&rt).join(ID);
    fs::create_dir_all(dir.join("settings.json")).unwrap();
    assert!(matches!(
        rt.rt.ensure_settings_file(ID),
        Err(SettingsCmdError::Unsafe)
    ));
    assert_eq!(
        status(&rt, ID).error.map(|i| i.kind),
        Some(FileIssueKind::Unreadable)
    );
}

#[test]
fn t_psettings_36_gateway_derives_the_plugin_data_root_from_the_cache_root() {
    // Arrange / Act
    let rt = Rt::new();

    // Assert: `GatewayConfig::new(MAMData/cache)` -> `MAMData/plugin-data`
    assert_eq!(rt.rt.gateway().settings().layout().root(), plugin_data(&rt));
}

// --- T-pdata-01 ~ 05: 제거·정리·점검 ---

#[test]
fn t_pdata_01_uninstall_keep_data_keeps_folder_and_image_rows_and_reinstall_sees_the_same_settings()
{
    // Arrange
    let rt = Rt::new();
    let src = make_pkg(&rt, "v1", ID, "1.0.0", Some(TEMPLATE_V1));
    let before = snapshot(&src);
    install(&rt, &src, ID, "1.0.0");
    rt.rt.ensure_settings_file(ID).unwrap();
    fs::write(user_file(&rt, ID), "{ \"minScore\": 0.9 }").unwrap();
    seed_image(&rt, ID);

    // Act
    rt.rt.uninstall(ID, true).unwrap();

    // Assert: 폴더·이미지 행 유지, 설정 저장소에서는 내려갔다
    assert!(user_file(&rt, ID).exists());
    assert_eq!(image_rows(&rt, ID), 1);
    assert!(plugin_data(&rt).join(ID).join("images").is_dir());
    assert!(!rt.rt.gateway().settings().declared(ID));
    assert!(
        rt.setting(&format!("plugin_settings_applied:{ID}"))
            .is_none(),
        "applied hash is a settings row and goes away"
    );

    // Act: 다시 설치
    install(&rt, &src, ID, "1.0.0");

    // Assert: 같은 설정이 보이고, 새 설치이므로 변경 표시는 없다
    let public = rt.rt.gateway().settings().public(ID).unwrap();
    assert_eq!(public.values["minScore"], json!(0.9));
    assert!(!status(&rt, ID).changed_since_last_run);
    assert_eq!(snapshot(&src), before, "source untouched (T-pdata-05)");
}

#[test]
fn t_pdata_02_uninstall_without_keep_data_removes_only_that_plugins_folder_and_image_rows() {
    // Arrange: 두 플러그인 모두 설정 파일·이미지
    let rt = Rt::new();
    let (a, b) = (
        make_pkg(&rt, "a", ID, "1.0.0", Some(TEMPLATE_V1)),
        make_pkg(&rt, "b", OTHER, "1.0.0", Some(TEMPLATE_V1)),
    );
    let before = (snapshot(&a), snapshot(&b));
    install(&rt, &a, ID, "1.0.0");
    install(&rt, &b, OTHER, "1.0.0");
    for id in [ID, OTHER] {
        rt.rt.ensure_settings_file(id).unwrap();
        seed_image(&rt, id);
    }
    let other_before = snapshot(&plugin_data(&rt).join(OTHER));

    // Act
    rt.rt.uninstall(ID, false).unwrap();

    // Assert
    assert!(!plugin_data(&rt).join(ID).exists());
    assert_eq!(image_rows(&rt, ID), 0);
    assert_eq!(image_rows(&rt, OTHER), 1);
    assert_eq!(snapshot(&plugin_data(&rt).join(OTHER)), other_before);
    assert!(!rt.rt.gateway().settings().declared(ID) && rt.rt.gateway().settings().declared(OTHER));
    assert!(
        !plugin_data(&rt).join(".trash").exists()
            || file_list(&plugin_data(&rt).join(".trash")).is_empty()
    );
    assert_eq!(
        before,
        (snapshot(&a), snapshot(&b)),
        "sources untouched (T-pdata-05)"
    );
}

#[test]
fn t_pdata_03_trash_left_behind_is_swept_at_the_next_boot() {
    // Arrange: 제거는 성공했지만 휴지통 삭제가 끝나지 못한 상태 + 무관한 다른 플러그인 폴더
    let mut rt = Rt::new();
    install(
        &rt,
        &make_pkg(&rt, "a", ID, "1.0.0", Some(TEMPLATE_V1)),
        ID,
        "1.0.0",
    );
    rt.rt.ensure_settings_file(ID).unwrap();
    let leftover = plugin_data(&rt).join(".trash").join(format!("{ID}-1-1"));
    fs::create_dir_all(leftover.join("images")).unwrap();
    fs::write(
        leftover.join("settings.json"),
        format!("{{\"apiKey\": \"{SECRET}\"}}"),
    )
    .unwrap();
    let live_before = snapshot(&plugin_data(&rt).join(ID));

    // Act
    rt.reboot(None, "0.2.0");

    // Assert: 휴지통만 비워지고 살아 있는 플러그인 폴더는 그대로
    assert!(!plugin_data(&rt).join(".trash").exists());
    assert_eq!(snapshot(&plugin_data(&rt).join(ID)), live_before);
}

#[cfg(windows)]
#[test]
fn t_pdata_03_uninstall_succeeds_when_the_data_folder_cannot_be_deleted_and_boot_cleans_up() {
    use std::os::windows::fs::OpenOptionsExt;

    // Arrange: 편집기가 잠근 것처럼 설정 파일을 공유 없이 열어 둔다
    let mut rt = Rt::new();
    let src = make_pkg(&rt, "a", ID, "1.0.0", Some(TEMPLATE_V1));
    let before = snapshot(&src);
    install(&rt, &src, ID, "1.0.0");
    rt.rt.ensure_settings_file(ID).unwrap();
    seed_image(&rt, ID);
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(user_file(&rt, ID))
        .unwrap();

    // Act: 폴더 삭제가 실패해도 제거는 성공해야 한다
    let result = rt.rt.uninstall(ID, false);
    drop(lock);

    // Assert: 제거 성공 — 설정 행·이미지 행은 지워졌다
    result.unwrap();
    assert_eq!(image_rows(&rt, ID), 0);
    assert!(rt.setting(&format!("plugin_installed:{ID}")).is_none());
    assert!(!rt.rt.gateway().settings().declared(ID));

    // Act: 다음 부팅
    rt.reboot(None, "0.2.0");

    // Assert: 휴지통 잔여물은 부팅 정리가 지운다
    assert!(!plugin_data(&rt).join(".trash").exists());
    assert_eq!(snapshot(&src), before, "source untouched (T-pdata-05)");
}

#[test]
fn t_pdata_04_inspect_reports_kept_data_when_only_the_folder_remains() {
    // Arrange: KV·작업·이미지 행이 없고 설정 폴더만 남긴 제거
    let rt = Rt::new();
    let src = make_pkg(&rt, "a", ID, "1.0.0", Some(TEMPLATE_V1));
    let before = snapshot(&src);
    assert!(
        !rt.rt.inspect_dir(&src, EN).unwrap().has_kept_data,
        "never installed"
    );
    install(&rt, &src, ID, "1.0.0");
    rt.rt.ensure_settings_file(ID).unwrap();
    rt.rt.uninstall(ID, true).unwrap();
    assert_eq!(rt.count("SELECT COUNT(*) FROM plugin_kv"), 0);
    assert_eq!(image_rows(&rt, ID), 0);

    // Act
    let preview = rt.rt.inspect_dir(&src, EN).unwrap();

    // Assert
    assert!(
        preview.has_kept_data,
        "the settings folder counts as kept data"
    );

    // Act: 데이터까지 지운 뒤
    install(&rt, &src, ID, "1.0.0");
    rt.rt.uninstall(ID, false).unwrap();

    // Assert
    assert!(!rt.rt.inspect_dir(&src, EN).unwrap().has_kept_data);
    assert_eq!(snapshot(&src), before, "source untouched (T-pdata-05)");
}

#[test]
fn t_pdata_04_inspect_reports_kept_data_for_image_rows_without_a_folder() {
    // Arrange: 이미지 행만 남은 경우(폴더는 없음)
    let rt = Rt::new();
    let src = make_pkg(&rt, "a", ID, "1.0.0", Some(TEMPLATE_V1));
    rt.exec(&format!("INSERT INTO plugins (plugin_id) VALUES ('{ID}')"));
    rt.exec(&format!(
        "INSERT INTO plugin_images (plugin_ref, image_id, source, source_ref, bytes, width, height, fetched_at, last_used_at)
         SELECT plugin_ref, '{}', 'test', 'a.png', 4, 1, 1, 1, 1 FROM plugins WHERE plugin_id = '{ID}'",
        "cd".repeat(16)
    ));
    assert!(!plugin_data(&rt).join(ID).exists());

    // Act / Assert
    assert!(rt.rt.inspect_dir(&src, EN).unwrap().has_kept_data);
}
