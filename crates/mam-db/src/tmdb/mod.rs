//! TMDB 메타 표 (V38) 접근 — 응답 캐시·연결·시즌/회차 번호·요청·대기 자산.
//!
//! 규칙: 응답 캐시·요청·대기·이미지는 **파생 데이터**(지워도 다시 받는다)이고 연결(사용자 고정 포함)과 시즌/회차 번호는
//! 원천 데이터다. 검색 색인 대상이 아니다 — revision·`search_outbox` 를 쓰지 않는다(TMDB 약관: ML·AI 입력 금지).
//! 이 모듈은 AI·검색 경로에서 읽지 않는다. `plugin_ref`·`provider_ref` 는 DB 로컬 정수이며 호출자(코어)가 레지스트리에서
//! 얻어 넘긴다. 시각은 항상 인자(`now`, ms)로 받는다 — 시계를 읽지 않는다. 질의 형태가 계약이다(`tests/tmdb_eqp.rs` 가
//! EXPLAIN QUERY PLAN 으로 확인 — `SCAN tmdb_*`·`USE TEMP B-TREE` 금지).

use rusqlite::{Connection, params};

pub mod cache;
pub mod links;
pub mod merge;
pub mod node_waiters;
pub mod refs;
pub mod requests;
pub mod split;
pub mod waiters;

/// 한 번에 지우는 최대 행 수 (정리·철회·제거 배치)
pub const BATCH: usize = 500;

/// 요청 재시도 상한 — 이 횟수째 실패하면 `failed` (§5.6)
pub const MAX_ATTEMPTS: i64 = 5;

/// 문자열 열 값과 1:1 인 열거형 (CHECK 제약과 같은 집합)
macro_rules! str_enum {
    ($(#[$m:meta])* $name:ident { $($var:ident = $s:literal),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name { $($var),+ }
        impl $name {
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$var => $s),+ }
            }
            pub fn parse(s: &str) -> Option<Self> {
                match s { $($s => Some(Self::$var),)+ _ => None }
            }
        }
    };
}
pub(crate) use str_enum;

str_enum!(
    /// 작품 종류 (`tv`·`movie`)
    MediaType { Tv = "tv", Movie = "movie" }
);

/// TMDB 표 일곱 개 — 삭제 배치 질의 (`?1` = plugin_ref, `?2` = 배치 크기). 서로 FK 가 없어 순서는 자유다
/// (`tmdb_node_waiters` 의 `task_id` FK 는 작업 표를 부모로 둘 뿐이다). 앞 네 개(캐시·요청·대기자 둘)가 철회 대상이다 ([`revoke_batch`]).
pub const DELETE_SQLS: [&str; 7] = [
    "DELETE FROM tmdb_cache WHERE (plugin_ref, cache_key) IN
       (SELECT plugin_ref, cache_key FROM tmdb_cache WHERE plugin_ref = ?1 LIMIT ?2)",
    "DELETE FROM tmdb_requests WHERE (plugin_ref, request_key) IN
       (SELECT plugin_ref, request_key FROM tmdb_requests WHERE plugin_ref = ?1 LIMIT ?2)",
    "DELETE FROM tmdb_waiters WHERE (plugin_ref, request_key, asset_id) IN
       (SELECT plugin_ref, request_key, asset_id FROM tmdb_waiters WHERE plugin_ref = ?1 LIMIT ?2)",
    "DELETE FROM tmdb_node_waiters WHERE (plugin_ref, request_key, task_id) IN
       (SELECT plugin_ref, request_key, task_id FROM tmdb_node_waiters WHERE plugin_ref = ?1 LIMIT ?2)",
    "DELETE FROM tmdb_links WHERE (plugin_ref, provider_ref, key_path) IN
       (SELECT plugin_ref, provider_ref, key_path FROM tmdb_links WHERE plugin_ref = ?1 LIMIT ?2)",
    "DELETE FROM tmdb_season_refs WHERE (plugin_ref, provider_ref, key_path) IN
       (SELECT plugin_ref, provider_ref, key_path FROM tmdb_season_refs WHERE plugin_ref = ?1 LIMIT ?2)",
    "DELETE FROM tmdb_episode_refs WHERE (plugin_ref, provider_ref, asset_id) IN
       (SELECT plugin_ref, provider_ref, asset_id FROM tmdb_episode_refs WHERE plugin_ref = ?1 LIMIT ?2)",
];

