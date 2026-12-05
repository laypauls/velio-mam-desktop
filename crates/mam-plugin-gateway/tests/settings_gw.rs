//! 플러그인 설정 저장소·`settings.get` (T-psettings-10 ~ 22) — 실제 파일 시스템(임시 폴더)·실제 SQLite(권한 레지스트리), 게이트 ON 상태로 검증한다.
//! 병합 규칙 단위 시험은 `src/settings_file/merge.rs`.
//!
//! 분류: Happy / External(파일 오류) / Business rule(비밀 비노출) / Concurrency·Time(캐시) / Validation(ensure_file·params) / Windows(정션)

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier, Mutex};
use std::time::Duration;

use common::{Fx, snapshot};
use mam_core::plugin_files::PluginDataLayout;
use mam_plugin_gateway::{
    ALLOWED_MESSAGES, FileIssueKind, PluginSettingsStore, SecretError, SecretState,
    SettingsFileError,
};
use mam_plugin_manifest::{PluginId, SettingKey, SettingsTemplate};
use serde_json::{Value, json};
use tempfile::TempDir;

const ID: &str = "com.example.cfg";
const SECRET: &str = "SECRET-ABC-9f3a-7731";

const TEMPLATE: &str = r#"{
    // 최소 점수 (comment kept for the user)
    "minScore": 0.5,
    "names": ["a"],
    "label": "x",
    "anything": null,
    "apiKey": "",
}"#;

fn template(secrets: &[&str]) -> Arc<SettingsTemplate> {
    let keys: Vec<SettingKey> = secrets
        .iter()
        .map(|k| SettingKey::parse(k, "secrets[0]").unwrap())
        .collect();
    Arc::new(SettingsTemplate::parse(TEMPLATE, &keys).unwrap())
}

fn pid(id: &str) -> PluginId {
    common::plugin_id(id)
}

/// 독립 저장소 (게이트웨이 없이) — 임시 루트 + 선택한 stat 간격
fn store(interval: Option<Duration>) -> (TempDir, PluginSettingsStore) {
    let tmp = TempDir::new().unwrap();
    let root = fs::canonicalize(tmp.path()).unwrap().join("plugin-data");
    fs::create_dir_all(&root).unwrap();
    let mut s = PluginSettingsStore::new(PluginDataLayout::new(root));
    if let Some(d) = interval {
        s = s.with_stat_interval(d);
    }
    (tmp, s)
}

fn user_file(s: &PluginSettingsStore, id: &str) -> PathBuf {
    s.layout().root().join(id).join("settings.json")
}

fn write_user(s: &PluginSettingsStore, id: &str, bytes: impl AsRef<[u8]>) {
    let p = user_file(s, id);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, bytes).unwrap();
}

// --- 모든 이벤트를 문자열로 모으는 최소 tracing 구독자 (tracing-subscriber 미사용) ---

#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<String>>>);

struct Render(String);

impl tracing::field::Visit for Render {
    fn record_debug(&mut self, f: &tracing::field::Field, v: &dyn std::fmt::Debug) {
        self.0.push_str(&format!("{}={v:?};", f.name()));
    }
}

