//! `tmdb_waiters` — 캐시 미스를 낸 자산. 요청 행이 끝나 지워져도 남는다(요청 FK 없음) — 정착 지연 뒤에 소비한다.

use rusqlite::{Connection, params};

pub const INSERT_SQL: &str =
    "INSERT INTO tmdb_waiters (plugin_ref, request_key, asset_id, created_at)
       VALUES (?1, ?2, ?3, ?4)
     ON CONFLICT (plugin_ref, request_key, asset_id) DO NOTHING";
pub const OF_SQL: &str = "SELECT asset_id, created_at FROM tmdb_waiters
       WHERE plugin_ref = ?1 AND request_key = ?2 LIMIT ?3";
/// 부팅 훑기 — 캐시가 이미 채워졌는데 남은 대기 자산 (`?1` = 이 시각 이전에 기록된 것)
pub const READY_BOOT_SQL: &str =
    "SELECT w.plugin_ref, w.request_key, w.asset_id FROM tmdb_waiters w
       JOIN tmdb_cache c ON c.plugin_ref = w.plugin_ref AND c.cache_key = w.request_key
       WHERE w.created_at <= ?1 LIMIT ?2";
pub const DELETE_ONE_SQL: &str =
    "DELETE FROM tmdb_waiters WHERE plugin_ref = ?1 AND request_key = ?2 AND asset_id = ?3";
pub const DELETE_KEY_SQL: &str =
    "DELETE FROM tmdb_waiters WHERE plugin_ref = ?1 AND request_key = ?2";

/// 대기 자산 한 행
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Waiter {
    pub asset_id: i64,
    pub created_at: i64,
}

/// 부팅 훑기 결과
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadyWaiter {
    pub plugin_ref: i64,
    pub request_key: String,
    pub asset_id: i64,
}

/// 대기 자산을 기록한다 (이미 있으면 처음 시각 유지). 새로 들어간 행 수
pub fn waiter_insert(
    conn: &Connection,
    plugin_ref: i64,
    request_key: &str,
    asset_id: i64,
    now: i64,
) -> rusqlite::Result<usize> {
    conn.prepare_cached(INSERT_SQL)?
        .execute(params![plugin_ref, request_key, asset_id, now])
}

/// 요청 키의 대기 자산 (최대 `limit`)
pub fn waiters_of(
    conn: &Connection,
    plugin_ref: i64,
    request_key: &str,
    limit: usize,
) -> rusqlite::Result<Vec<Waiter>> {
    let mut stmt = conn.prepare_cached(OF_SQL)?;
    stmt.query_map(
        params![plugin_ref, request_key, super::to_limit(limit)],
        |r| {
            Ok(Waiter {
                asset_id: r.get(0)?,
                created_at: r.get(1)?,
            })
        },
    )?
    .collect()
}

/// 캐시가 있는 요청 키의 대기 자산 중 `created_at <= before` 인 것 (시작 시 한 번 훑는다)
pub fn waiters_ready_boot(
    conn: &Connection,
    before: i64,
    limit: usize,
) -> rusqlite::Result<Vec<ReadyWaiter>> {
    let mut stmt = conn.prepare_cached(READY_BOOT_SQL)?;
    stmt.query_map(params![before, super::to_limit(limit)], |r| {
        Ok(ReadyWaiter {
            plugin_ref: r.get(0)?,
            request_key: r.get(1)?,
            asset_id: r.get(2)?,
        })
    })?
    .collect()
}

/// 재대기에 성공한 자산을 지운다. 지운 행 수
pub fn waiters_delete(
    conn: &Connection,
    plugin_ref: i64,
    request_key: &str,
    asset_ids: &[i64],
) -> rusqlite::Result<usize> {
    let mut stmt = conn.prepare_cached(DELETE_ONE_SQL)?;
    let mut n = 0;
    for a in asset_ids {
        n += stmt.execute(params![plugin_ref, request_key, a])?;
    }
    Ok(n)
}

/// 요청 키의 대기 자산 전부 (만료된 deferred 요청 정리). 지운 행 수
pub fn waiters_delete_key(
    conn: &Connection,
    plugin_ref: i64,
    request_key: &str,
) -> rusqlite::Result<usize> {
    conn.prepare_cached(DELETE_KEY_SQL)?
        .execute(params![plugin_ref, request_key])
}
