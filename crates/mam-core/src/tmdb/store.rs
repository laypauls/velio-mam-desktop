//! 캐시 읽기·쓰기 규칙 (명세 §5.2) — TTL 은 새로 받기 시각(`refresh_after`), 최대 보관은 `expires_at`(180일).
//! 읽기는 `expires_at > now` 일 때만 히트로 본다(정리 전이라도 만료 값은 쓰지 않는다).

use mam_db::tmdb::cache::{CacheRow, NewCache, cache_get, cache_put};
use rusqlite::{Connection, OptionalExtension};

pub const DAY_MS: i64 = 86_400_000;
/// 새로 받기 주기 (검색·상세·시즌, 결과 0건 포함)
pub const REFRESH_MS: i64 = 7 * DAY_MS;
/// 상세 `not_found` 는 1일
pub const NOT_FOUND_REFRESH_MS: i64 = DAY_MS;
/// 최대 보관 (TMDB 약관 — 180일보다 오래 보관하지 않는다)
pub const RETAIN_MS: i64 = 180 * DAY_MS;

/// 캐시 항목 종류 문자열 (`tmdb_cache.kind`)
pub const KIND_SEARCH: &str = "search";
pub const KIND_SEASON: &str = "season";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub row: CacheRow,
    /// 새로 받을 때가 지났다 (값은 아직 쓸 수 있다)
    pub stale: bool,
}

/// 만료 전 히트만 돌려준다
pub fn read(
    conn: &Connection,
    plugin_ref: i64,
    key: &str,
    now: i64,
) -> rusqlite::Result<Option<Hit>> {
    Ok(cache_get(conn, plugin_ref, key)?
        .filter(|r| r.expires_at > now)
        .map(|row| Hit {
            stale: row.refresh_after <= now,
            row,
        }))
}

/// 성공 응답 저장 (`body` = 축소 JSON)
pub fn write_ok(
    conn: &Connection,
    plugin_ref: i64,
    key: &str,
    kind: &str,
    body: &str,
    now: i64,
) -> rusqlite::Result<usize> {
    cache_put(
        conn,
        plugin_ref,
        &NewCache {
            cache_key: key,
            kind,
            status: "ok",
            body: Some(body),
            fetched_at: now,
            refresh_after: now + REFRESH_MS,
            expires_at: now + RETAIN_MS,
        },
    )
}

/// 상세 404 저장 — 1일 뒤 다시 확인한다
pub fn write_not_found(
    conn: &Connection,
    plugin_ref: i64,
    key: &str,
    kind: &str,
    now: i64,
) -> rusqlite::Result<usize> {
    cache_put(
        conn,
        plugin_ref,
        &NewCache {
            cache_key: key,
            kind,
            status: "not_found",
            body: None,
            fetched_at: now,
            refresh_after: now + NOT_FOUND_REFRESH_MS,
            expires_at: now + RETAIN_MS,
        },
    )
}

/// 키 범위 안의 어느 언어든 만료 전 캐시 한 행 (상세 `d1:…`·시즌 `n1:…`) `(키, 행)` — 보수 패스가 쓴다 (`[lo, hi)` 키 범위, PK 범위 SEARCH)
pub fn any_language(
    conn: &Connection,
    plugin_ref: i64,
    range: &(String, String),
    now: i64,
) -> rusqlite::Result<Option<(String, CacheRow)>> {
    let key: Option<String> = conn
        .prepare_cached(
            "SELECT cache_key FROM tmdb_cache WHERE plugin_ref = ?1 AND cache_key >= ?2 AND cache_key < ?3
               AND expires_at > ?4 ORDER BY cache_key LIMIT 1",
        )?
        .query_row(rusqlite::params![plugin_ref, range.0, range.1, now], |r| r.get(0))
        .optional()?;
    match key {
        Some(k) => Ok(cache_get(conn, plugin_ref, &k)?.map(|row| (k, row))),
        None => Ok(None),
    }
}
