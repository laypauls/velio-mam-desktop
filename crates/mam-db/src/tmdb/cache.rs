//! `tmdb_cache` — 축소 응답 캐시 (파생 데이터). 키 형식은 코어(`mam_core::tmdb::query`)가 정한다.

use rusqlite::{Connection, OptionalExtension, params};

pub const GET_SQL: &str =
    "SELECT kind, status, body, poster_image_id, fetched_at, refresh_after, expires_at
       FROM tmdb_cache WHERE plugin_ref = ?1 AND cache_key = ?2";
/// 같은 키를 다시 쓰면 포스터 id 는 tv·movie 에서만 유지한다 (검색 캐시는 포스터가 없다)
pub const PUT_SQL: &str = "INSERT INTO tmdb_cache
       (plugin_ref, cache_key, kind, status, body, fetched_at, refresh_after, expires_at)
       VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
     ON CONFLICT (plugin_ref, cache_key) DO UPDATE SET
       kind = excluded.kind, status = excluded.status, body = excluded.body,
       fetched_at = excluded.fetched_at, refresh_after = excluded.refresh_after, expires_at = excluded.expires_at,
       poster_image_id = CASE WHEN excluded.kind IN ('tv', 'movie') THEN tmdb_cache.poster_image_id END";
pub const SET_POSTER_SQL: &str = "UPDATE tmdb_cache SET poster_image_id = ?3
       WHERE plugin_ref = ?1 AND cache_key = ?2 AND kind IN ('tv', 'movie')";
pub const EXPIRED_SQL: &str = "SELECT plugin_ref, cache_key, poster_image_id FROM tmdb_cache
       WHERE expires_at <= ?1 LIMIT ?2";
pub const DELETE_SQL: &str = "DELETE FROM tmdb_cache WHERE plugin_ref = ?1 AND cache_key = ?2";
pub const POSTER_REFCOUNT_SQL: &str =
    "SELECT COUNT(*) FROM tmdb_cache WHERE plugin_ref = ?1 AND poster_image_id = ?2";

/// 캐시 한 행
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheRow {
    pub kind: String,
    /// `ok` | `not_found`
    pub status: String,
    pub body: Option<String>,
    pub poster_image_id: Option<String>,
    pub fetched_at: i64,
    pub refresh_after: i64,
    pub expires_at: i64,
}

/// 쓸 캐시 항목 (`status='ok'` ⇔ `body` 있음 — CHECK 가 어긋난 값을 거부한다)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewCache<'a> {
    pub cache_key: &'a str,
    /// `search` | `tv` | `movie` | `season`
    pub kind: &'a str,
    /// `ok` | `not_found`
    pub status: &'a str,
    pub body: Option<&'a str>,
    pub fetched_at: i64,
    pub refresh_after: i64,
    pub expires_at: i64,
}

/// 만료된 행 (`LIMIT` 배치 — 호출자가 포스터 참조를 확인하고 지운다)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpiredCache {
    pub plugin_ref: i64,
    pub cache_key: String,
    pub poster_image_id: Option<String>,
}

pub fn cache_get(
    conn: &Connection,
    plugin_ref: i64,
    cache_key: &str,
) -> rusqlite::Result<Option<CacheRow>> {
    conn.prepare_cached(GET_SQL)?
        .query_row(params![plugin_ref, cache_key], |r| {
            Ok(CacheRow {
                kind: r.get(0)?,
                status: r.get(1)?,
                body: r.get(2)?,
                poster_image_id: r.get(3)?,
                fetched_at: r.get(4)?,
                refresh_after: r.get(5)?,
                expires_at: r.get(6)?,
            })
        })
        .optional()
}

/// 캐시를 쓴다 (있으면 갱신). 쓴 행 수(항상 1)
pub fn cache_put(conn: &Connection, plugin_ref: i64, c: &NewCache<'_>) -> rusqlite::Result<usize> {
    conn.prepare_cached(PUT_SQL)?.execute(params![
        plugin_ref,
        c.cache_key,
        c.kind,
        c.status,
        c.body,
        c.fetched_at,
        c.refresh_after,
        c.expires_at
    ])
}

/// 포스터 이미지 id 를 기록한다 (tv·movie 행만). 대상 행이 없으면 0
pub fn cache_set_poster(
    conn: &Connection,
    plugin_ref: i64,
    cache_key: &str,
    image_id: Option<&str>,
) -> rusqlite::Result<usize> {
    conn.prepare_cached(SET_POSTER_SQL)?
        .execute(params![plugin_ref, cache_key, image_id])
}

/// `expires_at <= now` 인 행 (모든 플러그인 — 제거 `keep_data` 된 플러그인도)
pub fn cache_expired(
    conn: &Connection,
    now: i64,
    limit: usize,
) -> rusqlite::Result<Vec<ExpiredCache>> {
    let limit = super::to_limit(limit);
    let mut stmt = conn.prepare_cached(EXPIRED_SQL)?;
    stmt.query_map(params![now, limit], |r| {
        Ok(ExpiredCache {
            plugin_ref: r.get(0)?,
            cache_key: r.get(1)?,
            poster_image_id: r.get(2)?,
        })
    })?
    .collect()
}

pub fn cache_delete(
    conn: &Connection,
    plugin_ref: i64,
    cache_key: &str,
) -> rusqlite::Result<usize> {
    conn.prepare_cached(DELETE_SQL)?
        .execute(params![plugin_ref, cache_key])
}

/// 이 이미지를 아직 참조하는 캐시 행 수 (0 이면 이미지를 지워도 된다)
pub fn poster_refcount(
    conn: &Connection,
    plugin_ref: i64,
    image_id: &str,
) -> rusqlite::Result<i64> {
    conn.prepare_cached(POSTER_REFCOUNT_SQL)?
        .query_row(params![plugin_ref, image_id], |r| r.get(0))
}
