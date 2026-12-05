//! 플러그인 설정 파일 command 시험 (T-psettings-40·41): 실제 SQLite(마이그레이션 적용) + 실제 `PluginRuntime`(워커 없이 설치) +
//! 임시 폴더의 플러그인·`plugin-data`. 열기는 가짜 `Launcher` 로 기록·실패를 주입한다(실제 셸 실행 없음).
//! 분류: Business rule(비밀·값 비노출) / Validation(오류 매핑·id) / External(열기 실패 → 탐색기 → 둘 다 실패)

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use mam_db::{DbPool, SystemClock, migrate, open};
use mam_plugin_runtime::{GatewayConfig, HostSystemClock, PluginRuntime, RuntimeDeps};
use tempfile::TempDir;

use super::{open_of, settings_error, status_of};
use crate::error::ErrorCode;
use crate::plugin_settings_dto::OpenAction;
use crate::plugin_settings_open::open_settings_file;

fn cm(e: &crate::error::CommandError) -> (ErrorCode, String) {
    let v = serde_json::to_value(e).unwrap();
    (e.code(), v["message"].as_str().unwrap().to_owned())
}

const WITH: &str = "com.example.withsettings";
const WITHOUT: &str = "com.example.nosettings";
const SECRET_VALUE: &str = "SUPER-SECRET-KEY-0123";

const TEMPLATE: &str = r#"// 설정 템플릿 — comment
{
  "minNoise": 3,
  "aliases": {},
  /* 비밀 항목 */
  "tmdbApiKey": ""
}
"#;

fn manifest(id: &str, settings: bool) -> String {
    let extra = if settings {
        r#", "settings": "settings.json", "secrets": ["tmdbApiKey"]"#
    } else {
        ""
    };
    format!(
        r#"{{
  "apiVersion": 1,
  "id": "{id}",
  "version": "1.0.0",
  "engines": {{ "mam": ">=0.1.0" }},
  "main": "main.js",
  "displayName": "plugin.name",
  "permissions": ["asset.read.metadata"]{extra},
  "contributes": {{
    "providers": {{
      "analysis": [ {{ "id": "p", "title": "provider.p", "assetKinds": ["image"] }} ]
    }}
  }}
}}"#
    )
}

fn make_src(dir: &Path, id: &str, settings: bool) -> PathBuf {
    let src = dir.join("src").join(id);
    fs::create_dir_all(src.join("l10n")).unwrap();
    fs::write(src.join("plugin.json"), manifest(id, settings)).unwrap();
    fs::write(
        src.join("main.js"),
        "mam.providers.register('p', () => null);\n",
    )
    .unwrap();
    fs::write(
        src.join("l10n").join("en.json"),
        r#"{"plugin.name":"Fixture","provider.p":"P"}"#,
    )
    .unwrap();
    if settings {
        fs::write(src.join("settings.json"), TEMPLATE).unwrap();
    }
    src
}

struct Env {
    _dir: TempDir,
    rt: Arc<PluginRuntime>,
    data_root: PathBuf,
}

fn env() -> Env {
    let dir = TempDir::new().unwrap();
    let data_root = dir.path().join("MAMData");
    fs::create_dir_all(&data_root).unwrap();
    let db_path = data_root.join("mam.sqlite");
    {
        let mut conn = open(&db_path).unwrap();
        migrate(&mut conn, &data_root.join("backups"), &SystemClock).unwrap();
    }
    let pool = Arc::new(DbPool::open(&db_path, 2).unwrap());
    let mut gateway = GatewayConfig::new(data_root.join("cache"));
    gateway.plugin_data_root = data_root.join("plugin-data");
    let rt = PluginRuntime::boot(RuntimeDeps {
        pool,
        clock: Arc::new(SystemClock),
        host_clock: Arc::new(HostSystemClock),
        data_root: data_root.clone(),
        plugins_dir: data_root.join("plugins"),
        worker_exe: None,
        app_version: semver::Version::new(0, 2, 0),
        gateway,
        on_change: Arc::new(|_| {}),
    });
    for (id, settings) in [(WITH, true), (WITHOUT, false)] {
        let src = make_src(dir.path(), id, settings);
        rt.install(&src, id, "1.0.0", vec!["asset.read.metadata".into()], "en")
            .unwrap();
    }
    Env {
        _dir: dir,
        rt,
        data_root,
    }
}

