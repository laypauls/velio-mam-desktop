//! 보강(enrichment) provider 노드 작업(`plugin_enrich_tasks`, V39) 질의 — touch·시드·가져오기·완료·재시도·정리·집계
//! (SQL 은 이 파일에만 둔다). 자산 단위 `plugin_tasks` 의 노드판이다 — 대상은 구성 플러그인의 1단 노드(`key_path`)다.
//!
//! 질의 형태가 계약이다(`tests/enrich_eqp.rs` 가 EXPLAIN QUERY PLAN 으로 인덱스 사용·전체 훑기 없음을 확인).
//! 쓰기 함수 중 구성 기록과 같은 트랜잭션에 들어가야 하는 것(`touch_*`·`complete`·`retry_later`·`fail`·`close_done`)은
//! `&Transaction` 을 받는다 — 커밋·롤백은 호출자 몫이다. 삭제·정리·조회는 `&Connection` 이다.
//!
//! 역전 방지(`plugin_tasks` 와 같은 규칙): `target_revision` 은 touch 로만 오르고 `done_revision` 은 `MAX` 로만 오른다.
//! 상태는 `target_revision > done_revision` 이면 `pending`, 아니면 `done` 이다(실패 행은 touch 가 와야 되살아난다).
//! 검색 색인 대상이 아니다 — revision·`search_outbox` 를 쓰지 않는다. `plugin_ref`·`provider_ref` 는 DB 로컬 정수다.

use rusqlite::{Connection, Transaction, params};

/// touch 우선순위 (낮을수록 먼저). 명세 §3.2 표
pub mod priority {
    /// 사용자 "고정 해제"
    pub const RESET_LINK: i64 = 10;
    /// 캐시 도착(노드 대기자)
    pub const CACHE_ARRIVED: i64 = 20;
    /// 1단 노드 생성·제목 변경
    pub const NODE_CHANGED: i64 = 30;
    /// 2단 시즌 attrs 가 새로 생김·바뀜
    pub const SEASON_ATTRS: i64 = 40;
    /// 동의 허용·시드·REPROCESS·전체 실행
    pub const BULK: i64 = 60;
}

/// 시드·housekeeping 한 배치 크기 제안값
pub const SEED_BATCH: i64 = 5_000;
pub const HOUSEKEEPING_BATCH: i64 = 500;
/// `last_error` 최대 글자 수 (CHECK 와 같다) — 넘으면 잘라 쓴다
pub const MAX_ERROR_CHARS: usize = 32;

/// 보강 provider (E)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Enricher {
    pub plugin_ref: i64,
    pub provider_ref: i64,
}

/// 대상 구성의 1단 노드 (`key_path` = 1단 노드의 key)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodeKey<'a> {
    pub plugin_ref: i64,
    pub provider_ref: i64,
    pub key_path: &'a str,
}

mod sql;
mod touch_task;
pub use sql::*;
pub use touch_task::touch_tasks;

/// V39 작업 표가 있는가 — V38 이하 스키마의 복원 DB(마이그레이션 전)에는 없다
pub fn tables_exist(conn: &Connection) -> rusqlite::Result<bool> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'plugin_enrich_tasks'",
        [],
        |r| r.get(0),
    )?;
    Ok(n == 1)
}

/// 노드 하나를 touch 한다 (켜진 보강자마다 한 번씩 부른다). 새 `target_revision`
pub fn touch_node(
    tx: &Transaction<'_>,
    enricher: Enricher,
    node: NodeKey<'_>,
    priority: i64,
    now: i64,
) -> rusqlite::Result<i64> {
    tx.prepare_cached(TOUCH_SQL)?.query_row(
        params![
            enricher.plugin_ref,
            enricher.provider_ref,
            node.plugin_ref,
            node.provider_ref,
            node.key_path,
            priority,
            now
        ],
        |r| r.get(0),
    )
}

/// 전체 touch 한 배치 결과
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TouchPage {
    /// 이 배치가 실제로 touch 한 행 수 (`force` 가 아니면 `failed` 는 제외)
    pub touched: usize,
    /// 이 배치가 훑은 마지막 `task_id` — 다음 배치의 `after` (훑은 행이 없으면 `None` = 끝)
    pub last: Option<i64>,
}

/// 보강 플러그인(E)의 모든 작업을 `task_id` 키셋으로 `limit` 개씩 touch 한다 — 호출자가 `last` 를 `after` 로 넘기며
/// 배치마다 트랜잭션을 나눠 `last == None` 이 될 때까지 반복한다. `force` 면 `failed` 도 `pending` 으로(시도 횟수 초기화).
pub fn touch_all_batch(
    tx: &Transaction<'_>,
    plugin_ref: i64,
    after: i64,
    limit: i64,
    priority: i64,
    now: i64,
    force: bool,
) -> rusqlite::Result<TouchPage> {
    let last = tx
        .prepare_cached(TOUCH_ALL_PAGE_SQL)?
        .query_map(params![plugin_ref, after, limit], |r| r.get::<_, i64>(0))?
        .try_fold(None, |_, id| id.map(Some))?;
    let Some(last_id) = last else {
        return Ok(TouchPage::default());
    };
    let touched = tx
        .prepare_cached(TOUCH_ALL_SQL)?
        .execute(params![plugin_ref, after, last_id, priority, now, force])?;
    Ok(TouchPage { touched, last })
}

