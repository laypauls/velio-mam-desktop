//! `tmdb_node_waiters` (V39) — 캐시 미스를 낸 보강 노드 작업 (`tmdb_waiters` 의 노드판). 요청 행이 끝나 지워져도 남는다
//! (요청 FK 없음) — 정착 지연 뒤에 소비한다. 작업 행(`plugin_enrich_tasks`)이 지워지면 함께 지워진다(CASCADE).
//! `plugin_ref` 는 메타 소유자(보강 플러그인 E) — `tmdb_requests` 와 같은 키다.

use rusqlite::{Connection, params};

/// 한 번에 가져오는 대기 작업 수 (요청 키 하나당)
pub const TAKE_BATCH: usize = 1_000;

pub const INSERT_SQL: &str =
    "INSERT INTO tmdb_node_waiters (plugin_ref, request_key, task_id, created_at)
       VALUES (?1, ?2, ?3, ?4)
     ON CONFLICT (plugin_ref, request_key, task_id) DO NOTHING";
/// 요청 키의 대기 작업을 꺼낸다 — 읽기와 삭제가 한 문장이라 호출자의 트랜잭션이 롤백되면 되돌아온다.
/// `?3` = 이 시각 이전에 기록된 것만 (정착 지연 — 더 어린 대기자는 남긴다)
pub const TAKE_SQL: &str =
    "DELETE FROM tmdb_node_waiters WHERE (plugin_ref, request_key, task_id) IN
       (SELECT plugin_ref, request_key, task_id FROM tmdb_node_waiters
          WHERE plugin_ref = ?1 AND request_key = ?2 AND created_at <= ?3 LIMIT ?4)
     RETURNING task_id";
pub const DELETE_KEY_SQL: &str =
    "DELETE FROM tmdb_node_waiters WHERE plugin_ref = ?1 AND request_key = ?2";
/// 오래된 대기자 정리 (`?1` = 이 시각 미만, `?2` = 배치 크기)
pub const DELETE_OLDER_SQL: &str = "DELETE FROM tmdb_node_waiters WHERE (plugin_ref, request_key, task_id) IN
       (SELECT plugin_ref, request_key, task_id FROM tmdb_node_waiters WHERE created_at < ?1 LIMIT ?2)";
/// 요청 키의 대기 작업이 가리키는 노드 표본 — 그룹 전송 범위 판정(§3.5)용
pub const SAMPLE_NODES_SQL: &str = "SELECT t.node_plugin_ref, t.node_provider_ref, t.key_path
       FROM tmdb_node_waiters w JOIN plugin_enrich_tasks t ON t.task_id = w.task_id
       WHERE w.plugin_ref = ?1 AND w.request_key = ?2 LIMIT ?3";

/// 요청 키의 대기 작업 (지우지 않고 읽는다 — 재대기에 성공한 뒤 [`node_waiters_delete`] 로 지운다)
pub const OF_SQL: &str = "SELECT task_id, created_at FROM tmdb_node_waiters
       WHERE plugin_ref = ?1 AND request_key = ?2 LIMIT ?3";
pub const DELETE_ONE_SQL: &str =
    "DELETE FROM tmdb_node_waiters WHERE plugin_ref = ?1 AND request_key = ?2 AND task_id = ?3";
/// 부팅 훑기 — 캐시가 이미 채워졌는데 남은 대기 작업의 요청 키 (`?1` = 이 시각 이전에 기록된 것)
pub const READY_BOOT_SQL: &str =
    "SELECT DISTINCT w.plugin_ref, w.request_key FROM tmdb_node_waiters w
       JOIN tmdb_cache c ON c.plugin_ref = w.plugin_ref AND c.cache_key = w.request_key
       WHERE w.created_at <= ?1 LIMIT ?2";

/// 대기 작업 한 행
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodeWaiter {
    pub task_id: i64,
    pub created_at: i64,
}

/// 대기 작업이 가리키는 1단 노드
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingNode {
    pub node_plugin_ref: i64,
    pub node_provider_ref: i64,
    pub key_path: String,
}

/// 대기 작업을 기록한다 (이미 있으면 처음 시각 유지). 새로 들어간 행 수
pub fn node_waiter_add(
    conn: &Connection,
    plugin_ref: i64,
    request_key: &str,
    task_id: i64,
    now: i64,
) -> rusqlite::Result<usize> {
    conn.prepare_cached(INSERT_SQL)?
        .execute(params![plugin_ref, request_key, task_id, now])
}

