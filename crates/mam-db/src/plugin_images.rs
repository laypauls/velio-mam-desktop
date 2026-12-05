//! 플러그인 이미지 원천 정보 (`plugin_images`, V36) — 파일(`plugin-data/<plugin_id>/images/<image_id>.webp`)은 파생 데이터이고
//! 이 표의 행이 권위다. 검색 색인 대상이 아니다(revision·`search_outbox` 미사용).
//!
//! `plugin_ref` 는 DB 로컬 정수 — 호출자(코어)가 레지스트리에서 얻어 넘기며 IPC·URL·파일 경로에는 `plugin_id` 만 쓴다.
//! 읽기 경로는 [`crate::plugin_registry::lookup`] 만 쓰고 행을 만들지 않는다(쓰기 경로만 `ensure`). 질의 형태가 계약이다
//! (`tests/plugin_images.rs` 가 EXPLAIN QUERY PLAN 으로 확인 — `SCAN` 금지). 파일 IO·용량 정책은 코어의 몫이다.

use rusqlite::{Connection, OptionalExtension, params};

/// 사용 시각 갱신 단위(ms) — 마지막 사용이 이보다 가까우면 다시 쓰지 않는다 (반복 표시가 행을 다시 쓰지 않게)
pub const TOUCH_GRANULARITY_MS: i64 = 3_600_000;

/// 프로토콜 응답용 — `plugin_id` + `image_id` 로 저장 크기를 찾는다 (행 없음 = 서빙 거부)
pub const SERVE_SQL: &str =
    "SELECT i.bytes FROM plugin_images i JOIN plugins p ON p.plugin_ref = i.plugin_ref
       WHERE p.plugin_id = ?1 AND i.image_id = ?2";
pub const FIND_BY_SOURCE_SQL: &str =
    "SELECT image_id, source, source_ref, bytes, width, height, fetched_at, last_used_at
       FROM plugin_images WHERE plugin_ref = ?1 AND source = ?2 AND source_ref = ?3";
pub const FIND_BY_ID_SQL: &str =
    "SELECT image_id, source, source_ref, bytes, width, height, fetched_at, last_used_at
       FROM plugin_images WHERE plugin_ref = ?1 AND image_id = ?2";
pub const USAGE_SQL: &str =
    "SELECT COALESCE(SUM(bytes), 0), COUNT(*) FROM plugin_images WHERE plugin_ref = ?1";
pub const LRU_VICTIMS_SQL: &str = "SELECT image_id, bytes FROM plugin_images
       WHERE plugin_ref = ?1 AND image_id <> ?2 ORDER BY last_used_at, image_id LIMIT ?3";
/// `?1` plugin_id, `?2` image_id, `?3` now(ms), `?4` 갱신 단위(ms)
pub const TOUCH_SQL: &str = "UPDATE plugin_images SET last_used_at = ?3
       WHERE plugin_ref = (SELECT plugin_ref FROM plugins WHERE plugin_id = ?1)
         AND image_id = ?2 AND last_used_at < ?3 - ?4";
pub const HAS_IMAGES_SQL: &str = "SELECT 1 FROM plugin_images WHERE plugin_ref = ?1 LIMIT 1";
/// `?1` plugin_ref, `?2` 배치 크기
pub const DELETE_IMAGES_SQL: &str = "DELETE FROM plugin_images WHERE (plugin_ref, image_id) IN
       (SELECT plugin_ref, image_id FROM plugin_images WHERE plugin_ref = ?1 LIMIT ?2)";
pub const LIST_IDS_SQL: &str = "SELECT image_id FROM plugin_images WHERE plugin_ref = ?1";
pub const INSERT_SQL: &str = "INSERT INTO plugin_images
       (plugin_ref, image_id, source, source_ref, bytes, width, height, fetched_at, last_used_at)
       VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)";
pub const DELETE_ONE_SQL: &str =
    "DELETE FROM plugin_images WHERE plugin_ref = ?1 AND image_id = ?2";

/// 이미지 한 행
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageRow {
    pub image_id: String,
    pub source: String,
    pub source_ref: String,
    pub bytes: u64,
    pub width: u32,
    pub height: u32,
    pub fetched_at: i64,
    pub last_used_at: i64,
}

/// 삽입할 이미지 (`last_used_at` 은 `fetched_at` 으로 시작한다)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewImage<'a> {
    pub image_id: &'a str,
    pub source: &'a str,
    pub source_ref: &'a str,
    pub bytes: u64,
    pub width: u32,
    pub height: u32,
    pub fetched_at: i64,
}

fn to_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ImageRow> {
    Ok(ImageRow {
        image_id: r.get(0)?,
        source: r.get(1)?,
        source_ref: r.get(2)?,
        bytes: u64::try_from(r.get::<_, i64>(3)?).unwrap_or(0),
        width: u32::try_from(r.get::<_, i64>(4)?).unwrap_or(0),
        height: u32::try_from(r.get::<_, i64>(5)?).unwrap_or(0),
        fetched_at: r.get(6)?,
        last_used_at: r.get(7)?,
    })
}