/// 1단 노드의 `(node_id, 제목)` — 없으면 `None` (노드는 비면 지워진다)
pub fn node_of(
    conn: &Connection,
    node: NodeKey<'_>,
) -> rusqlite::Result<Option<(i64, String)>> {
    use rusqlite::OptionalExtension;
    conn.prepare_cached(NODE_SQL)?
        .query_row(
            params![node.plugin_ref, node.provider_ref, node.key_path],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
}

/// 시드 1단계 — 대상 구성의 1단 노드 key 를 `after` 다음부터 `limit` 개 (정렬됨, `limit` 보다 적게 오면 끝)
pub fn seed_keys_page(
    conn: &Connection,
    node_plugin_ref: i64,
    node_provider_ref: i64,
    after: &str,
    limit: i64,
) -> rusqlite::Result<Vec<String>> {
    let mut stmt = conn.prepare_cached(SEED_KEYS_SQL)?;
    stmt.query_map(
        params![node_plugin_ref, node_provider_ref, after, limit],
        |r| r.get(0),
    )?
    .collect()
}

/// 시드 2단계 — 없는 작업만 넣는다 (`ON CONFLICT DO NOTHING`). 새로 들어간 행 수
pub fn seed_insert(
    tx: &Transaction<'_>,
    enricher: Enricher,
    node_plugin_ref: i64,
    node_provider_ref: i64,
    keys: &[String],
    priority: i64,
    now: i64,
) -> rusqlite::Result<usize> {
    let mut stmt = tx.prepare_cached(SEED_INSERT_SQL)?;
    let mut inserted = 0;
    for key in keys {
        inserted += stmt.execute(params![
            enricher.plugin_ref,
            enricher.provider_ref,
            node_plugin_ref,
            node_provider_ref,
            key,
            priority,
            now
        ])?;
    }
    Ok(inserted)
}

/// 대기 작업 한 행 (디스패처 입력)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnrichTask {
    pub task_id: i64,
    /// 보강 provider (E 의 `provider_ref`)
    pub provider_ref: i64,
    pub node_plugin_ref: i64,
    pub node_provider_ref: i64,
    /// 1단 노드 key
    pub key_path: String,
    pub target_revision: i64,
    pub attempts: i64,
    /// 마지막 결과의 `seasons` (아직 결과가 없으면 `true`)
    pub seasons: bool,
}

fn task_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<EnrichTask> {
    Ok(EnrichTask {
        task_id: r.get(0)?,
        provider_ref: r.get(1)?,
        node_plugin_ref: r.get(2)?,
        node_provider_ref: r.get(3)?,
        key_path: r.get(4)?,
        target_revision: r.get(5)?,
        attempts: r.get(6)?,
        seasons: r.get::<_, i64>(7)? != 0,
    })
}

/// E 의 대기 작업을 `ORDER BY priority, task_id` 로 최대 `limit` 개 (부분 인덱스 SEARCH)
pub fn fetch_pending(
    conn: &Connection,
    plugin_ref: i64,
    limit: i64,
) -> rusqlite::Result<Vec<EnrichTask>> {
    let mut stmt = conn.prepare_cached(FETCH_PENDING_SQL)?;
    stmt.query_map(params![plugin_ref, limit], task_row)?.collect()
}

/// [`fetch_pending`] 의 provider 하나 판 — 디스패치할 수 없는 provider(제거·비활성)의 작업이 앞을 막지 않게 provider 로 거른다
pub fn fetch_pending_for_provider(
    conn: &Connection,
    plugin_ref: i64,
    provider_ref: i64,
    limit: i64,
) -> rusqlite::Result<Vec<EnrichTask>> {
    let mut stmt = conn.prepare_cached(FETCH_PENDING_PROVIDER_SQL)?;
    stmt.query_map(params![plugin_ref, provider_ref, limit], task_row)?
        .collect()
}

/// 작업을 완료로 기록한다 — `done_revision = MAX(현재, processed_rev)`, `target_revision` 이 더 크면(호출 중 touch) `pending` 으로 남는다.
/// `seasons` = 이 결과의 시즌 조회 여부. 행이 없으면(삭제·제거) `false`
pub fn complete(
    tx: &Transaction<'_>,
    task_id: i64,
    processed_rev: i64,
    seasons: bool,
    now: i64,
) -> rusqlite::Result<bool> {
    Ok(tx
        .prepare_cached(COMPLETE_SQL)?
        .execute(params![task_id, processed_rev, seasons, now])?
        > 0)
}

