//! 분류: Happy / Boundary / Validation / Business rule. External·Concurrency 는 순수 crate 라 해당 없음.
//! JSONC 단위 시험(T-psettings-04, 05 일부)은 `src/jsonc.rs`.

use mam_plugin_manifest::{
    MainPathError, ManifestError, SettingKey, SettingsPath, SettingsTemplate,
    SettingsTemplateError, limits, parse_manifest,
};
use serde_json::{Value, json};

const MINIMAL: &str = include_str!("fixtures/minimal.json");

fn with(extra: Value) -> String {
    let mut v: Value = serde_json::from_str(MINIMAL).expect("minimal");
    for (k, val) in extra.as_object().expect("object") {
        v[k] = val.clone();
    }
    v.to_string()
}

fn keys(names: &[&str]) -> Vec<SettingKey> {
    names
        .iter()
        .map(|n| SettingKey::try_from(*n).expect("key"))
        .collect()
}

/// 총 `total` 바이트의 템플릿(공백 패딩).
fn padded(total: usize) -> String {
    let base = "{\"a\": 1}";
    format!("{base}{}", " ".repeat(total - base.len()))
}

#[test]
fn t_psettings_01_settings_and_secrets_parse_and_absent_is_omitted() {
    // Arrange
    let json =
        with(json!({"settings": "./config/settings.jsonc", "secrets": ["apiKey", "token_2"]}));

    // Act
    let m = parse_manifest(&json).expect("manifest");
    let plain = parse_manifest(MINIMAL).expect("minimal");

    // Assert
    assert_eq!(
        m.settings.as_ref().map(|s| s.as_str()),
        Some("config/settings.jsonc")
    );
    assert_eq!(
        m.settings.as_ref().map(|s| s.to_relative_path()),
        Some(std::path::PathBuf::from("config").join("settings.jsonc"))
    );
    assert_eq!(
        m.secrets.iter().map(|k| k.as_str()).collect::<Vec<_>>(),
        ["apiKey", "token_2"]
    );
    assert!(plain.settings.is_none() && plain.secrets.is_empty());
    let ser = serde_json::to_value(&plain).expect("ser");
    assert!(ser.get("settings").is_none() && ser.get("secrets").is_none());
    let ser = serde_json::to_value(&m).expect("ser");
    assert_eq!(ser["settings"], "config/settings.jsonc");
}

#[test]
fn t_psettings_02_invalid_settings_path_rejected() {
    // Arrange: (입력, 기대 사유)
    let cases = [
        ("/abs/s.json", MainPathError::Absolute),
        ("../s.json", MainPathError::ParentEscape),
        ("a\\s.json", MainPathError::Backslash),
        ("C:s.json", MainPathError::Colon),
        ("settings.js", MainPathError::NotJson),
        ("settings", MainPathError::NotJson),
        (".json", MainPathError::NotJson),
        ("dir/", MainPathError::EmptyComponent),
        ("CON.json", MainPathError::ReservedName),
        ("a/nul.jsonc", MainPathError::ReservedName),
        ("", MainPathError::Empty),
    ];

    for (value, reason) in cases {
        // Act
        let err = parse_manifest(&with(json!({ "settings": value }))).expect_err(value);

        // Assert
        assert!(
            matches!(&err, ManifestError::InvalidSettingsPath { reason: r, .. } if *r == reason),
            "{value}: {err:?}"
        );
        assert_eq!(err.to_string(), format!("invalid settings path: {reason}"));
    }
    assert!(SettingsPath::parse("x.json").is_ok());
    assert!(SettingsPath::parse("./x.jsonc").is_ok());
}

#[test]
fn t_psettings_03_secrets_validation() {
    // secrets 단독
    let e = parse_manifest(&with(json!({"secrets": ["k"]}))).expect_err("alone");
    assert_eq!(e, ManifestError::SecretsWithoutSettings);

    // 잘못된 키 (문법 위반: 숫자 시작·하이픈·빈 문자열·65자)
    for bad in ["1k", "a-b", "", &"a".repeat(65)] {
        let e =
            parse_manifest(&with(json!({"settings": "s.json", "secrets": [bad]}))).expect_err(bad);
        assert!(
            matches!(&e, ManifestError::InvalidId { path, .. } if path == "secrets[0]"),
            "{e:?}"
        );
    }

    // 중복
    let e = parse_manifest(&with(
        json!({"settings": "s.json", "secrets": ["a", "b", "a"]}),
    ))
    .expect_err("dup");
    assert!(matches!(&e, ManifestError::DuplicateId { path, .. } if path == "secrets"));

    // 개수: 8개 통과 / 9개 TooMany
    let eight: Vec<String> = (0..8).map(|i| format!("k{i}")).collect();
    assert!(parse_manifest(&with(json!({"settings": "s.json", "secrets": eight}))).is_ok());
    let nine: Vec<String> = (0..9).map(|i| format!("k{i}")).collect();
    let e = parse_manifest(&with(json!({"settings": "s.json", "secrets": nine}))).expect_err("9");
    assert!(matches!(&e, ManifestError::TooMany { path, max } if path == "secrets" && *max == 8));

    // 알 수 없는 최상위 필드 거부 유지
    let e = parse_manifest(&with(json!({"settings": "s.json", "setting": "x"}))).expect_err("unk");
    assert!(matches!(e, ManifestError::Json { .. }), "{e:?}");
}

