//! `tmdb_season_refs`(2단 노드의 시즌 번호)·`tmdb_episode_refs`(자산의 시즌·회차 번호) — 플러그인이 이름에서 뽑은 값
//! (TMDB 데이터 아님, 원천). 값이 같으면 다시 쓰지 않는다 — 반환값은 바뀐 행 수(0/1).

use rusqlite::{Connection, OptionalExtension, params};

pub const SEASON_UPSERT_SQL: &str = "INSERT INTO tmdb_season_refs (plugin_ref, provider_ref, key_path, season, updated_at)
       VALUES (?1, ?2, ?3, ?4, ?5)
     ON CONFLICT (plugin_ref, provider_ref, key_path) DO UPDATE SET season = excluded.season, updated_at = excluded.updated_at
       WHERE tmdb_season_refs.season IS NOT excluded.season";
pub const SEASON_GET_SQL: &str = "SELECT season FROM tmdb_season_refs
       WHERE plugin_ref = ?1 AND provider_ref = ?2 AND key_path = ?3";
pub const SEASON_DELETE_SQL: &str = "DELETE FROM tmdb_season_refs
       WHERE plugin_ref = ?1 AND provider_ref = ?2 AND key_path = ?3";
/// 시즌 행 한 페이지 (보수 패스) — `(provider_ref, key_path)` 커서
pub const SEASON_PAGE_SQL: &str = "SELECT provider_ref, key_path, season FROM tmdb_season_refs
       WHERE plugin_ref = ?1 AND (provider_ref, key_path) > (?2, ?3)
       ORDER BY provider_ref, key_path LIMIT ?4";
/// 1단 노드 아래 2단 노드들의 시즌 번호 (`?3` = `{부모}{KEY_SEP}`, `?4` = 상한 키 `{부모}` + U+0020 — KEY_SEP(U+001F) 바로 다음 문자, `?5` = 상한 개수) — PK 접두 범위
pub const SEASONS_OF_PARENT_SQL: &str = "SELECT season FROM tmdb_season_refs
       WHERE plugin_ref = ?1 AND provider_ref = ?2 AND key_path > ?3 AND key_path < ?4 LIMIT ?5";
pub const EPISODE_UPSERT_SQL: &str = "INSERT INTO tmdb_episode_refs (plugin_ref, provider_ref, asset_id, season, episode, updated_at)
       VALUES (?1, ?2, ?3, ?4, ?5, ?6)
     ON CONFLICT (plugin_ref, provider_ref, asset_id) DO UPDATE SET
       season = excluded.season, episode = excluded.episode, updated_at = excluded.updated_at
       WHERE (tmdb_episode_refs.season, tmdb_episode_refs.episode) IS NOT (excluded.season, excluded.episode)";
pub const EPISODE_GET_SQL: &str = "SELECT season, episode FROM tmdb_episode_refs
       WHERE plugin_ref = ?1 AND provider_ref = ?2 AND asset_id = ?3";
pub const EPISODE_DELETE_SQL: &str = "DELETE FROM tmdb_episode_refs
       WHERE plugin_ref = ?1 AND provider_ref = ?2 AND asset_id = ?3";

/// 시즌 행 (보수 패스 페이지)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeasonRef {
    pub provider_ref: i64,
    pub key_path: String,
    pub season: i64,
}

pub fn season_ref_upsert(
    conn: &Connection,
    plugin_ref: i64,
    provider_ref: i64,
    key_path: &str,
    season: i64,
    now: i64,
) -> rusqlite::Result<usize> {
    conn.prepare_cached(SEASON_UPSERT_SQL)?.execute(params![
        plugin_ref,
        provider_ref,
        key_path,
        season,
        now
    ])
}

pub fn season_ref_get(
    conn: &Connection,
    plugin_ref: i64,
    provider_ref: i64,
    key_path: &str,
) -> rusqlite::Result<Option<i64>> {
    conn.prepare_cached(SEASON_GET_SQL)?
        .query_row(params![plugin_ref, provider_ref, key_path], |r| r.get(0))
        .optional()
}

/// 1단 노드 `parent_key` 아래 2단 노드들의 시즌 번호 (중복 제거·오름차순, 노드 최대 `limit` 개를 본다)
pub fn season_refs_of_parent(
    conn: &Connection,
    plugin_ref: i64,
    provider_ref: i64,
    parent_key: &str,
    limit: usize,
) -> rusqlite::Result<Vec<i64>> {
    let lo = format!("{parent_key}{}", crate::plugin_struct::KEY_SEP);
    // KEY_SEP 다음 문자 — 자식 key 는 모두 `lo` 로 시작하므로 이 값보다 작다
    let hi = format!("{parent_key}{}", '\u{20}');
    let mut seasons: Vec<i64> = conn
        .prepare_cached(SEASONS_OF_PARENT_SQL)?
        .query_map(
            params![plugin_ref, provider_ref, lo, hi, super::to_limit(limit)],
            |r| r.get(0),
        )?
        .collect::<rusqlite::Result<_>>()?;
    seasons.sort_unstable();
    seasons.dedup();
    Ok(seasons)
}

pub fn season_ref_delete(
    conn: &Connection,
    plugin_ref: i64,
    provider_ref: i64,
    key_path: &str,
) -> rusqlite::Result<usize> {
    conn.prepare_cached(SEASON_DELETE_SQL)?
        .execute(params![plugin_ref, provider_ref, key_path])
}

/// 시즌 행 한 페이지 — `after` = 직전 페이지 마지막 `(provider_ref, key_path)` (처음은 `None`)
pub fn season_refs_page(
    conn: &Connection,
    plugin_ref: i64,
    after: Option<(i64, &str)>,
    limit: usize,
) -> rusqlite::Result<Vec<SeasonRef>> {
    let (p, k) = after.unwrap_or((0, ""));
    let mut stmt = conn.prepare_cached(SEASON_PAGE_SQL)?;
    stmt.query_map(params![plugin_ref, p, k, super::to_limit(limit)], |r| {
        Ok(SeasonRef {
            provider_ref: r.get(0)?,
            key_path: r.get(1)?,
            season: r.get(2)?,
        })
    })?
    .collect()
}

pub fn episode_ref_upsert(
    conn: &Connection,
    plugin_ref: i64,
    provider_ref: i64,
    asset_id: i64,
    season: i64,
    episode: Option<i64>,
    now: i64,
) -> rusqlite::Result<usize> {
    conn.prepare_cached(EPISODE_UPSERT_SQL)?.execute(params![
        plugin_ref,
        provider_ref,
        asset_id,
        season,
        episode,
        now
    ])
}

/// `(시즌, 회차)` — 행 없음 = `None`
pub fn episode_ref_get(
    conn: &Connection,
    plugin_ref: i64,
    provider_ref: i64,
    asset_id: i64,
) -> rusqlite::Result<Option<(i64, Option<i64>)>> {
    conn.prepare_cached(EPISODE_GET_SQL)?
        .query_row(params![plugin_ref, provider_ref, asset_id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()
}

pub fn episode_ref_delete(
    conn: &Connection,
    plugin_ref: i64,
    provider_ref: i64,
    asset_id: i64,
) -> rusqlite::Result<usize> {
    conn.prepare_cached(EPISODE_DELETE_SQL)?
        .execute(params![plugin_ref, provider_ref, asset_id])
}