/// 데이터 존재 확인 질의 (플러그인당 표마다 — 각각 첫 행에서 멈춘다)
pub const HAS_SQLS: [&str; 7] = [
    "SELECT 1 FROM tmdb_cache WHERE plugin_ref = ?1 LIMIT 1",
    "SELECT 1 FROM tmdb_requests WHERE plugin_ref = ?1 LIMIT 1",
    "SELECT 1 FROM tmdb_waiters WHERE plugin_ref = ?1 LIMIT 1",
    "SELECT 1 FROM tmdb_node_waiters WHERE plugin_ref = ?1 LIMIT 1",
    "SELECT 1 FROM tmdb_links WHERE plugin_ref = ?1 LIMIT 1",
    "SELECT 1 FROM tmdb_season_refs WHERE plugin_ref = ?1 LIMIT 1",
    "SELECT 1 FROM tmdb_episode_refs WHERE plugin_ref = ?1 LIMIT 1",
];

/// 철회 삭제 질의 (§6.3) — 자동 연결만 지운다(사용자 고정·시즌/회차 번호는 유지). `?1` plugin_ref, `?2` 배치 크기.
/// 이 문장은 **레거시**(구성 `ref` 가 쓴, 작성자 NULL) 연결만 지운다 — 보강 플러그인이 쓴 연결은 작성자 기준 [`REVOKE_WRITER_LINKS_SQL`] 이 지운다
pub const REVOKE_LINKS_SQL: &str =
    "DELETE FROM tmdb_links WHERE (plugin_ref, provider_ref, key_path) IN
       (SELECT plugin_ref, provider_ref, key_path FROM tmdb_links
          WHERE plugin_ref = ?1 AND origin = 'auto' AND enrich_plugin_ref IS NULL LIMIT ?2)";
/// 보강 플러그인(E) 철회·제거 삭제 질의 — **작성자가 E 인** 자동 연결만 (어느 구성 플러그인의 노드든). 사용자 고정·레거시·다른 보강자의 연결은 유지.
/// `?1` = E 의 plugin_ref, `?2` 배치 크기
pub const REVOKE_WRITER_LINKS_SQL: &str = "DELETE FROM tmdb_links WHERE (plugin_ref, provider_ref, key_path) IN
       (SELECT plugin_ref, provider_ref, key_path FROM tmdb_links WHERE enrich_plugin_ref = ?1 AND origin = 'auto' LIMIT ?2)";
/// TMDB 원천 이미지 행 삭제 — 지운 `image_id` 를 돌려받아 호출자가 커밋 뒤 파일을 지운다
pub const DELETE_TMDB_IMAGES_SQL: &str = "DELETE FROM plugin_images WHERE (plugin_ref, image_id) IN
       (SELECT plugin_ref, image_id FROM plugin_images WHERE plugin_ref = ?1 AND source = 'tmdb' LIMIT ?2)
     RETURNING image_id";

/// V38 표 여섯 개와 V39 `tmdb_node_waiters` 가 모두 있는가 — V38 이하 스키마의 복원 DB(마이그레이션 전)에는 없다
/// (삭제·존재 확인 질의가 일곱 표를 한꺼번에 다루므로 하나라도 없으면 건너뛴다)
pub fn tables_exist(conn: &Connection) -> rusqlite::Result<bool> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN
           ('tmdb_cache', 'tmdb_links', 'tmdb_season_refs', 'tmdb_episode_refs', 'tmdb_requests', 'tmdb_waiters',
            'tmdb_node_waiters')",
        [],
        |r| r.get(0),
    )?;
    Ok(n == 7)
}

