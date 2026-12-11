//! 비밀 키 기록(`.secret-keys.json`) 회귀 시험 (T-psecret-10 ~ 14) — 같은 id 의 이후 패키지가 `secrets` 선언에서 키를 빼도
//! 사용자가 넣은 값이 `settings.get` 으로 새지 않는다. 실제 파일 시스템(임시 폴더)·게이트 ON(활성 플러그인) 상태로 검증한다.
//!
//! 분류: Business rule(비밀 비노출) / External(기록 파일 손상) / Concurrency(재시작·재설치 시나리오) / Validation(안전하지 않은 기록 경로)

use crate::common::{self, Fx};

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use mam_core::plugin_files::PluginDataLayout;
use mam_plugin_gateway::{PluginSettingsStore, SecretState};
use mam_plugin_manifest::{SettingKey, SettingsTemplate};
use serde_json::json;
use tempfile::TempDir;

const ID: &str = "com.example.keys";
const SECRET: &str = "SECRET-KEEP-4471-zq";
const RECORD: &str = ".secret-keys.json";

const TEMPLATE: &str = r#"{
    "minScore": 0.5,
    "apiKey": "",
}"#;

fn template(secrets: &[&str]) -> Arc<SettingsTemplate> {
    let keys: Vec<SettingKey> = secrets
        .iter()
        .map(|k| SettingKey::parse(k, "secrets[0]").unwrap())
        .collect();
    Arc::new(SettingsTemplate::parse(TEMPLATE, &keys).unwrap())
}

fn layout(tmp: &TempDir) -> PluginDataLayout {
    let root = fs::canonicalize(tmp.path()).unwrap().join("plugin-data");
    fs::create_dir_all(&root).unwrap();
    PluginDataLayout::new(root)
}

/// 프로세스 재시작 대역 — 같은 폴더를 가리키는 새 저장소
fn fresh_store(tmp: &TempDir) -> PluginSettingsStore {
    PluginSettingsStore::new(layout(tmp)).with_stat_interval(Duration::ZERO)
}

fn record(tmp: &TempDir) -> PathBuf {
    layout(tmp).plugin_dir(ID).unwrap().join(RECORD)
}

fn write_user_value(tmp: &TempDir, text: &str) {
    let dir = layout(tmp).plugin_dir(ID).unwrap();
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("settings.json"), text).unwrap();
}

fn user_value() -> String {
    format!(r#"{{"apiKey": "{SECRET}", "minScore": 0.9}}"#)
}

#[test]
fn t_psecret_10_upgrade_that_drops_the_secret_declaration_keeps_the_value_hidden() {
    // Arrange: v1 이 apiKey 를 비밀로 선언 + 사용자가 값을 넣음 (게이트 ON — 활성 플러그인, 게이트웨이 경로)
    let fx = Fx::new();
    let p = fx.plugin(ID, &[], Some("[]"), Some("true"));
    fx.gw.settings().register(&p, Some(template(&["apiKey"])));
    let dir = fx.dir.path().join("plugin-data").join(ID);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("settings.json"), user_value()).unwrap();
    let before = fx.call(&p, &[], "settings.get", json!({})).unwrap();
    assert!(before["values"].get("apiKey").is_none());

    // Act: v2 — 템플릿에는 키가 남고 `secrets` 선언에서만 빠졌다 (업그레이드 = 같은 id 재등록)
    fx.gw.settings().register(&p, Some(template(&[])));
    let after = fx.call(&p, &[], "settings.get", json!({})).unwrap();

    // Assert: 값이 스크립트에 넘어가지 않고, 다른 설정은 그대로이며, 상태는 계속 "설정됨"
    assert!(after["values"].get("apiKey").is_none(), "{after}");
    assert!(!after.to_string().contains(SECRET));
    assert_eq!(after["values"]["minScore"], json!(0.9));
    assert_eq!(
        after["revision"], before["revision"],
        "hash still excludes the key"
    );
    let report = fx.gw.settings().report(ID).unwrap();
    assert_eq!(report.secrets.get("apiKey"), Some(&SecretState::Set));
    // 기록 파일은 키 이름만 담는다
    let rec = fs::read_to_string(dir.join(RECORD)).unwrap();
    assert!(rec.contains("apiKey") && !rec.contains(SECRET), "{rec}");
}