#[test]
fn t_psettings_05_template_errors_never_quote_input() {
    // Arrange: 비밀 형태 문자열이 들어간 각종 잘못된 템플릿
    let secret = "sk-TOPSECRET-9f8e7d";
    let cases: Vec<(String, Vec<SettingKey>)> = vec![
        (format!("{{\"apiKey\": {secret}}}"), vec![]),
        (format!("[\"{secret}\"]"), vec![]),
        (format!("{{\"{secret}\": 1}}"), vec![]),
        (format!("{{\"apiKey\": \"{secret}\"}}"), keys(&["apiKey"])),
        (
            format!("{{\"apiKey\": 5, \"x\": \"{secret}\"}}"),
            keys(&["apiKey"]),
        ),
        (format!("{{\"x\": \"{secret}\"}}"), keys(&["apiKey"])),
    ];

    for (text, secrets) in cases {
        // Act
        let err = SettingsTemplate::parse(&text, &secrets).expect_err(&text);
        let wrapped = ManifestError::SettingsTemplate { error: err.clone() };

        // Assert: Display 에 비밀·키 이름이 없다
        for shown in [err.to_string(), wrapped.to_string()] {
            assert!(!shown.contains("TOPSECRET"), "{shown}");
            assert!(!shown.contains("apiKey"), "{shown}");
        }
    }
}

#[test]
fn t_psettings_06_template_size_and_key_boundaries() {
    // 65,536 통과 / 65,537 TooLarge
    assert!(SettingsTemplate::parse(&padded(limits::MAX_SETTINGS_BYTES), &[]).is_ok());
    assert_eq!(
        SettingsTemplate::parse(&padded(limits::MAX_SETTINGS_BYTES + 1), &[]).expect_err("big"),
        SettingsTemplateError::TooLarge {
            len: limits::MAX_SETTINGS_BYTES + 1,
            max: limits::MAX_SETTINGS_BYTES
        }
    );

    // 키 256 통과 / 257 TooManyKeys
    let obj = |n: usize| {
        let body: Vec<String> = (0..n).map(|i| format!("\"k{i}\": {i}")).collect();
        format!("{{{}}}", body.join(","))
    };
    assert_eq!(
        SettingsTemplate::parse(&obj(256), &[])
            .expect("256")
            .defaults()
            .len(),
        256
    );
    assert_eq!(
        SettingsTemplate::parse(&obj(257), &[]).expect_err("257"),
        SettingsTemplateError::TooManyKeys { max: 256 }
    );

    // 키 문법
    let e = SettingsTemplate::parse("{\"bad-key\": 1}", &[]).expect_err("key");
    assert!(matches!(e, SettingsTemplateError::InvalidKey { .. }));
}

#[test]
fn t_psettings_07_secret_rules_and_non_object_root() {
    // 정상: 비밀 기본값은 "", 원문(주석 포함)·BOM 허용
    let text = "\u{feff}// 설정\n{\n  \"apiKey\": \"\", // 비밀\n  \"min\": 0.5,\n}\n";
    let t = SettingsTemplate::parse(text, &keys(&["apiKey"])).expect("ok");
    assert_eq!(t.source(), text);
    assert!(t.secrets().contains("apiKey"));
    assert_eq!(t.defaults()["min"], json!(0.5));

    // 템플릿에 없음 / 문자열 아님 / 기본값이 비어 있지 않음
    assert!(matches!(
        SettingsTemplate::parse("{\"a\": 1}", &keys(&["apiKey"])).expect_err("missing"),
        SettingsTemplateError::SecretNotInTemplate { .. }
    ));
    assert!(matches!(
        SettingsTemplate::parse("{\"apiKey\": null}", &keys(&["apiKey"])).expect_err("type"),
        SettingsTemplateError::SecretNotString { .. }
    ));
    assert!(matches!(
        SettingsTemplate::parse("{\"apiKey\": \"x\"}", &keys(&["apiKey"])).expect_err("default"),
        SettingsTemplateError::SecretDefaultNotEmpty { .. }
    ));

    // 비객체 최상위
    for root in ["[]", "1", "\"s\"", "null"] {
        assert_eq!(
            SettingsTemplate::parse(root, &[]).expect_err(root),
            SettingsTemplateError::NotObject
        );
    }

    // 문법 오류는 위치만
    assert!(matches!(
        SettingsTemplate::parse("{\n\"a\": }", &[]).expect_err("syntax"),
        SettingsTemplateError::Json { line: 2, .. }
    ));
}