/// 요청 키의 대기 작업 id 를 꺼내(삭제) 돌려준다 — `created_at <= created_before` 인 것만, 최대 `limit`([`TAKE_BATCH`])개.
/// 호출자가 같은 트랜잭션에서 그 작업들을 touch 한다. 결과가 `limit` 개면 남은 것이 있을 수 있어 다시 부른다
pub fn node_waiters_take(
    conn: &Connection,
    plugin_ref: i64,
    request_key: &str,
    created_before: i64,
    limit: usize,
) -> rusqlite::Result<Vec<i64>> {
    let mut stmt = conn.prepare_cached(TAKE_SQL)?;
    stmt.query_map(
        params![
            plugin_ref,
            request_key,
            created_before,
            super::to_limit(limit)
        ],
        |r| r.get(0),
    )?
    .collect()
}

/// 요청 키의 대기 작업 전부 (만료된 deferred 요청 정리). 지운 행 수
pub fn node_waiters_delete_key(
    conn: &Connection,
    plugin_ref: i64,
    request_key: &str,
) -> rusqlite::Result<usize> {
    conn.prepare_cached(DELETE_KEY_SQL)?
        .execute(params![plugin_ref, request_key])
}

/// `created_at < before` 인 대기자를 최대 `limit` 개 지운다 (오래 남은 대기자 정리). 지운 행 수 — 0 이면 끝
pub fn node_waiters_delete_older(
    conn: &Connection,
    before: i64,
    limit: usize,
) -> rusqlite::Result<usize> {
    conn.prepare_cached(DELETE_OLDER_SQL)?
        .execute(params![before, super::to_limit(limit)])
}

/// 요청 키의 대기 작업이 가리키는 노드 표본 (최대 `limit`)
pub fn node_waiters_sample_nodes(
    conn: &Connection,
    plugin_ref: i64,
    request_key: &str,
    limit: usize,
) -> rusqlite::Result<Vec<WaitingNode>> {
    let mut stmt = conn.prepare_cached(SAMPLE_NODES_SQL)?;
    stmt.query_map(
        params![plugin_ref, request_key, super::to_limit(limit)],
        |r| {
            Ok(WaitingNode {
                node_plugin_ref: r.get(0)?,
                node_provider_ref: r.get(1)?,
                key_path: r.get(2)?,
            })
        },
    )?
    .collect()
}

/// 요청 키의 대기 작업 (최대 `limit`) — 읽기만 한다
pub fn node_waiters_of(
    conn: &Connection,
    plugin_ref: i64,
    request_key: &str,
    limit: usize,
) -> rusqlite::Result<Vec<NodeWaiter>> {
    let mut stmt = conn.prepare_cached(OF_SQL)?;
    stmt.query_map(
        params![plugin_ref, request_key, super::to_limit(limit)],
        |r| {
            Ok(NodeWaiter {
                task_id: r.get(0)?,
                created_at: r.get(1)?,
            })
        },
    )?
    .collect()
}

/// 재대기에 성공한 작업을 대기자에서 지운다. 지운 행 수
pub fn node_waiters_delete(
    conn: &Connection,
    plugin_ref: i64,
    request_key: &str,
    task_ids: &[i64],
) -> rusqlite::Result<usize> {
    let mut stmt = conn.prepare_cached(DELETE_ONE_SQL)?;
    let mut n = 0;
    for t in task_ids {
        n += stmt.execute(params![plugin_ref, request_key, t])?;
    }
    Ok(n)
}

/// 캐시가 있는 요청 키에서 기다리는 노드 작업의 `(plugin_ref, request_key)` 중 `created_at <= before` 인 것 (시작 시 한 번 훑는다)
pub fn node_waiters_ready_boot(
    conn: &Connection,
    before: i64,
    limit: usize,
) -> rusqlite::Result<Vec<(i64, String)>> {
    let mut stmt = conn.prepare_cached(READY_BOOT_SQL)?;
    stmt.query_map(params![before, super::to_limit(limit)], |r| {
        Ok((r.get(0)?, r.get(1)?))
    })?
    .collect()
}