#[test]
fn t_psecret_11_keep_data_uninstall_and_reinstall_without_declaration_stays_hidden() {
    // Arrange: v1 설치 → 값 입력
    let tmp = TempDir::new().unwrap();
    let s = fresh_store(&tmp);
    let p = common::plugin_id(ID);
    s.register(&p, Some(template(&["apiKey"])));
    write_user_value(&tmp, &user_value());
    assert!(s.public(ID).unwrap().values.get("apiKey").is_none());

    // Act: keep_data 제거(슬롯만 내림) → 재시작 → 선언 없는 v2 재설치
    s.unregister(ID);
    assert!(record(&tmp).is_file(), "the record survives uninstall");
    drop(s);
    let s2 = fresh_store(&tmp);
    s2.register(&p, Some(template(&[])));

    // Assert
    let public = s2.public(ID).unwrap();
    assert!(public.values.get("apiKey").is_none());
    assert_eq!(public.values["minScore"], json!(0.9));
    assert_eq!(s2.report(ID).unwrap().secrets["apiKey"], SecretState::Set);
    assert!(
        s2.secret(ID, "apiKey").is_err(),
        "not declared by the current manifest"
    );
    // 선언 없는 버전을 거친 뒤 다시 선언하는 v3 도 같은 값을 비밀로 본다
    s2.register(&p, None);
    s2.register(&p, Some(template(&["apiKey"])));
    assert_eq!(s2.secret(ID, "apiKey").unwrap().unwrap().expose(), SECRET);
    // 설치 트랜잭션용 해시도 기록을 반영한다 (등록 뒤 해시와 같다)
    let hash_with = s2.public_hash_with(ID, &template(&[]));
    assert_eq!(hash_with, s2.public_hash(ID).unwrap());
}

#[test]
fn t_psecret_12_corrupted_record_reads_as_empty_but_memory_never_shrinks() {
    // Arrange: 기록 파일을 깨뜨린 상태에서 시작
    let tmp = TempDir::new().unwrap();
    let s = fresh_store(&tmp);
    let p = common::plugin_id(ID);
    s.register(&p, Some(template(&["apiKey"])));
    write_user_value(&tmp, &user_value());
    fs::write(record(&tmp), "{ not json").unwrap();

    // Act 1: 같은 프로세스에서 선언 없는 v2 — 메모리의 집합은 줄지 않는다
    s.register(&p, Some(template(&[])));

    // Assert 1
    assert!(s.public(ID).unwrap().values.get("apiKey").is_none());
    assert!(
        fs::read_to_string(record(&tmp)).unwrap().contains("apiKey"),
        "record is rewritten from the in-memory union"
    );

    // Act 2: 재시작 + 기록 손상 + 이번 선언에도 키가 없다 → 알 수 없으므로 빈 집합 (패닉·오류 없음)
    fs::write(record(&tmp), [0xff, 0xfe, 0x00]).unwrap();
    let s2 = fresh_store(&tmp);
    s2.register(&p, Some(template(&[])));
    assert!(s2.public(ID).is_some());
    // 이번 선언이 키를 비밀로 선언하면 손상된 기록은 유효한 기록으로 복구된다
    s2.register(&p, Some(template(&["apiKey"])));
    assert!(s2.public(ID).unwrap().values.get("apiKey").is_none());
    let rec = fs::read_to_string(record(&tmp)).unwrap();
    assert!(rec.contains("apiKey"), "{rec}");
}

#[test]
fn t_psecret_13_record_is_deleted_only_with_the_whole_folder() {
    // Arrange
    let tmp = TempDir::new().unwrap();
    let s = fresh_store(&tmp);
    let p = common::plugin_id(ID);
    s.register(&p, Some(template(&["apiKey"])));
    write_user_value(&tmp, &user_value());
    assert!(record(&tmp).is_file());

    // Act / Assert: images/ 를 만들고 사슬을 확인해도 기록 파일은 그대로 (이미지 정리는 images/ 만 훑는다)
    let l = layout(&tmp);
    l.ensure_images_dir(ID).unwrap();
    assert!(record(&tmp).is_file());

    // Act: keep_data=false 제거 = 폴더째 삭제 → 기록도 사라진다 (같은 id 재설치는 새 출발)
    s.unregister(ID);
    l.remove_plugin_dir(ID).unwrap();
    assert!(!record(&tmp).exists());
    let s2 = fresh_store(&tmp);
    s2.register(&p, Some(template(&[])));
    write_user_value(&tmp, &user_value());
    assert_eq!(s2.public(ID).unwrap().values["apiKey"], json!(SECRET));
}

#[test]
fn t_psecret_14_record_with_a_folder_in_its_place_is_refused_not_followed() {
    // Arrange: 기록 파일 자리에 폴더
    let tmp = TempDir::new().unwrap();
    let l = layout(&tmp);
    l.ensure_plugin_dir(ID).unwrap();
    fs::create_dir_all(record(&tmp)).unwrap();
    fs::write(record(&tmp).join("inside.txt"), "x").unwrap();
    let s = fresh_store(&tmp);
    let p = common::plugin_id(ID);

    // Act: 등록은 성공하고(메모리에는 유지) 폴더는 건드리지 않는다
    s.register(&p, Some(template(&["apiKey"])));
    write_user_value(&tmp, &user_value());

    // Assert
    assert!(s.public(ID).unwrap().values.get("apiKey").is_none());
    assert!(record(&tmp).is_dir() && record(&tmp).join("inside.txt").is_file());
}
