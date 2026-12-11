//! 호스트 예약 설정 키 `order` (T-enrich-order-01 ~ 03) — 실제 임시 폴더의 사용자 파일을 읽는다.
//! 단위 시험은 `src/settings_file/order.rs`.
//!
//! 분류: Happy / Boundary(0·9999·10000·미선언) / Validation(무효 형식) / Business rule(예약 키 — 비공개·해시 제외)

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use mam_core::plugin_files::PluginDataLayout;
use mam_plugin_gateway::{DEFAULT_ORDER, PluginSettingsStore};
use mam_plugin_manifest::{PluginId, SettingsTemplate};
use serde_json::json;
use tempfile::TempDir;

use crate::common;

const ID: &str = "com.example.order";

const PLAIN: &str = r#"{ "minScore": 0.5, "label": "x" }"#;
const WITH_ORDER: &str = r#"{
    // 순서 / order
    "order": 200,
    "minScore": 0.5,
    "label": "x"
}"#;

fn pid() -> PluginId {
    common::plugin_id(ID)
}

fn template(src: &str) -> Arc<SettingsTemplate> {
    Arc::new(SettingsTemplate::parse(src, &[]).unwrap())
}

/// 매 호출 stat 하는 저장소 — 파일을 바꾼 직후에도 새 값을 읽는다
fn store() -> (TempDir, PluginSettingsStore) {
    let tmp = TempDir::new().unwrap();
    let root = fs::canonicalize(tmp.path()).unwrap().join("plugin-data");
    fs::create_dir_all(&root).unwrap();
    let s =
        PluginSettingsStore::new(PluginDataLayout::new(root)).with_stat_interval(Duration::ZERO);
    (tmp, s)
}

fn write_user(s: &PluginSettingsStore, bytes: &str) {
    let p: PathBuf = s.layout().root().join(ID).join("settings.json");
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, bytes).unwrap();
}

