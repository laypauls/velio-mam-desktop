//! `meta.tmdb` 권한과 비밀 `tmdbApiKey` 요구 (Phase B3) — 순수 crate 라 Happy / Validation / Boundary 만 해당.

use mam_plugin_manifest::{ManifestError, Permission, TMDB_API_KEY_SECRET, parse_manifest};
use serde_json::{Value, json};

const MINIMAL: &str = include_str!("fixtures/minimal.json");

fn with(extra: Value) -> String {
    let mut v: Value = serde_json::from_str(MINIMAL).expect("minimal");
    for (k, val) in extra.as_object().expect("object") {
        v[k] = val.clone();
    }
    v.to_string()
}

#[test]
fn t_tmdb_manifest_01_permission_string_and_order() {
    // Arrange / Act / Assert — 새 권한은 끝(게이트웨이 비트 위치가 인덱스라 기존 값이 밀리면 안 된다)
    assert_eq!(Permission::MetaTmdb.as_str(), "meta.tmdb");
    assert_eq!("meta.tmdb".parse::<Permission>(), Ok(Permission::MetaTmdb));
    assert_eq!(Permission::ALL.last(), Some(&Permission::MetaTmdb));
    assert_eq!(TMDB_API_KEY_SECRET, "tmdbApiKey");
    assert!(matches!(
        "meta.tmdb.x".parse::<Permission>(),
        Err(ManifestError::UnknownPermission { .. })
    ));
}

#[test]
fn t_tmdb_manifest_02_permission_with_secret_parses() {
    // Arrange
    let json = with(json!({
        "permissions": ["asset.read.metadata", "meta.tmdb"],
        "settings": "./settings.jsonc",
        "secrets": ["tmdbApiKey"],
    }));

    // Act
    let m = parse_manifest(&json).expect("meta.tmdb + tmdbApiKey");

    // Assert
    assert!(m.permissions.contains(&Permission::MetaTmdb));
    assert!(m.secrets.iter().any(|k| k.as_str() == "tmdbApiKey"));
}

#[test]
fn t_tmdb_manifest_03_permission_without_secret_is_rejected() {
    // Arrange — 비밀 없음 / settings 만 있음 / 다른 이름의 비밀 / 대소문자 다른 이름
    let cases = [
        json!({"permissions": ["meta.tmdb"]}),
        json!({"permissions": ["meta.tmdb"], "settings": "./s.jsonc"}),
        json!({"permissions": ["meta.tmdb"], "settings": "./s.jsonc", "secrets": ["apiKey"]}),
        json!({"permissions": ["meta.tmdb"], "settings": "./s.jsonc", "secrets": ["TMDBAPIKEY"]}),
    ];
    for extra in cases {
        // Act
        let err = parse_manifest(&with(extra.clone())).expect_err("must require tmdbApiKey");

        // Assert
        assert_eq!(
            err,
            ManifestError::MissingSecretFor {
                permission: Permission::MetaTmdb,
                key: "tmdbApiKey"
            },
            "{extra}"
        );
        assert!(err.to_string().contains("meta.tmdb") && err.to_string().contains("tmdbApiKey"));
    }
}

#[test]
fn t_tmdb_manifest_04_secret_without_permission_is_allowed_and_secrets_alone_still_rejected() {
    // Arrange / Act — 권한 없이 같은 이름의 비밀을 선언하는 것은 문제 없다(다른 플러그인이 쓸 수 있는 이름)
    let ok = parse_manifest(&with(
        json!({"settings": "./s.jsonc", "secrets": ["tmdbApiKey"]}),
    ));
    // `secrets` 만 있고 `settings` 가 없으면 기존 오류가 먼저다(권한 검사보다 앞)
    let alone = parse_manifest(&with(
        json!({"permissions": ["meta.tmdb"], "secrets": ["tmdbApiKey"]}),
    ));

    // Assert
    assert!(ok.is_ok());
    assert_eq!(
        alone.expect_err("alone"),
        ManifestError::SecretsWithoutSettings
    );
}