/// 열 값이 알려진 집합 밖일 때의 변환 오류 (CHECK 가 막아 정상 DB 에서는 나오지 않는다)
pub(crate) fn bad(col: usize, v: String) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(col, rusqlite::types::Type::Text, v.into())
}

/// 선택적 문자열 열 → 열거형 (`NULL` = `None`)
pub(crate) fn enum_col<T>(
    v: Option<String>,
    col: usize,
    parse: fn(&str) -> Option<T>,
) -> rusqlite::Result<Option<T>> {
    match v {
        None => Ok(None),
        Some(s) => parse(&s).map(Some).ok_or_else(|| bad(col, s)),
    }
}

fn to_limit(limit: usize) -> i64 {
    i64::try_from(limit).unwrap_or(i64::MAX)
}

/// 한 배치의 삭제 결과 — `image_ids` 는 지운 `plugin_images` 행의 id (호출자가 커밋 뒤 파일 삭제)
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DeleteBatch {
    pub rows: usize,
    pub image_ids: Vec<String>,
}

fn delete_tmdb_images(
    conn: &Connection,
    plugin_ref: i64,
    limit: i64,
    out: &mut DeleteBatch,
) -> rusqlite::Result<()> {
    let mut stmt = conn.prepare_cached(DELETE_TMDB_IMAGES_SQL)?;
    let ids = stmt.query_map(params![plugin_ref, limit], |r| r.get::<_, String>(0))?;
    for id in ids {
        out.image_ids.push(id?);
        out.rows += 1;
    }
    Ok(())
}

/// 동의 철회 삭제 한 배치 (§6.3): 캐시·요청·대기(자산·노드)·**자동** 연결(레거시 + 작성자가 이 플러그인인 것)·
/// `plugin_images WHERE source='tmdb'` 를 표마다 최대 `limit` 개.
/// `rows == 0` 이 될 때까지 같은 트랜잭션 또는 배치별 트랜잭션으로 반복한다. 사용자 고정 연결·시즌/회차 번호·작업 행은 지우지 않는다.
pub fn revoke_batch(
    conn: &Connection,
    plugin_ref: i64,
    limit: usize,
) -> rusqlite::Result<DeleteBatch> {
    let limit = to_limit(limit);
    let mut out = DeleteBatch::default();
    for sql in &DELETE_SQLS[..4] {
        out.rows += conn
            .prepare_cached(sql)?
            .execute(params![plugin_ref, limit])?;
    }
    for sql in [REVOKE_LINKS_SQL, REVOKE_WRITER_LINKS_SQL] {
        out.rows += conn
            .prepare_cached(sql)?
            .execute(params![plugin_ref, limit])?;
    }
    delete_tmdb_images(conn, plugin_ref, limit, &mut out)?;
    Ok(out)
}

/// 캐시 비우기 한 배치: 응답 캐시와 TMDB 이미지 행만 지운다 (연결·번호·요청·대기는 유지 — 보수 패스가 다시 받는다).
/// `rows` 는 지운 행 수 합, 0 이면 끝.
pub fn clear_cache_batch(
    conn: &Connection,
    plugin_ref: i64,
    limit: usize,
) -> rusqlite::Result<DeleteBatch> {
    let limit = to_limit(limit);
    let mut out = DeleteBatch::default();
    out.rows += conn
        .prepare_cached(DELETE_SQLS[0])?
        .execute(params![plugin_ref, limit])?;
    delete_tmdb_images(conn, plugin_ref, limit, &mut out)?;
    Ok(out)
}

