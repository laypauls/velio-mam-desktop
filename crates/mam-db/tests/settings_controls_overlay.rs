//! 플레이어 컨트롤 오버레이 설정 `playerControlsOverlay` (T-set-overlay-NN).
//!
//! 분류: Happy (기본값·왕복) / Validation (bool 외 값 거부) / Business rule (손상 저장값은 기본값 + 경고)

use crate::common;

use common::migrated_db;
use mam_db::{SettingsError, settings};
use rusqlite::Connection;
use serde_json::{Map, Value, json};

fn patch(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

fn put_raw(conn: &Connection, key: &str, raw: &str) {
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [key, raw],
    )
    .unwrap();
}

#[test]
fn t_set_overlay_01_default_is_false_with_contract_name() {
    // Arrange / Act
    let db = migrated_db();
    let (s, warnings) = settings::load(&db.conn).unwrap();

    // Assert
    assert!(!s.player_controls_overlay);
    let v = serde_json::to_value(&s).unwrap();
    assert_eq!(v["playerControlsOverlay"], json!(false));
    assert!(warnings.is_empty());
}

#[test]
fn t_set_overlay_02_update_round_trips_true_then_false() {
    // Arrange
    let mut db = migrated_db();

    // Act
    let on =
        settings::update(&mut db.conn, &patch(json!({"playerControlsOverlay": true}))).unwrap();

    // Assert
    assert!(on.player_controls_overlay);
    assert_eq!(settings::load(&db.conn).unwrap().0, on);
    let off = settings::update(
        &mut db.conn,
        &patch(json!({"playerControlsOverlay": false})),
    )
    .unwrap();
    assert!(!off.player_controls_overlay);
    assert_eq!(settings::load(&db.conn).unwrap().0, off);
}

#[test]
fn t_set_overlay_03_non_bool_is_rejected_and_stored_value_is_unchanged() {
    // Arrange
    let mut db = migrated_db();
    settings::update(&mut db.conn, &patch(json!({"playerControlsOverlay": true}))).unwrap();

    // Act / Assert
    for bad in [
        json!(1),
        json!(0),
        json!("true"),
        json!("on"),
        Value::Null,
        json!([true]),
    ] {
        let err = settings::update(
            &mut db.conn,
            &patch(json!({"playerControlsOverlay": bad.clone()})),
        )
        .unwrap_err();
        assert!(
            matches!(&err, SettingsError::Invalid(f) if f == "playerControlsOverlay"),
            "{bad}"
        );
        assert!(
            settings::load(&db.conn).unwrap().0.player_controls_overlay,
            "{bad}"
        );
    }
}

#[test]
fn t_set_overlay_04_corrupt_stored_value_falls_back_to_default_with_warning() {
    // Arrange
    let db = migrated_db();

    // Act / Assert
    for raw in ["\"yes\"", "1", "null", "not json"] {
        put_raw(&db.conn, "player_controls_overlay", raw);
        let (s, warnings) = settings::load(&db.conn).unwrap();
        assert!(!s.player_controls_overlay, "{raw}");
        assert_eq!(warnings.len(), 1, "{raw}: {warnings:?}");
    }
}
