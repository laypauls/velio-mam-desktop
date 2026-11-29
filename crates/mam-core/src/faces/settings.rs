//! 얼굴 인식 설정 — `settings` 테이블의 두 행 (JSON 불리언). 없거나 잘못된 값은 **꺼짐**이다 (기본 꺼짐).
//!
//! 읽기 경로는 행을 만들지 않는다. 쓰기만 `INSERT ... ON CONFLICT` 로 갱신한다.

use rusqlite::{Connection, OptionalExtension, params};

pub const SETTING_ENABLED: &str = "faces.enabled";
pub const SETTING_NOTICE: &str = "faces.noticeAccepted";

fn get_flag(conn: &Connection, key: &str) -> rusqlite::Result<bool> {
    let raw: Option<String> = conn
        .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
            r.get(0)
        })
        .optional()?;
    Ok(raw.is_some_and(|s| s.trim() == "true"))
}

fn put_flag(conn: &Connection, key: &str, on: bool) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![key, if on { "true" } else { "false" }],
    )?;
    Ok(())
}

/// `faces.enabled` (기본 false)
pub fn is_enabled(conn: &Connection) -> rusqlite::Result<bool> {
    get_flag(conn, SETTING_ENABLED)
}

/// `faces.noticeAccepted` (기본 false) — 처음 켤 때의 안내를 확인했는가
pub fn is_notice_accepted(conn: &Connection) -> rusqlite::Result<bool> {
    get_flag(conn, SETTING_NOTICE)
}

pub fn set_enabled(conn: &Connection, on: bool) -> rusqlite::Result<()> {
    put_flag(conn, SETTING_ENABLED, on)
}

pub fn set_notice_accepted(conn: &Connection, on: bool) -> rusqlite::Result<()> {
    put_flag(conn, SETTING_NOTICE, on)
}

/// 자동 묶기 임계값(코사인) 허용 범위·기본값 — 한 곳에서만 정의한다. 기본값은 LFW 측정(정밀도 1.000 · 재현율 0.990)으로 정했다.
pub const GROUP_THRESHOLD_MIN: f64 = 0.40;
pub const GROUP_THRESHOLD_MAX: f64 = 0.70;
pub const GROUP_THRESHOLD_DEFAULT: f64 = 0.55;
pub const SETTING_GROUP_THRESHOLD: &str = "faces.groupThreshold";

/// 범위 안(경계 포함)의 유한한 값만 받아 0.01 단위로 반올림한다. 아니면 `None`.
pub fn normalize_group_threshold(value: f64) -> Option<f64> {
    (value.is_finite() && (GROUP_THRESHOLD_MIN..=GROUP_THRESHOLD_MAX).contains(&value))
        .then(|| (value * 100.0).round() / 100.0)
}

/// `faces.groupThreshold` — 행이 없거나 숫자가 아니거나 범위 밖이면 기본값. 읽기는 행을 만들지 않는다.
pub fn group_threshold(conn: &Connection) -> rusqlite::Result<f64> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            [SETTING_GROUP_THRESHOLD],
            |r| r.get(0),
        )
        .optional()?;
    Ok(raw
        .and_then(|s| s.trim().parse::<f64>().ok())
        .and_then(normalize_group_threshold)
        .unwrap_or(GROUP_THRESHOLD_DEFAULT))
}

/// 범위 검사·반올림은 [`normalize_group_threshold`] 로 먼저 한다 — 여기서는 이미 정규화된 값만 저장한다.
pub fn set_group_threshold(conn: &Connection, value: f64) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![SETTING_GROUP_THRESHOLD, format!("{value:.2}")],
    )?;
    Ok(())
}
