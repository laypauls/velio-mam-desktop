//! 장면 검색 최근 검색어 설정 `sceneRecentSearches` (T-settings-ssr-01 ~ 05).
//!
//! 분류: Happy (01 기본값·계약 이름, 02 왕복·재시작 뒤 유지) / Validation (03 잘못된 패치) / Boundary (04 8개·500자 경계) /
//! Business rule (05 손상 저장값은 기본값 + 경고)

use crate::common;

use common::migrated_db;
use mam_db::SettingsError;
use mam_db::settings;
use rusqlite::Connection;
use serde_json::{Map, Value, json};

fn patch(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

fn put_raw(conn: &Connection, key: &str, raw: &str) {
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)",
        [key, raw],
    )
    .unwrap();
}

fn count_rows(conn: &Connection) -> i64 {
    conn.query_row("SELECT COUNT(*) FROM settings", [], |r| r.get(0))
        .unwrap()
}

#[test]
fn t_settings_ssr_01_default_is_empty_array_with_contract_name() {
    let (s, warnings) = settings::load(&migrated_db().conn).unwrap();

    assert!(s.scene_recent_searches.is_empty());
    let v = serde_json::to_value(&s).unwrap();
    assert_eq!(v["sceneRecentSearches"], json!([]));
    assert!(warnings.is_empty());
}

#[test]
fn t_settings_ssr_02_round_trips_order_and_survives_reload() {
    let mut db = migrated_db();

    let s = settings::update(
        &mut db.conn,
        &patch(json!({"sceneRecentSearches": ["예산 회의", "budget", "한 글자"]})),
    )
    .unwrap();

    assert_eq!(s.scene_recent_searches, ["예산 회의", "budget", "한 글자"]);
    assert_eq!(
        settings::load(&db.conn).unwrap().0,
        s,
        "reload keeps the order"
    );
    // "지우기" = []
    let s = settings::update(&mut db.conn, &patch(json!({"sceneRecentSearches": []}))).unwrap();
    assert!(s.scene_recent_searches.is_empty());
    assert_eq!(settings::load(&db.conn).unwrap().0, s);
}

#[test]
fn t_settings_ssr_03_invalid_values_are_rejected_and_nothing_is_stored() {
    let mut db = migrated_db();
    for bad in [
        json!("예산"),
        json!(null),
        json!(1),
        json!({"a": 1}),
        json!([1]),
        json!([null]),
        json!([["중첩"]]),
        json!([""]),
        json!(["   "]),
        json!([" 앞공백"]),
        json!(["뒤공백 "]),
        json!(["a\u{0}b"]),
    ] {
        let err = settings::update(
            &mut db.conn,
            &patch(json!({"sceneRecentSearches": bad.clone()})),
        )
        .unwrap_err();
        assert!(
            matches!(&err, SettingsError::Invalid(f) if f == "sceneRecentSearches"),
            "{bad}: {err:?}"
        );
    }
    assert_eq!(count_rows(&db.conn), 0);
}

#[test]
fn t_settings_ssr_04_boundaries_eight_items_and_max_chars() {
    let mut db = migrated_db();
    let eight: Vec<String> = (0..8).map(|i| format!("검색 {i}")).collect();
    let longest = "가".repeat(settings::SCENE_RECENT_MAX_CHARS);

    // 경계 안: 8개, 500자
    let s = settings::update(
        &mut db.conn,
        &patch(json!({"sceneRecentSearches": eight.clone()})),
    )
    .unwrap();
    assert_eq!(s.scene_recent_searches, eight);
    let s = settings::update(
        &mut db.conn,
        &patch(json!({"sceneRecentSearches": [longest.clone()]})),
    )
    .unwrap();
    assert_eq!(s.scene_recent_searches[0].chars().count(), 500);

    // 경계 밖: 9개, 501자 -> 거절하고 기존 값을 유지
    let nine: Vec<String> = (0..9).map(|i| format!("검색 {i}")).collect();
    for bad in [json!(nine), json!(["가".repeat(501)])] {
        let err = settings::update(&mut db.conn, &patch(json!({"sceneRecentSearches": bad})))
            .unwrap_err();
        assert!(matches!(&err, SettingsError::Invalid(f) if f == "sceneRecentSearches"));
    }
    assert_eq!(
        settings::load(&db.conn).unwrap().0.scene_recent_searches,
        [longest]
    );
}

#[test]
fn t_settings_ssr_05_corrupt_stored_value_falls_back_to_default_with_warning() {
    // 배열이 아닌 저장값
    let db = migrated_db();
    put_raw(&db.conn, "scene_recent_searches", "\"예산\"");
    let (s, warnings) = settings::load(&db.conn).unwrap();
    assert!(s.scene_recent_searches.is_empty());
    assert_eq!(warnings.len(), 1, "{warnings:?}");

    // 정상 저장값은 그대로
    let db = migrated_db();
    put_raw(&db.conn, "scene_recent_searches", "[\"예산\",\"회의\"]");
    let (s, warnings) = settings::load(&db.conn).unwrap();
    assert_eq!(s.scene_recent_searches, ["예산", "회의"]);
    assert!(warnings.is_empty());
}
