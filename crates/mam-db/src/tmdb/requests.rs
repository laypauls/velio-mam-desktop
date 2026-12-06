//! `tmdb_requests` — 조회 요청 (파생 데이터). 완료하면 행을 지운다(결과는 `tmdb_cache`).
//! `deferred` = 정착 대기·게이트 닫힘·표시 노드 아님, `queued` = 조회 대상, `failed` = 재시도 소진.

use rusqlite::{Connection, OptionalExtension, params};

use super::{bad, enum_col, str_enum};

str_enum!(
    /// 요청 종류
    ReqKind { Search = "search", Tv = "tv", Movie = "movie", Season = "season", Poster = "poster" }
);
str_enum!(
    ReqState { Deferred = "deferred", Queued = "queued", Failed = "failed" }
);
str_enum!(
    /// `deferred` 이유 — settle 정착 대기, gate 게이트 닫힘, scope 표시 노드 아님
    DeferReason { Settle = "settle", Gate = "gate", Scope = "scope" }
);
str_enum!(
    LastError {
        Offline = "offline", Timeout = "timeout", RateLimited = "rate_limited", Server = "server",
        Config = "config", InvalidResponse = "invalid_response", Image = "image",
    }
);

pub const GET_SQL: &str = "SELECT plugin_ref, request_key, kind, params, state, reason, priority, attempts, next_at, last_error, created_at
       FROM tmdb_requests WHERE plugin_ref = ?1 AND request_key = ?2";
pub const INSERT_SQL: &str = "INSERT INTO tmdb_requests
       (plugin_ref, request_key, kind, params, state, reason, priority, attempts, next_at, created_at, updated_at)
       VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, ?8, ?9, ?9)
     ON CONFLICT (plugin_ref, request_key) DO NOTHING";
/// 읽기 전용 조회 (임대 없음 — 시험·상태 확인용). `ORDER BY` 가 인덱스 순서라 정렬 단계가 없다
pub const DUE_SQL: &str = "SELECT plugin_ref, request_key, kind, params, state, reason, priority, attempts, next_at, last_error, created_at
       FROM tmdb_requests WHERE state = 'queued' AND next_at <= ?1 ORDER BY priority, next_at LIMIT ?2";
pub const DEFERRED_SQL: &str = "SELECT plugin_ref, request_key, kind, params, state, reason, priority, attempts, next_at, last_error, created_at
       FROM tmdb_requests WHERE state = 'deferred' AND next_at <= ?1 ORDER BY priority, next_at LIMIT ?2";
/// 임대 — 같은 문장 안에서 고르고 `next_at` 을 임대 만료 시각으로 밀어 다른 스레드가 같은 행을 집지 못하게 한다
/// (`?1` now, `?2` 최대 건수, `?3` 임대 길이 ms). SQLite 쓰기는 직렬이라 두 호출이 같은 행을 받지 않는다
pub const CLAIM_SQL: &str = "UPDATE tmdb_requests SET next_at = ?1 + ?3, updated_at = ?1
       WHERE (plugin_ref, request_key) IN
         (SELECT plugin_ref, request_key FROM tmdb_requests
            WHERE state = 'queued' AND next_at <= ?1 ORDER BY priority, next_at LIMIT ?2)
       RETURNING plugin_ref, request_key, kind, params, state, reason, priority, attempts, next_at, last_error, created_at";
pub const QUEUE_SQL: &str =
    "UPDATE tmdb_requests SET state = 'queued', reason = NULL, next_at = ?3, updated_at = ?4
       WHERE plugin_ref = ?1 AND request_key = ?2 AND state = 'deferred'";
pub const DEFER_SQL: &str =
    "UPDATE tmdb_requests SET state = 'deferred', reason = ?3, next_at = ?4, updated_at = ?5
       WHERE plugin_ref = ?1 AND request_key = ?2 AND state <> 'failed'";
/// 재시도 (`?4` = 이번 실패를 시도 횟수에 셀지 0/1, `?7` = 상한). 상한에 닿으면 `failed`. 돌려주는 값 = 새 상태
pub const RETRY_SQL: &str = "UPDATE tmdb_requests SET attempts = attempts + ?4, next_at = ?3, last_error = ?5, updated_at = ?6,
         state = CASE WHEN attempts + ?4 >= ?7 THEN 'failed' ELSE state END
       WHERE plugin_ref = ?1 AND request_key = ?2 AND state = 'queued' RETURNING state";
pub const RETRY_FAILED_SQL: &str =
    "UPDATE tmdb_requests SET state = 'queued', attempts = 0, next_at = ?2, updated_at = ?2
       WHERE state = 'failed' AND plugin_ref = ?1";