impl tracing::Subscriber for Captured {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, e: &tracing::Event<'_>) {
        let mut r = Render(format!(
            "{} {} ",
            e.metadata().level(),
            e.metadata().target()
        ));
        e.record(&mut r);
        self.0.lock().unwrap().push(r.0);
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

#[cfg(windows)]
fn junction(link: &Path, target: &Path) {
    let st = std::process::Command::new("cmd")
        .args(["/D", "/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .stdout(std::process::Stdio::null())
        .status()
        .expect("mklink");
    assert!(st.success());
}

#[test]
fn t_psettings_10_no_file_means_defaults_without_issue() {
    // Arrange
    let (_t, s) = store(None);
    s.register(&pid(ID), Some(template(&["apiKey"])));

    // Act
    let r = s.report(ID).unwrap();
    let p = s.public(ID).unwrap();

    // Assert
    assert!(!r.exists && r.issue.is_none() && r.modified_at.is_none());
    assert_eq!(r.public_hash, r.defaults_hash);
    assert_eq!(p.values["minScore"], json!(0.5));
    assert_eq!(p.revision, r.public_hash[..16]);
    assert!(s.report("com.example.undeclared").is_none());
    assert!(s.public("com.example.undeclared").is_none());
    assert!(!s.declared("com.example.undeclared") && s.declared(ID));
}

#[test]
fn t_psettings_11_user_values_override_and_report_unknown_and_invalid_keys() {
    // Arrange
    let (_t, s) = store(None);
    s.register(&pid(ID), Some(template(&[])));
    write_user(
        &s,
        ID,
        r#"{ "minScore": 0.9, "label": 7, "anything": [1], "typo": true } // trailing"#,
    );

    // Act
    let r = s.report(ID).unwrap();
    let p = s.public(ID).unwrap();

    // Assert
    assert!(r.exists && r.modified_at.is_some() && r.issue.is_none());
    assert_eq!(p.values["minScore"], json!(0.9));
    assert_eq!(p.values["label"], json!("x"));
    assert_eq!(p.values["anything"], json!([1]));
    assert_eq!(r.unknown_keys, vec!["typo"]);
    assert_eq!(r.invalid_keys, vec!["label"]);
    assert_ne!(r.public_hash, r.defaults_hash);
}

#[test]
fn t_psettings_12_file_errors_fall_back_to_defaults() {
    // Arrange
    let (_t, s) = store(Some(Duration::ZERO));
    s.register(&pid(ID), Some(template(&[])));
    let kind = |s: &PluginSettingsStore| {
        let r = s.report(ID).unwrap();
        assert_eq!(r.public_hash, r.defaults_hash, "defaults stay in effect");
        r.issue
    };

    // Act / Assert: 문법 오류 (3번째 줄)
    write_user(&s, ID, "{\n\n \"minScore\": }");
    let issue = kind(&s).unwrap();
    assert_eq!((issue.kind, issue.line), (FileIssueKind::Syntax, Some(3)));
    // 64 KiB + 1 / 정확히 64 KiB (공백으로 채운 유효 JSON)
    let pad = |n: usize| format!("{{}}{}", " ".repeat(n - 2));
    write_user(&s, ID, pad(65_537));
    assert_eq!(kind(&s).unwrap().kind, FileIssueKind::TooLarge);
    write_user(&s, ID, pad(65_536));
    assert!(kind(&s).is_none(), "exactly 64 KiB is accepted");
    // 비 UTF-8
    write_user(&s, ID, [0x7b, 0xff, 0xfe, 0x7d]);
    assert_eq!(kind(&s).unwrap().kind, FileIssueKind::NotUtf8);
    // 배열 최상위
    write_user(&s, ID, "[1, 2]");
    assert_eq!(kind(&s).unwrap().kind, FileIssueKind::NotObject);
    // settings.json 이 폴더
    fs::remove_file(user_file(&s, ID)).unwrap();
    fs::create_dir(user_file(&s, ID)).unwrap();
    assert_eq!(kind(&s).unwrap().kind, FileIssueKind::Unreadable);
}

#[test]
fn t_psettings_13_secrets_never_reach_public_report_debug_or_logs() {
    // Arrange: 게이트 ON — 비밀 선언 + 값 있음
    let (_t, s) = store(None);
    s.register(&pid(ID), Some(template(&["apiKey"])));
    write_user(
        &s,
        ID,
        format!(r#"{{"apiKey": "{SECRET}", "minScore": 0.7}}"#),
    );
    let logs = Captured::default();

    // Act
    let (public, report, report_dbg, pub_dbg, hash_with) =
        tracing::subscriber::with_default(logs.clone(), || {
            let p = s.public(ID).unwrap();
            let r = s.report(ID).unwrap();
            let hash_with = s.public_hash_with(ID, &template(&["apiKey"]));
            (
                p.values.to_string(),
                r.clone(),
                format!("{r:?}"),
                format!("{p:?}"),
                hash_with,
            )
        });

    // Assert
    assert!(!public.contains("apiKey") && !public.contains(SECRET));
    assert_eq!(report.secrets.get("apiKey"), Some(&SecretState::Set));
    assert_eq!(report.secrets.len(), 1);
    assert_eq!(hash_with, report.public_hash);
    for text in [&report_dbg, &pub_dbg] {
        assert!(!text.contains(SECRET), "{text}");
    }
    // 파일 오류 상황에서도 (경고 로그가 실제로 나가는 경로) 값은 로그에 없다
    write_user(&s, ID, format!(r#"{{"apiKey": "{SECRET}", "minScore": }}"#));
    tracing::subscriber::with_default(logs.clone(), || {
        let r = s.report(ID).unwrap();
        assert_eq!(r.issue.map(|i| i.kind), Some(FileIssueKind::Syntax));
        assert_eq!(r.secrets.get("apiKey"), Some(&SecretState::Empty));
        assert!(!format!("{r:?}").contains(SECRET));
    });
    let events = logs.0.lock().unwrap().join("\n");
    assert!(
        events.contains("WARN") && events.contains(ID),
        "the issue was logged: {events}"
    );
    assert!(events.contains("Syntax"), "kind only: {events}");
    for leaked in [SECRET, "SECRET-ABC", "9f3a", "7731", "apiKey"] {
        assert!(
            !events.contains(leaked),
            "{leaked} leaked into logs: {events}"
        );
    }
}

#[test]
fn t_psettings_14_cache_reuses_unchanged_files_and_invalidates_on_change() {
    // Arrange: 기본 1 s 간격
    let (_t, s) = store(None);
    s.register(&pid(ID), Some(template(&[])));
    write_user(&s, ID, r#"{"minScore": 0.6}"#);

    // Act / Assert: 같은 서명이면 재파싱 없음
    let r1 = s.public(ID).unwrap().revision;
    assert_eq!(s.eval_count(), 1);
    s.public(ID).unwrap();
    s.report(ID).unwrap();
    assert_eq!(
        s.eval_count(),
        1,
        "report stats but the signature is unchanged"
    );

    // 간격 안의 public 은 stat 도 생략 — 바뀐 파일을 아직 모른다 (R4)
    write_user(&s, ID, r#"{"minScore": 0.65, "names": []}"#);
    assert_eq!(s.public(ID).unwrap().revision, r1);
    assert_eq!(s.eval_count(), 1);
    // report 는 항상 stat — 새 값을 보고, 캐시도 갱신한다
    let r = s.report(ID).unwrap();
    assert_eq!(s.eval_count(), 2);
    assert_eq!(s.public(ID).unwrap().revision, r.public_hash[..16]);
    assert_ne!(s.public(ID).unwrap().revision, r1);

    // 템플릿 교체 → 캐시 폐기, 같은 템플릿 재등록 → 유지
    s.register(&pid(ID), Some(template(&[])));
    s.report(ID).unwrap();
    assert_eq!(s.eval_count(), 2);
    let changed =
        Arc::new(SettingsTemplate::parse(r#"{"minScore": 0.1, "extra": 1}"#, &[]).unwrap());
    s.register(&pid(ID), Some(changed));
    assert_eq!(s.public(ID).unwrap().values["extra"], json!(1));
    assert_eq!(s.eval_count(), 3);

    // 선언 해제 → 슬롯 없음
    s.register(&pid(ID), None);
    assert!(s.public(ID).is_none() && !s.declared(ID));
}

#[test]
fn t_psettings_14_zero_interval_stats_every_call() {
    // Arrange
    let (_t, s) = store(Some(Duration::ZERO));
    s.register(&pid(ID), Some(template(&[])));
    write_user(&s, ID, r#"{"minScore": 0.6}"#);
    let r1 = s.public(ID).unwrap().revision;

    // Act: 길이가 다른 내용으로 바꾼다
    write_user(&s, ID, r#"{"minScore": 0.61}"#);

    // Assert
    assert_ne!(s.public(ID).unwrap().revision, r1);
    // 파일 삭제 → 기본값으로 복귀
    fs::remove_file(user_file(&s, ID)).unwrap();
    let r = s.report(ID).unwrap();
    assert!(!r.exists);
    assert_eq!(r.public_hash, r.defaults_hash);
}

#[test]
fn t_psettings_15_ensure_file_creates_the_template_text_once_and_never_overwrites() {
    // Arrange
    let (_t, s) = store(None);
    s.register(&pid(ID), Some(template(&["apiKey"])));

    // Act: 미선언
    assert!(matches!(
        s.ensure_file("com.example.undeclared"),
        Err(SettingsFileError::NotDeclared)
    ));
    assert!(!s.layout().root().join("com.example.undeclared").exists());

    // Act: 동시 2회
    let barrier = Arc::new(Barrier::new(2));
    let s = Arc::new(s);
    let handles: Vec<_> = (0..2)
        .map(|_| {
            let (s, b) = (Arc::clone(&s), Arc::clone(&barrier));
            std::thread::spawn(move || {
                b.wait();
                s.ensure_file(ID).unwrap()
            })
        })
        .collect();
    let paths: Vec<PathBuf> = handles.into_iter().map(|h| h.join().unwrap()).collect();

    // Assert: 템플릿 원문(주석 포함) 그대로, 두 호출 모두 같은 경로
    assert_eq!(paths[0], paths[1]);
    assert_eq!(paths[0], user_file(&s, ID));
    assert_eq!(fs::read_to_string(&paths[0]).unwrap(), TEMPLATE);
    assert!(s.report(ID).unwrap().exists);
    assert!(
        s.report(ID).unwrap().issue.is_none(),
        "the copied template is a valid user file"
    );

    // Act: 사용자가 고친 뒤 다시 호출 — 덮어쓰지 않는다
    fs::write(&paths[0], r#"{"minScore": 0.99}"#).unwrap();
    s.ensure_file(ID).unwrap();
    assert_eq!(
        fs::read_to_string(&paths[0]).unwrap(),
        r#"{"minScore": 0.99}"#
    );
}

#[test]
fn t_psettings_16_a_folder_where_the_file_should_be_is_unsafe() {
    // Arrange: settings.json 자리에 폴더
    let (_t, s) = store(None);
    s.register(&pid(ID), Some(template(&[])));
    fs::create_dir_all(user_file(&s, ID)).unwrap();

    // Act / Assert
    assert!(matches!(s.ensure_file(ID), Err(SettingsFileError::Unsafe)));
    assert_eq!(
        s.report(ID).unwrap().issue.map(|i| i.kind),
        Some(FileIssueKind::Unreadable)
    );
}

#[cfg(windows)]
#[test]
fn t_psettings_16_junction_in_the_chain_is_not_read_and_the_target_stays_untouched() {
    // Arrange: plugin-data/<id> 가 MAMData 밖(원본 폴더 대역)을 가리키는 정션 — 대상에 설정 파일처럼 보이는 파일이 있다
    let (t, s) = store(Some(Duration::ZERO));
    let out = t.path().join("outside");
    fs::create_dir_all(&out).unwrap();
    fs::write(
        out.join("settings.json"),
        format!(r#"{{"minScore": 9, "apiKey": "{SECRET}"}}"#),
    )
    .unwrap();
    junction(&s.layout().root().join(ID), &out);
    let before = snapshot(&out);
    // 등록은 비밀 키 기록을 쓰려 하지만 정션 사슬이라 거부된다 (대상에 아무것도 만들지 않는다)
    s.register(&pid(ID), Some(template(&["apiKey"])));

    // Act / Assert: 읽지 않는다 (기본값 + Unreadable), 비밀도 없다
    let r = s.report(ID).unwrap();
    assert_eq!(r.issue.map(|i| i.kind), Some(FileIssueKind::Unreadable));
    assert_eq!(r.public_hash, r.defaults_hash);
    assert_eq!(s.public(ID).unwrap().values["minScore"], json!(0.5));
    assert_eq!(r.secrets["apiKey"], SecretState::Empty);
    assert!(matches!(s.ensure_file(ID), Err(SettingsFileError::Unsafe)));
    assert!(s.secret(ID, "apiKey").unwrap().is_none());
    assert_eq!(snapshot(&out), before, "outside files unchanged");
}

#[test]
fn t_psettings_17_secret_accessor_follows_the_declaration() {
    // Arrange
    let (_t, s) = store(Some(Duration::ZERO));
    s.register(&pid(ID), Some(template(&["apiKey"])));

    // Act / Assert: 파일 없음 → None
    assert!(s.secret(ID, "apiKey").unwrap().is_none());
    // 값 있음 → 읽을 수 있다 (앞뒤 공백 제거), Debug 에는 값이 없다
    write_user(&s, ID, format!(r#"{{"apiKey": " {SECRET} "}}"#));
    let v = s.secret(ID, "apiKey").unwrap().unwrap();
    assert_eq!(v.expose(), SECRET);
    assert_eq!(format!("{v:?}"), "SecretValue(***)");
    // 선언하지 않은 키(비밀 아님 포함)·미선언 플러그인 → NotDeclared
    assert_eq!(
        s.secret(ID, "minScore").unwrap_err(),
        SecretError::NotDeclared
    );
    assert_eq!(s.secret(ID, "nope").unwrap_err(), SecretError::NotDeclared);
    assert_eq!(
        s.secret("com.example.other", "apiKey").unwrap_err(),
        SecretError::NotDeclared
    );
    // 공백뿐 → None
    write_user(&s, ID, r#"{"apiKey": "   "}"#);
    assert!(s.secret(ID, "apiKey").unwrap().is_none());
    // 파일 오류 → None (값이 문법 오류 파일 안에 있어도)
    write_user(&s, ID, format!(r#"{{"apiKey": "{SECRET}", }} }}"#));
    assert!(s.secret(ID, "apiKey").unwrap().is_none());
}

// --- settings.get (게이트웨이) ---

/// 권한 0개, 활성 상태로 등록하고 템플릿을 선언한다
fn declared_plugin(fx: &Fx, id: &str, secrets: &[&str]) -> PluginId {
    let p = fx.plugin(id, &[], Some("[]"), Some("true"));
    fx.gw.settings().register(&p, Some(template(secrets)));
    p
}

fn gw_user_file(fx: &Fx, id: &str, text: &str) {
    let dir = fx.dir.path().join("plugin-data").join(id);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("settings.json"), text).unwrap();
}

#[test]
fn t_psettings_20_settings_get_needs_no_permission() {
    // Arrange: 권한 0개 + 활성
    let fx = Fx::new();
    let p = declared_plugin(&fx, ID, &["apiKey"]);
    gw_user_file(&fx, ID, r#"{"minScore": 0.8}"#);

    // Act: params 는 null / {} 모두 허용
    let a = fx.call(&p, &[], "settings.get", json!({})).unwrap();
    let b = fx.call(&p, &[], "settings.get", Value::Null).unwrap();

    // Assert
    assert_eq!(a, b);
    assert_eq!(a["values"]["minScore"], json!(0.8));
    assert_eq!(a["values"]["names"], json!(["a"]));
    assert_eq!(a["revision"].as_str().unwrap().len(), 16);
    assert!(a["values"].get("apiKey").is_none());

    // 선언하지 않은 플러그인 — 빈 값
    let other = fx.plugin("com.example.nodecl", &[], Some("[]"), Some("true"));
    assert_eq!(
        fx.call(&other, &[], "settings.get", json!({})).unwrap(),
        json!({"values": {}, "revision": ""})
    );
}

#[test]
fn t_psettings_21_settings_get_validates_params_and_requires_an_enabled_plugin() {
    // Arrange
    let fx = Fx::new();
    let p = declared_plugin(&fx, ID, &[]);

    // Act / Assert: 잘못된 params
    for bad in [json!({"x": 1}), json!([]), json!("s"), json!(1)] {
        let e = fx.call(&p, &[], "settings.get", bad).unwrap_err();
        assert_eq!(
            (e.code.as_str(), e.message.as_str()),
            ("bad_request", "invalid params")
        );
    }

    // 비활성 → permission_denied (활성 값이 꺼짐)
    fx.set_settings(ID, Some("false"), Some("[]"));
    fx.gw
        .grants()
        .refresh(&fx.pool, &p, common::soon())
        .unwrap();
    let e = fx.call(&p, &[], "settings.get", json!({})).unwrap_err();
    assert_eq!(e.code, "permission_denied");
    assert_eq!(e.message, "plugin is not enabled");
    assert!(ALLOWED_MESSAGES.contains(&e.message.as_str()));

    // 미등록 플러그인
    let ghost = pid("com.example.ghost");
    let e = fx.call(&ghost, &[], "settings.get", json!({})).unwrap_err();
    assert_eq!(
        (e.code.as_str(), e.message.as_str()),
        ("permission_denied", "plugin is not enabled")
    );

    // 다시 켜면 동작
    fx.set_settings(ID, Some("true"), Some("[]"));
    fx.gw
        .grants()
        .refresh(&fx.pool, &p, common::soon())
        .unwrap();
    assert!(fx.call(&p, &[], "settings.get", json!({})).is_ok());
}

#[test]
fn t_psettings_22_settings_get_never_contains_secret_values() {
    // Arrange: 게이트 ON — 비밀 선언 + 값이 든 파일 + 비밀 값이 섞인 알 수 없는 키
    let fx = Fx::new();
    let p = declared_plugin(&fx, ID, &["apiKey"]);
    gw_user_file(
        &fx,
        ID,
        &format!(r#"{{"apiKey": "{SECRET}", "minScore": 0.7, "names": ["{SECRET}x"]}}"#),
    );

    // Act
    let ok = fx.call(&p, &[], "settings.get", json!({})).unwrap();
    let err = fx
        .call(&p, &[], "settings.get", json!({"x": SECRET}))
        .unwrap_err();

    // Assert: 값·그 부분 문자열(앞 6자·뒤 6자·가운데)·키 이름 어디에도 없다
    let text = ok.to_string();
    // 공개 키(`names`)에 사용자가 직접 넣은 값은 사용자 자신의 값이므로 그대로 보인다 — 비밀 키의 값만 비교 대상이다
    let secret_only = text.replace(&format!("{SECRET}x"), "");
    for needle in [SECRET, &SECRET[..6], &SECRET[SECRET.len() - 6..], "apiKey"] {
        assert!(!secret_only.contains(needle), "{needle} leaked: {text}");
    }
    assert_eq!(ok["values"]["minScore"], json!(0.7));
    let e = format!("{err:?}");
    assert!(!e.contains(SECRET) && !e.contains("SECRET-ABC"), "{e}");
}

#[test]
fn t_psettings_23_if_revision_returns_unchanged_without_values_and_rejects_other_params() {
    // Arrange: 게이트 ON — 활성 플러그인, 비밀 선언 + 값이 든 파일
    let fx = Fx::new();
    let p = declared_plugin(&fx, ID, &["apiKey"]);
    gw_user_file(
        &fx,
        ID,
        &format!(r#"{{"apiKey": "{SECRET}", "minScore": 0.8}}"#),
    );
    let full = fx.call(&p, &[], "settings.get", json!({})).unwrap();
    let rev = full["revision"].as_str().unwrap().to_owned();

    // Act / Assert: 같은 revision → 값 없이 unchanged
    let same = fx
        .call(&p, &[], "settings.get", json!({"ifRevision": rev}))
        .unwrap();
    assert_eq!(same, json!({"unchanged": true, "revision": rev}));
    assert!(same.get("values").is_none());
    // 다른 revision(빈 문자열 포함) → 값 전체
    for other in ["", "0000000000000000", "x"] {
        let r = fx
            .call(&p, &[], "settings.get", json!({"ifRevision": other}))
            .unwrap();
        assert_eq!(r, full, "ifRevision={other:?}");
    }
    // 64바이트는 허용, 65바이트는 bad_request
    let ok64 = "a".repeat(64);
    assert!(
        fx.call(&p, &[], "settings.get", json!({"ifRevision": ok64}))
            .is_ok()
    );
    // 그 밖의 params 는 모두 bad_request
    let bad = [
        json!({"ifRevision": "a".repeat(65)}),
        json!({"ifRevision": null}),
        json!({"ifRevision": 1}),
        json!({"ifRevision": ["a"]}),
        json!({"ifRevision": rev, "x": 1}),
        json!({"other": rev}),
    ];
    for params in bad {
        let e = fx
            .call(&p, &[], "settings.get", params.clone())
            .unwrap_err();
        assert_eq!(
            (e.code.as_str(), e.message.as_str()),
            ("bad_request", "invalid params"),
            "{params}"
        );
    }
    // 파일이 바뀌면 이전 revision 으로는 새 값을 받는다 (unchanged 가 아니다)
    gw_user_file(&fx, ID, r#"{"minScore": 0.1}"#);
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let changed = loop {
        let r = fx
            .call(&p, &[], "settings.get", json!({"ifRevision": rev}))
            .unwrap();
        if r.get("unchanged").is_none() || std::time::Instant::now() > deadline {
            break r;
        }
        std::thread::yield_now();
    };
    assert_eq!(changed["values"]["minScore"], json!(0.1));
    assert!(!changed.to_string().contains(SECRET));

    // 선언하지 않은 플러그인 — "" revision 과 같으면 unchanged, 아니면 빈 값
    let other = fx.plugin("com.example.nodecl", &[], Some("[]"), Some("true"));
    assert_eq!(
        fx.call(&other, &[], "settings.get", json!({"ifRevision": ""}))
            .unwrap(),
        json!({"unchanged": true, "revision": ""})
    );
    assert_eq!(
        fx.call(&other, &[], "settings.get", json!({"ifRevision": "abc"}))
            .unwrap(),
        json!({"values": {}, "revision": ""})
    );
}