#[test]
fn t_enrich_order_01_reads_template_default_user_value_and_falls_back_to_100() {
    // Arrange
    let (_t, s) = store();
    s.register(&pid(), Some(template(WITH_ORDER)));

    // Act / Assert — 템플릿 200, 파일 없음
    assert_eq!(s.order(ID), 200);
    // 사용자 값이 우선 (경계값 포함)
    for (text, want) in [
        (r#"{ "order": 150 }"#, 150),
        (r#"{ "order": 0 }"#, 0),
        (r#"{ "order": 9999 }"#, 9999),
    ] {
        write_user(&s, text);
        assert_eq!(s.order(ID), want, "{text}");
    }
    // 사용자가 키를 지우면 템플릿 기본
    write_user(&s, r#"{ "minScore": 0.7 }"#);
    assert_eq!(s.order(ID), 200);

    // 템플릿에 키가 없으면 100, 사용자 값은 템플릿에 없어도 받는다
    let (_t2, s2) = store();
    s2.register(&pid(), Some(template(PLAIN)));
    assert_eq!(s2.order(ID), DEFAULT_ORDER);
    write_user(&s2, r#"{ "order": 150 }"#);
    assert_eq!(s2.order(ID), 150);

    // 설정 미선언·등록 해제(Broken 처리 경로) 플러그인은 100
    assert_eq!(s2.order("com.example.undeclared"), 100);
    s2.unregister(ID);
    assert_eq!(s2.order(ID), 100);

    // 템플릿 자체의 order 가 무효이면 100
    let (_t3, s3) = store();
    s3.register(
        &pid(),
        Some(template(r#"{ "order": "late", "label": "x" }"#)),
    );
    assert_eq!(s3.order(ID), 100);
    let (_t4, s4) = store();
    s4.register(&pid(), Some(template(r#"{ "order": 10000 }"#)));
    assert_eq!(s4.order(ID), 100);
}

#[test]
fn t_enrich_order_01b_reading_the_order_does_not_prime_the_settings_cache() {
    // 분류: Concurrency/Time — 회귀: 목록 조회(order)가 캐시를 "파일 없음" 으로 채우면 직후 저장한 파일을 settings.get 이 1 초간 못 본다
    // Arrange — 기본 stat 간격(1 초)
    let tmp = TempDir::new().unwrap();
    let root = fs::canonicalize(tmp.path()).unwrap().join("plugin-data");
    fs::create_dir_all(&root).unwrap();
    let s = PluginSettingsStore::new(PluginDataLayout::new(root));
    s.register(&pid(), Some(template(PLAIN)));
    assert_eq!(s.order(ID), 100);

    // Act
    write_user(&s, r#"{ "minScore": 0.9, "order": 7 }"#);

    // Assert
    assert_eq!(s.public(ID).unwrap().values["minScore"], json!(0.9));
    assert_eq!(s.order(ID), 7);
}

#[test]
fn t_enrich_order_02_invalid_values_use_the_default_and_report_the_key_without_failing() {
    // Arrange — 기본값이 200 인 템플릿과 100 인(키 없음) 템플릿 둘 다
    for (src, default) in [(WITH_ORDER, 200), (PLAIN, 100)] {
        let (_t, s) = store();
        s.register(&pid(), Some(template(src)));
        for bad in [
            r#""abc""#,
            r#""150""#,
            "150.5",
            "150.0",
            "-1",
            "10000",
            "99999999999999999999",
            "null",
            "true",
            "[1]",
            r#"{ "a": 1 }"#,
        ] {
            // Act
            write_user(&s, &format!(r#"{{ "order": {bad}, "label": "y" }}"#));
            let r = s.report(ID).unwrap();

            // Assert — 기본값, order 만 invalid, 파일 이슈 없음, 다른 키는 그대로 반영
            assert_eq!(s.order(ID), default, "{bad}");
            assert_eq!(r.invalid_keys, vec!["order"], "{bad}");
            assert!(r.unknown_keys.is_empty() && r.issue.is_none(), "{bad}");
            assert_eq!(s.public(ID).unwrap().values["label"], json!("y"), "{bad}");
        }
    }
}

#[test]
fn t_enrich_order_03_reserved_key_is_private_and_outside_the_hashes() {
    // Arrange
    let (_t, with) = store();
    with.register(&pid(), Some(template(WITH_ORDER)));
    let (_t2, without) = store();
    without.register(&pid(), Some(template(PLAIN)));

    // 템플릿에 order 를 더해도 defaults_hash·public_hash 는 같다 (기존 사용자의 "설정 변경" 오탐 없음)
    let (rw, rp) = (with.report(ID).unwrap(), without.report(ID).unwrap());
    assert_eq!(rw.defaults_hash, rp.defaults_hash);
    assert_eq!(rw.public_hash, rp.public_hash);
    let before = rp.public_hash.clone();

    // Act — 템플릿에 없는 키여도 사용자 값을 받는다
    write_user(&without, r#"{ "order": 150 }"#);
    let r = without.report(ID).unwrap();
    let public = without.public(ID).unwrap();

    // Assert
    assert_eq!(without.order(ID), 150);
    assert!(r.unknown_keys.is_empty() && r.invalid_keys.is_empty());
    assert_eq!(r.public_hash, before, "order 만 바꿔도 해시는 그대로");
    assert_eq!(public.revision, before[..16]);
    assert!(
        public.values.get("order").is_none(),
        "settings.get 에는 order 가 없다"
    );
    assert_eq!(public.values["minScore"], json!(0.5));

    // 템플릿이 order 를 가져도 스크립트가 보는 값에는 없다
    write_user(&with, r#"{ "order": 5 }"#);
    assert_eq!(with.order(ID), 5);
    assert!(with.public(ID).unwrap().values.get("order").is_none());
    assert_eq!(with.report(ID).unwrap().public_hash, before);

    // 다른 키를 바꾸면 해시는 달라진다 (제외가 키 하나에만 적용됨)
    write_user(&with, r#"{ "order": 5, "minScore": 0.9 }"#);
    assert_ne!(with.report(ID).unwrap().public_hash, before);
}