pub const DELETE_SQL: &str = "DELETE FROM tmdb_requests WHERE plugin_ref = ?1 AND request_key = ?2";
/// 오래된 deferred 삭제 (`?1` = 이 시각 이전에 만들어진 것, `?2` 배치) — 지운 키를 돌려줘 대기 자산을 함께 지우게 한다
pub const EXPIRE_DEFERRED_SQL: &str = "DELETE FROM tmdb_requests WHERE (plugin_ref, request_key) IN
         (SELECT plugin_ref, request_key FROM tmdb_requests WHERE state = 'deferred' AND created_at <= ?1 LIMIT ?2)
       RETURNING plugin_ref, request_key";
/// 상태 집계 — kind `search` 요청 수 (노드가 아니라 요청)
pub const COUNTS_SQL: &str = "SELECT COALESCE(SUM(state = 'queued'), 0), COALESCE(SUM(state = 'deferred'), 0), COALESCE(SUM(state = 'failed'), 0)
       FROM tmdb_requests WHERE plugin_ref = ?1 AND kind = 'search'";

/// 그룹 밖으로 미뤄 둔 검색 요청 수 (`outOfScope`) — deferred 중 reason `scope`
pub const SCOPE_COUNT_SQL: &str = "SELECT COUNT(*) FROM tmdb_requests
       WHERE plugin_ref = ?1 AND kind = 'search' AND state = 'deferred' AND reason = 'scope'";

/// 요청 한 행
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestRow {
    pub plugin_ref: i64,
    pub request_key: String,
    pub kind: ReqKind,
    pub params: String,
    pub state: ReqState,
    pub reason: Option<DeferReason>,
    pub priority: i64,
    pub attempts: i64,
    pub next_at: i64,
    pub last_error: Option<LastError>,
    pub created_at: i64,
}

/// 새 요청 (같은 키가 이미 있으면 무시 — 우선순위·상태를 바꾸지 않는다)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRequest<'a> {
    pub request_key: &'a str,
    pub kind: ReqKind,
    /// JSON (≤ 2048자)
    pub params: &'a str,
    pub state: ReqState,
    /// `state == Deferred` 일 때만
    pub reason: Option<DeferReason>,
    pub priority: i64,
    pub next_at: i64,
}

/// 만료된 deferred 요청의 키
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestKey {
    pub plugin_ref: i64,
    pub request_key: String,
}

/// `kind search` 요청 수 (§8.3)
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct RequestCounts {
    pub queued: i64,
    pub deferred: i64,
    pub failed: i64,
}

fn to_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<RequestRow> {
    let (kind, state): (String, String) = (r.get(2)?, r.get(4)?);
    let (reason, err): (Option<String>, Option<String>) = (r.get(5)?, r.get(9)?);
    Ok(RequestRow {
        plugin_ref: r.get(0)?,
        request_key: r.get(1)?,
        kind: ReqKind::parse(&kind).ok_or_else(|| bad(2, kind))?,
        params: r.get(3)?,
        state: ReqState::parse(&state).ok_or_else(|| bad(4, state))?,
        reason: enum_col(reason, 5, DeferReason::parse)?,
        priority: r.get(6)?,
        attempts: r.get(7)?,
        next_at: r.get(8)?,
        last_error: enum_col(err, 9, LastError::parse)?,
        created_at: r.get(10)?,
    })
}

pub fn request_get(
    conn: &Connection,
    plugin_ref: i64,
    request_key: &str,
) -> rusqlite::Result<Option<RequestRow>> {
    conn.prepare_cached(GET_SQL)?
        .query_row(params![plugin_ref, request_key], to_row)
        .optional()
}

/// 요청을 넣는다 — 같은 키가 있으면 무시한다(CHECK 위반은 오류 — `OR IGNORE` 를 쓰지 않는다). 새로 들어간 행 수(0/1)
pub fn request_insert(
    conn: &Connection,
    plugin_ref: i64,
    r: &NewRequest<'_>,
    now: i64,
) -> rusqlite::Result<usize> {
    conn.prepare_cached(INSERT_SQL)?.execute(params![
        plugin_ref,
        r.request_key,
        r.kind.as_str(),
        r.params,
        r.state.as_str(),
        r.reason.map(DeferReason::as_str),
        r.priority,
        r.next_at,
        now
    ])
}

/// 기한이 된 `queued` 요청 (읽기 전용 — 임대하지 않는다)
pub fn due_requests(
    conn: &Connection,
    now: i64,
    limit: usize,
) -> rusqlite::Result<Vec<RequestRow>> {
    conn.prepare_cached(DUE_SQL)?
        .query_map(params![now, super::to_limit(limit)], to_row)?
        .collect()
}

