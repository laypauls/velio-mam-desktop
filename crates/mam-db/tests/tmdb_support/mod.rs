//! TMDB 표 테스트 공용 헬퍼 (T-tmdb-db-*) — 실제 SQLite 에 마이그레이션을 적용해 쓴다.
#![allow(dead_code)]

use crate::common::{FixedClock, T0, TestDb, shipped_migrations};
use mam_db::plugin_registry::{ensure, ensure_provider};
use mam_db::{migrate_with, open};
use rusqlite::Connection;
use tempfile::TempDir;

pub const HEX_A: &str = "0123456789abcdef0123456789abcdef";
pub const HEX_B: &str = "fedcba9876543210fedcba9876543210";
pub const HEX_C: &str = "00112233445566778899aabbccddeeff";

/// 마이그레이션을 `upto` 까지만 적용한 DB (구 스키마 시험)
pub fn db_upto(upto: i32) -> TestDb {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("mam.sqlite");
    let backup_dir = dir.path().join("backups");
    let mut conn = open(&db_path).unwrap();
    let ms: Vec<_> = shipped_migrations()
        .into_iter()
        .filter(|m| m.version() <= upto)
        .collect();
    migrate_with(&mut conn, &ms, &backup_dir, &FixedClock(T0)).unwrap();
    TestDb {
        dir,
        db_path,
        backup_dir,
        conn,
    }
}

/// `(plugin_ref, provider_ref)` — 레지스트리에 없으면 만든다
pub fn ids(conn: &Connection, plugin: &str, provider: &str) -> (i64, i64) {
    let pr = ensure(conn, plugin).unwrap();
    (pr, ensure_provider(conn, pr, provider).unwrap())
}

/// 구성 노드 행 하나 (`parent` 없음 = 깊이 1)
pub fn node(conn: &Connection, pr: i64, vr: i64, key_path: &str, parent: Option<i64>) -> i64 {
    let depth = if parent.is_some() { 2 } else { 1 };
    conn.execute(
        "INSERT INTO plugin_struct_nodes (plugin_ref, provider_ref, parent_id, depth, key_path, title, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, 't', 0)",
        (pr, vr, parent, depth, key_path),
    )
    .unwrap();
    conn.last_insert_rowid()
}

pub fn n(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

/// 플러그인의 TMDB 표별 행 수 `[cache, requests, waiters, links, seasons, episodes, tmdb images]`
pub fn counts(conn: &Connection, pr: i64) -> [i64; 7] {
    let q = |t: &str, extra: &str| {
        n(
            conn,
            &format!("SELECT COUNT(*) FROM {t} WHERE plugin_ref = {pr}{extra}"),
        )
    };
    [
        q("tmdb_cache", ""),
        q("tmdb_requests", ""),
        q("tmdb_waiters", ""),
        q("tmdb_links", ""),
        q("tmdb_season_refs", ""),
        q("tmdb_episode_refs", ""),
        q("plugin_images", " AND source = 'tmdb'"),
    ]
}

/// 모든 TMDB 표에 행을 하나씩 채운다 (캐시 본문·키에 `marker` 를 넣어 백업 잔존 검사에 쓴다).
/// 연결은 auto 1 + user 1. `plugin_images` 는 tmdb 1 + 다른 원천 1. 자산 id 를 돌려준다
pub fn seed_all(conn: &Connection, plugin: &str, marker: &str) -> i64 {
    let (pr, vr) = ids(conn, plugin, "tv");
    let asset = crate::common::insert_asset(conn);
    conn.execute(
        "INSERT INTO tmdb_cache (plugin_ref, cache_key, kind, status, body, poster_image_id, fetched_at, refresh_after, expires_at)
         VALUES (?1, ?2, 'tv', 'ok', ?3, ?4, ?5, ?5, ?5)",
        (pr, format!("d1:tv:{marker}"), format!("{{\"overview\":\"{marker}\"}}"), HEX_A, T0),
    )
    .unwrap();
    conn.execute(
        "INSERT INTO tmdb_requests (plugin_ref, request_key, kind, params, state, reason, priority, next_at, created_at, updated_at)
         VALUES (?1, ?2, 'search', '{}', 'deferred', 'settle', 50, ?3, ?3, ?3)",
        (pr, format!("s1:tv:{marker}"), T0),
    )
    .unwrap();
    conn.execute(
        "INSERT INTO tmdb_waiters (plugin_ref, request_key, asset_id, created_at) VALUES (?1, ?2, ?3, ?4)",
        (pr, format!("s1:tv:{marker}"), asset, T0),
    )
    .unwrap();
    for (key, origin, id) in [("auto-node", "auto", 1399), ("user-node", "user", 1400)] {
        conn.execute(
            "INSERT INTO tmdb_links (plugin_ref, provider_ref, key_path, origin, state, media_type, tmdb_id, updated_at)
             VALUES (?1, ?2, ?3, ?4, 'linked', 'tv', ?5, ?6)",
            (pr, vr, key, origin, id, T0),
        )
        .unwrap();
    }
    conn.execute(
        "INSERT INTO tmdb_season_refs (plugin_ref, provider_ref, key_path, season, updated_at) VALUES (?1, ?2, 'auto-node', 1, ?3)",
        (pr, vr, T0),
    )
    .unwrap();
    conn.execute(
        "INSERT INTO tmdb_episode_refs (plugin_ref, provider_ref, asset_id, season, episode, updated_at) VALUES (?1, ?2, ?3, 1, 2, ?4)",
        (pr, vr, asset, T0),
    )
    .unwrap();
    for (id, source) in [(HEX_A, "tmdb"), (HEX_B, "other")] {
        conn.execute(
            "INSERT INTO plugin_images (plugin_ref, image_id, source, source_ref, bytes, width, height, fetched_at, last_used_at)
             VALUES (?1, ?2, ?3, ?2, 10, 1, 1, ?4, ?4)",
            (pr, id, source, T0),
        )
        .unwrap();
    }
    asset
}

/// 위치 매개변수 `?N` 의 최대 N 만큼 정수 1 을 묶어 EXPLAIN QUERY PLAN 상세를 모은다
pub fn plan(conn: &Connection, sql: &str) -> Vec<String> {
    let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
    let binds = (1..=9)
        .rev()
        .find(|k| sql.contains(&format!("?{k}")))
        .unwrap_or(0);
    stmt.query_map(
        rusqlite::params_from_iter(std::iter::repeat_n(1i64, binds)),
        |r| r.get::<_, String>(3),
    )
    .unwrap()
    .map(Result::unwrap)
    .collect()
}