/// 제거(`keep_data=false`) 삭제 한 배치 — TMDB 표 일곱 개 + 작성자가 이 플러그인인 자동 연결(다른 구성 플러그인의 노드 포함)
/// (이미지 행은 `plugin_data` 의 이미지 경로가, 보강 작업 행은 `enrich_tasks` 삭제가 지운다).
pub fn delete_all_batch(
    conn: &Connection,
    plugin_ref: i64,
    limit: usize,
) -> rusqlite::Result<usize> {
    let limit = to_limit(limit);
    let mut total = 0;
    for sql in DELETE_SQLS.iter().chain([&REVOKE_WRITER_LINKS_SQL]) {
        total += conn
            .prepare_cached(sql)?
            .execute(params![plugin_ref, limit])?;
    }
    Ok(total)
}

/// 상태 집계(§8.3) — 캐시 항목 수와 TMDB 이미지 수·바이트
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct CacheCounts {
    pub entries: i64,
    pub images: i64,
    pub image_bytes: i64,
}

pub fn cache_counts(conn: &Connection, plugin_ref: i64) -> rusqlite::Result<CacheCounts> {
    let entries = conn
        .prepare_cached("SELECT COUNT(*) FROM tmdb_cache WHERE plugin_ref = ?1")?
        .query_row([plugin_ref], |r| r.get(0))?;
    let (images, image_bytes) = conn
        .prepare_cached(
            "SELECT COUNT(*), COALESCE(SUM(bytes), 0) FROM plugin_images WHERE plugin_ref = ?1 AND source = 'tmdb'",
        )?
        .query_row([plugin_ref], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(CacheCounts {
        entries,
        images,
        image_bytes,
    })
}

/// 백업 사본에서 지우는 표 (Q5 — TMDB 약관 6개월 한도: 백업은 캐시보다 오래 남을 수 있다). 연결·시즌/회차 번호는 원천이라 유지한다
const SCRUB_TABLES: [&str; 4] = [
    "tmdb_cache",
    "tmdb_requests",
    "tmdb_waiters",
    "tmdb_node_waiters",
];

/// **백업 사본(`.partial`)** 에서 TMDB 파생 데이터를 지운다: `tmdb_cache`·`tmdb_requests`·`tmdb_waiters`·`tmdb_node_waiters`·
/// `plugin_images WHERE source='tmdb'`. `secure_delete` 로 지운 내용을 페이지에서 0 으로 덮고, 저널을 `DELETE` 로 바꿔
/// 파일 하나만 남긴다(`-wal` 이 남은 채 rename 하면 지운 내용이 되살아나거나 유실된다). 표가 없는 구 스키마 사본은 건너뛴다.
/// **라이브 DB 에 호출하지 말 것.** 지운 행 수를 돌려준다.
pub fn scrub_backup_copy(path: &std::path::Path) -> rusqlite::Result<usize> {
    let conn = Connection::open(path)?;
    // 파생 표만 지운다 — 부모 표(`plugins`)가 없는 비정상 사본에서도 FK 검사 때문에 실패하지 않게 한다(자식 행 삭제는 FK 가 필요 없다)
    conn.pragma_update(None, "foreign_keys", false)?;
    conn.pragma_update(None, "secure_delete", true)?;
    conn.pragma_update_and_check(None, "journal_mode", "DELETE", |r| r.get::<_, String>(0))?;
    let has = |name: &str| -> rusqlite::Result<bool> {
        conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [name],
            |r| r.get::<_, i64>(0).map(|n| n > 0),
        )
    };
    let mut removed = 0;
    conn.execute_batch("BEGIN IMMEDIATE")?;
    for table in SCRUB_TABLES {
        if has(table)? {
            removed += conn.execute(&format!("DELETE FROM {table}"), [])?;
        }
    }
    if has("plugin_images")? {
        removed += conn.execute("DELETE FROM plugin_images WHERE source = 'tmdb'", [])?;
    }
    conn.execute_batch("COMMIT")?;
    conn.close().map_err(|(_, e)| e)?;
    Ok(removed)
}