/// 기록·실패를 주입하는 가짜 런처
struct FakeLauncher {
    open_fails: bool,
    reveal_fails: bool,
    calls: Mutex<Vec<(&'static str, PathBuf)>>,
}

impl FakeLauncher {
    fn new(open_fails: bool, reveal_fails: bool) -> Self {
        Self {
            open_fails,
            reveal_fails,
            calls: Mutex::new(Vec::new()),
        }
    }
    fn calls(&self) -> Vec<(&'static str, PathBuf)> {
        self.calls.lock().unwrap().clone()
    }
}

impl mam_core::reuse::Launcher for FakeLauncher {
    fn open(&self, path: &Path) -> io::Result<()> {
        self.calls
            .lock()
            .unwrap()
            .push(("open", path.to_path_buf()));
        if self.open_fails {
            Err(io::Error::other("no association"))
        } else {
            Ok(())
        }
    }
    fn reveal(&self, path: &Path) -> io::Result<()> {
        self.calls
            .lock()
            .unwrap()
            .push(("reveal", path.to_path_buf()));
        if self.reveal_fails {
            Err(io::Error::other("explorer failed"))
        } else {
            Ok(())
        }
    }
}

#[test]
fn t_psettings_40_status_json_never_carries_secret_values() {
    // Arrange (게이트 ON: 비밀 선언 + 값이 든 파일)
    let e = env();
    let path = e.rt.ensure_settings_file(WITH).unwrap();
    fs::write(
        &path,
        format!(r#"{{ "minNoise": 5, "tmdbApiKey": "{SECRET_VALUE}", "minConfidenc": 1, "aliases": "x" }}"#),
    )
    .unwrap();

    // Act
    let status = status_of(&e.rt, WITH).unwrap();
    let json = serde_json::to_string(&status).unwrap();

    // Assert: 값은 어디에도 없고 비밀은 "set" 만, 알 수 없는 키·형식 불일치 키 이름만 온다
    assert!(!json.contains(SECRET_VALUE), "{json}");
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["declared"], true);
    assert_eq!(v["exists"], true);
    assert_eq!(v["secrets"], serde_json::json!({ "tmdbApiKey": "set" }));
    assert_eq!(v["unknownKeys"], serde_json::json!(["minConfidenc"]));
    assert_eq!(v["invalidKeys"], serde_json::json!(["aliases"]));
    assert!(v["error"].is_null());
}

#[test]
fn t_psettings_40b_error_response_has_only_kind_line_and_column() {
    // Arrange: 비밀 값이 든 줄에 문법 오류가 있는 파일
    let e = env();
    let path = e.rt.ensure_settings_file(WITH).unwrap();
    fs::write(
        &path,
        format!("{{\n  \"tmdbApiKey\": \"{SECRET_VALUE}\"\n  \"minNoise\": 1\n}}"),
    )
    .unwrap();

    // Act
    let json = serde_json::to_string(&status_of(&e.rt, WITH).unwrap()).unwrap();

    // Assert
    assert!(!json.contains(SECRET_VALUE), "{json}");
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let err = v["error"].as_object().expect("error object");
    let mut keys: Vec<&str> = err.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["column", "kind", "line"]);
    assert_eq!(err["kind"], "syntax");
    assert!(err["line"].as_u64().is_some_and(|l| l >= 1));
    assert_eq!(
        v["secrets"],
        serde_json::json!({ "tmdbApiKey": "empty" }),
        "an unreadable file falls back to the (empty) defaults"
    );
}

#[test]
fn t_psettings_40c_undeclared_and_unknown_plugins() {
    // Arrange
    let e = env();

    // Act
    let undeclared = status_of(&e.rt, WITHOUT).unwrap();
    let unknown = status_of(&e.rt, "com.example.absent").unwrap_err();
    let bad_id = status_of(&e.rt, "").unwrap_err();

    // Assert
    assert!(!undeclared.declared && undeclared.path.is_none() && !undeclared.exists);
    assert_eq!(unknown.code(), ErrorCode::NotFound);
    assert_eq!(cm(&unknown).1, "plugin not installed");
    assert_eq!(bad_id.code(), ErrorCode::InvalidInput);
}

#[test]
fn t_psettings_41_open_reports_opened_with_the_store_path_and_creates_the_file() {
    // Arrange
    let e = env();
    let launcher = FakeLauncher::new(false, false);
    let expected = e
        .data_root
        .join("plugin-data")
        .join(WITH)
        .join("settings.json");
    assert!(!expected.exists());

    // Act
    let r = open_of(&e.rt, &launcher, WITH).unwrap();

    // Assert: 열기 대상 경로 = 저장소 경로, 템플릿 원문(주석 포함)으로 생성
    assert_eq!(r.action, OpenAction::Opened);
    assert_eq!(PathBuf::from(&r.path), expected);
    assert_eq!(launcher.calls(), [("open", expected.clone())]);
    assert_eq!(
        fs::read_to_string(&expected).unwrap().replace("\r\n", "\n"),
        TEMPLATE
    );
}