/// 일 없이 닫는다 (대상 노드가 없을 때 `reason = "node_gone"`). 완료와 같은 역전 방지. 행이 없으면 `false`
pub fn close_done(
    tx: &Transaction<'_>,
    task_id: i64,
    processed_rev: i64,
    reason: &str,
    now: i64,
) -> rusqlite::Result<bool> {
    Ok(tx.prepare_cached(CLOSE_DONE_SQL)?.execute(params![
        task_id,
        processed_rev,
        clip(reason),
        now
    ])? > 0)
}

/// 일시 오류 — 시도 횟수만 올리고 `pending` 으로 둔다. 새 시도 횟수 (행이 없으면 `None`)
pub fn retry_later(tx: &Transaction<'_>, task_id: i64, now: i64) -> rusqlite::Result<Option<i64>> {
    use rusqlite::OptionalExtension;
    tx.prepare_cached(RETRY_LATER_SQL)?
        .query_row(params![task_id, now], |r| r.get(0))
        .optional()
}

/// 영구 실패 — `failed` 로 두고 오류 코드(≤ 32자, 넘으면 자른다)를 남긴다. touch 또는 `touch_all_batch(force)` 가 있어야 다시 대기한다
pub fn fail(tx: &Transaction<'_>, task_id: i64, code: &str, now: i64) -> rusqlite::Result<bool> {
    Ok(tx
        .prepare_cached(FAIL_SQL)?
        .execute(params![task_id, clip(code), now])?
        > 0)
}

fn clip(s: &str) -> String {
    s.chars().take(MAX_ERROR_CHARS).collect()
}

/// 보강 플러그인(E)의 작업을 최대 `limit` 개 지운다 (제거). 지운 행 수 — 0 이면 끝
pub fn delete_by_plugin(
    conn: &Connection,
    plugin_ref: i64,
    limit: usize,
) -> rusqlite::Result<usize> {
    conn.prepare_cached(DELETE_BY_PLUGIN_SQL)?
        .execute(params![plugin_ref, to_limit(limit)])
}

/// 대상 구성 플러그인의 작업을 최대 `limit` 개 지운다 (구성 플러그인 제거). 지운 행 수 — 0 이면 끝
pub fn delete_by_node_plugin(
    conn: &Connection,
    node_plugin_ref: i64,
    limit: usize,
) -> rusqlite::Result<usize> {
    conn.prepare_cached(DELETE_BY_NODE_PLUGIN_SQL)?
        .execute(params![node_plugin_ref, to_limit(limit)])
}

fn to_limit(limit: usize) -> i64 {
    i64::try_from(limit).unwrap_or(i64::MAX)
}

/// housekeeping 한 배치 결과
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HousekeepingPage {
    /// 지운 행 수
    pub deleted: usize,
    /// 이 배치가 훑은 마지막 `task_id` — 다음 배치의 `after` (`None` = 끝)
    pub last: Option<i64>,
}

/// 대상 1단 노드가 사라진 `done` 행을 지운다. 표 전체를 훑지 않도록 `task_id` 키셋으로 `limit`(기본 [`HOUSEKEEPING_BATCH`]) 행씩 본다 —
/// 호출자가 `last` 를 `after` 로 넘기며 반복한다. 노드 대기자는 CASCADE
pub fn housekeeping_batch(
    conn: &Connection,
    after: i64,
    limit: i64,
) -> rusqlite::Result<HousekeepingPage> {
    let last = conn
        .prepare_cached(HOUSEKEEPING_PAGE_SQL)?
        .query_map(params![after, limit], |r| r.get::<_, i64>(0))?
        .try_fold(None, |_, id| id.map(Some))?;
    let Some(last_id) = last else {
        return Ok(HousekeepingPage::default());
    };
    let deleted = conn
        .prepare_cached(HOUSEKEEPING_DELETE_SQL)?
        .execute(params![after, last_id])?;
    Ok(HousekeepingPage { deleted, last })
}

/// E 의 상태별 작업 수
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EnrichCounts {
    pub pending: i64,
    pub failed: i64,
    pub total: i64,
}

/// 상태별 수 (모두 `plugin_ref` 접두 SEARCH — 전체 훑기 없음)
pub fn counts(conn: &Connection, plugin_ref: i64) -> rusqlite::Result<EnrichCounts> {
    let one = |sql: &str| -> rusqlite::Result<i64> {
        conn.prepare_cached(sql)?
            .query_row([plugin_ref], |r| r.get(0))
    };
    Ok(EnrichCounts {
        pending: one(PENDING_COUNT_SQL)?,
        failed: one(FAILED_COUNT_SQL)?,
        total: one(TOTAL_COUNT_SQL)?,
    })
}