fn to_i64(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

/// `plugin_images` 가 있는가 — V36 이전 스키마의 복원 DB(마이그레이션 전)에는 없다
pub fn images_table_exists(conn: &Connection) -> rusqlite::Result<bool> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'plugin_images'",
        [],
        |r| r.get(0),
    )?;
    Ok(n == 1)
}

/// 서빙용 저장 크기 — 행이 없으면 `None` (다른 플러그인의 `image_id` 도 `None`)
pub fn serve_bytes(
    conn: &Connection,
    plugin_id: &str,
    image_id: &str,
) -> rusqlite::Result<Option<u64>> {
    let n: Option<i64> = conn
        .prepare_cached(SERVE_SQL)?
        .query_row(params![plugin_id, image_id], |r| r.get(0))
        .optional()?;
    Ok(n.map(|n| u64::try_from(n).unwrap_or(0)))
}

pub fn find_by_source(
    conn: &Connection,
    plugin_ref: i64,
    source: &str,
    source_ref: &str,
) -> rusqlite::Result<Option<ImageRow>> {
    conn.prepare_cached(FIND_BY_SOURCE_SQL)?
        .query_row(params![plugin_ref, source, source_ref], to_row)
        .optional()
}

pub fn find_by_id(
    conn: &Connection,
    plugin_ref: i64,
    image_id: &str,
) -> rusqlite::Result<Option<ImageRow>> {
    conn.prepare_cached(FIND_BY_ID_SQL)?
        .query_row(params![plugin_ref, image_id], to_row)
        .optional()
}

/// 새 행 삽입 (CHECK·UNIQUE·FK 위반은 오류로 돌려준다)
pub fn insert(conn: &Connection, plugin_ref: i64, img: &NewImage<'_>) -> rusqlite::Result<()> {
    conn.prepare_cached(INSERT_SQL)?.execute(params![
        plugin_ref,
        img.image_id,
        img.source,
        img.source_ref,
        to_i64(img.bytes),
        img.width,
        img.height,
        img.fetched_at,
    ])?;
    Ok(())
}

/// 한 행 삭제 — 지웠으면 `true`
pub fn delete(conn: &Connection, plugin_ref: i64, image_id: &str) -> rusqlite::Result<bool> {
    Ok(conn
        .prepare_cached(DELETE_ONE_SQL)?
        .execute(params![plugin_ref, image_id])?
        > 0)
}

/// `(총 바이트, 파일 수)`
pub fn usage(conn: &Connection, plugin_ref: i64) -> rusqlite::Result<(u64, u32)> {
    let (bytes, count): (i64, i64) = conn
        .prepare_cached(USAGE_SQL)?
        .query_row([plugin_ref], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok((
        u64::try_from(bytes).unwrap_or(0),
        u32::try_from(count).unwrap_or(u32::MAX),
    ))
}

/// 오래 안 쓴 순(`last_used_at`, `image_id`) 희생 후보 `(image_id, bytes)` — `exclude` 는 제외
pub fn lru_victims(
    conn: &Connection,
    plugin_ref: i64,
    exclude: &str,
    limit: usize,
) -> rusqlite::Result<Vec<(String, u64)>> {
    let mut stmt = conn.prepare_cached(LRU_VICTIMS_SQL)?;
    let rows = stmt.query_map(params![plugin_ref, exclude, to_i64(limit as u64)], |r| {
        Ok((
            r.get::<_, String>(0)?,
            u64::try_from(r.get::<_, i64>(1)?).unwrap_or(0),
        ))
    })?;
    rows.collect()
}

/// 사용 시각 갱신 — 마지막 사용이 [`TOUCH_GRANULARITY_MS`] 이상 오래된 행만 쓴다. 갱신한 행 수(0 또는 1)
pub fn touch_batch(
    conn: &Connection,
    plugin_id: &str,
    image_id: &str,
    now_ms: i64,
) -> rusqlite::Result<usize> {
    conn.prepare_cached(TOUCH_SQL)?.execute(params![
        plugin_id,
        image_id,
        now_ms,
        TOUCH_GRANULARITY_MS
    ])
}

/// 플러그인에 이미지 행이 하나라도 있는가
pub fn has_images(conn: &Connection, plugin_ref: i64) -> rusqlite::Result<bool> {
    conn.prepare_cached(HAS_IMAGES_SQL)?.exists([plugin_ref])
}

/// 플러그인의 모든 `image_id` (고아 파일 정리용)
pub fn list_ids(conn: &Connection, plugin_ref: i64) -> rusqlite::Result<Vec<String>> {
    let mut stmt = conn.prepare_cached(LIST_IDS_SQL)?;
    let rows = stmt.query_map([plugin_ref], |r| r.get(0))?;
    rows.collect()
}