/// 기한이 된 `deferred` 요청 (승격 패스)
pub fn deferred_batch(
    conn: &Connection,
    now: i64,
    limit: usize,
) -> rusqlite::Result<Vec<RequestRow>> {
    conn.prepare_cached(DEFERRED_SQL)?
        .query_map(params![now, super::to_limit(limit)], to_row)?
        .collect()
}

/// 기한이 된 `queued` 요청을 임대한다 — `next_at` 이 `now + lease_ms` 로 밀려 임대 동안 다시 잡히지 않는다. 우선순위 순
pub fn claim_due(
    conn: &Connection,
    now: i64,
    limit: usize,
    lease_ms: i64,
) -> rusqlite::Result<Vec<RequestRow>> {
    let mut rows = conn
        .prepare_cached(CLAIM_SQL)?
        .query_map(params![now, super::to_limit(limit), lease_ms], to_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.sort_by_key(|r| r.priority); // RETURNING 순서는 보장이 없다
    Ok(rows)
}

/// `deferred` → `queued` (`next_at` 부터 조회 대상). 바뀐 행 수
pub fn request_queue(
    conn: &Connection,
    plugin_ref: i64,
    request_key: &str,
    next_at: i64,
    now: i64,
) -> rusqlite::Result<usize> {
    conn.prepare_cached(QUEUE_SQL)?
        .execute(params![plugin_ref, request_key, next_at, now])
}

/// `deferred` + 이유로 미룬다 (`queued` 였다면 되돌린다, `failed` 는 그대로). 바뀐 행 수
pub fn request_defer(
    conn: &Connection,
    plugin_ref: i64,
    request_key: &str,
    reason: DeferReason,
    next_at: i64,
    now: i64,
) -> rusqlite::Result<usize> {
    conn.prepare_cached(DEFER_SQL)?.execute(params![
        plugin_ref,
        request_key,
        reason.as_str(),
        next_at,
        now
    ])
}

/// 실패를 기록하고 다음 시도 시각을 정한다. `count_attempt=false` 는 시도 횟수를 올리지 않는다(오프라인·429·설정 오류).
/// `MAX_ATTEMPTS` 에 닿으면 `failed`. 새 상태를 돌려준다 (`queued` 가 아닌 행이면 `None`)
pub fn request_retry(
    conn: &Connection,
    plugin_ref: i64,
    request_key: &str,
    next_at: i64,
    error: LastError,
    count_attempt: bool,
    now: i64,
) -> rusqlite::Result<Option<ReqState>> {
    let s: Option<String> = conn
        .prepare_cached(RETRY_SQL)?
        .query_row(
            params![
                plugin_ref,
                request_key,
                next_at,
                i64::from(count_attempt),
                error.as_str(),
                now,
                super::MAX_ATTEMPTS
            ],
            |r| r.get(0),
        )
        .optional()?;
    Ok(s.and_then(|s| ReqState::parse(&s)))
}

/// 실패한 요청을 다시 대기시킨다 (사용자 재시도). 바뀐 행 수
pub fn requests_retry_failed(
    conn: &Connection,
    plugin_ref: i64,
    now: i64,
) -> rusqlite::Result<usize> {
    conn.prepare_cached(RETRY_FAILED_SQL)?
        .execute(params![plugin_ref, now])
}

pub fn request_delete(
    conn: &Connection,
    plugin_ref: i64,
    request_key: &str,
) -> rusqlite::Result<usize> {
    conn.prepare_cached(DELETE_SQL)?
        .execute(params![plugin_ref, request_key])
}

/// `created_at <= before` 인 deferred 요청을 최대 `limit` 개 지우고 그 키를 돌려준다 (호출자가 대기 자산도 지운다)
pub fn requests_expire_deferred(
    conn: &Connection,
    before: i64,
    limit: usize,
) -> rusqlite::Result<Vec<RequestKey>> {
    conn.prepare_cached(EXPIRE_DEFERRED_SQL)?
        .query_map(params![before, super::to_limit(limit)], |r| {
            Ok(RequestKey {
                plugin_ref: r.get(0)?,
                request_key: r.get(1)?,
            })
        })?
        .collect()
}

pub fn request_counts(conn: &Connection, plugin_ref: i64) -> rusqlite::Result<RequestCounts> {
    conn.prepare_cached(COUNTS_SQL)?
        .query_row([plugin_ref], |r| {
            Ok(RequestCounts {
                queued: r.get(0)?,
                deferred: r.get(1)?,
                failed: r.get(2)?,
            })
        })
}

/// 그룹 밖 보류 검색 요청 수 (`counts.outOfScope`) — `request_counts().deferred` 에도 포함돼 있다
pub fn request_scope_count(conn: &Connection, plugin_ref: i64) -> rusqlite::Result<i64> {
    conn.prepare_cached(SCOPE_COUNT_SQL)?
        .query_row([plugin_ref], |r| r.get(0))
}