#[test]
fn t_psettings_41b_open_failure_falls_back_to_reveal() {
    // Arrange
    let e = env();
    let launcher = FakeLauncher::new(true, false);

    // Act
    let r = open_of(&e.rt, &launcher, WITH).unwrap();

    // Assert
    assert_eq!(r.action, OpenAction::Revealed);
    let calls = launcher.calls();
    assert_eq!(
        calls.iter().map(|c| c.0).collect::<Vec<_>>(),
        ["open", "reveal"]
    );
    assert_eq!(calls[0].1, calls[1].1);
}

#[test]
fn t_psettings_41c_both_open_and_reveal_failing_maps_to_io_without_a_path() {
    // Arrange
    let e = env();
    let launcher = FakeLauncher::new(true, true);

    // Act
    let err = open_of(&e.rt, &launcher, WITH).unwrap_err();

    // Assert
    assert_eq!(err.code(), ErrorCode::Io);
    assert_eq!(cm(&err).1, "file operation failed");
    assert!(!cm(&err).1.contains("settings.json"));
}

#[test]
fn t_psettings_41d_undeclared_unknown_and_invalid_ids_never_reach_the_launcher() {
    // Arrange
    let e = env();
    let launcher = FakeLauncher::new(false, false);

    // Act
    let undeclared = open_of(&e.rt, &launcher, WITHOUT).unwrap_err();
    let unknown = open_of(&e.rt, &launcher, "com.example.absent").unwrap_err();
    let empty = open_of(&e.rt, &launcher, "").unwrap_err();
    let nul = open_of(&e.rt, &launcher, "a\0b").unwrap_err();

    // Assert
    assert_eq!(undeclared.code(), ErrorCode::NotFound);
    assert_eq!(cm(&undeclared).1, "plugin settings are not declared");
    assert_eq!(unknown.code(), ErrorCode::NotFound);
    assert_eq!(empty.code(), ErrorCode::InvalidInput);
    assert_eq!(nul.code(), ErrorCode::InvalidInput);
    assert!(launcher.calls().is_empty());
}

#[test]
fn t_psettings_41e_existing_user_file_is_opened_untouched() {
    // Arrange: 사용자가 이미 값을 쓴 파일
    let e = env();
    let path = e.rt.ensure_settings_file(WITH).unwrap();
    fs::write(&path, b"{ \"minNoise\": 9 }").unwrap();
    let launcher = FakeLauncher::new(false, false);

    // Act
    open_of(&e.rt, &launcher, WITH).unwrap();

    // Assert
    assert_eq!(fs::read(&path).unwrap(), b"{ \"minNoise\": 9 }");
}

#[test]
fn t_psettings_41f_opener_refuses_non_regular_files_before_calling_the_launcher() {
    // Arrange: 폴더·없는 경로
    let dir = TempDir::new().unwrap();
    let launcher = FakeLauncher::new(false, false);

    // Act
    let as_dir = open_settings_file(&launcher, dir.path()).unwrap_err();
    let missing = open_settings_file(&launcher, &dir.path().join("none.json")).unwrap_err();

    // Assert
    assert_eq!(as_dir.kind(), io::ErrorKind::InvalidInput);
    assert_eq!(missing.kind(), io::ErrorKind::NotFound);
    assert!(launcher.calls().is_empty());
}

#[test]
fn t_psettings_41g_error_mapping_is_static_and_hides_io_details() {
    // Arrange
    use mam_plugin_runtime::SettingsCmdError as E;
    let secret_path = io::Error::other(r"C:\Users\someone\MAMData\plugin-data\x\settings.json");
    let full = io::Error::from(io::ErrorKind::StorageFull);

    // Act
    let unsafe_e = settings_error(E::Unsafe);
    let io_e = settings_error(E::Io(secret_path));
    let full_e = settings_error(E::Io(full));

    // Assert
    assert_eq!(
        cm(&unsafe_e),
        (
            ErrorCode::Io,
            "settings file location is not safe".to_owned()
        )
    );
    assert_eq!(
        cm(&io_e),
        (ErrorCode::Io, "file operation failed".to_owned())
    );
    assert_eq!(full_e.code(), ErrorCode::DiskFull);
}
