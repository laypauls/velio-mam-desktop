//! 처리 대기 삭제·실패 목록·실패 정리 (5단계) — `job_dismissals`(V41) 표시와 종류별 상태 전환.
//!
//! - [`cancel_pending`]: 종류의 **대기(pending) 작업만** 지운다. 실행 중(running)인 자산은 어떤 경로에서도 건드리지 않는다 (R1).
//!   메타·썸네일·해시는 `cancelled` 표시를 남겨 재시작 백필이 되살리지 않게 한다. 새 사건(새 자산·엣지 재등록 등)은 막지 않는다 (R2)
//! - [`dismiss_failed`]: 실패를 집계·목록·일괄 재시도에서 뺀다. 실패 원문 행은 그대로 둔다 (`dismissed` 표시, AI 는 `skipped(user_dismissed)`)
//! - [`failed_list`]: 실패 자산 keyset 페이지 (`asset_id` 오름차순) — 원인은 코드로만 내보내고 경로·원문은 싣지 않는다
//!
//! 원본 미디어는 읽지도 쓰지도 않는다 (DB 만 변경). 쓰기는 10,000 행 이하 트랜잭션으로 나눠 중단돼도 다시 실행하면 수렴한다.

mod ai;
mod cancel;
mod clear;
mod list;

use std::collections::HashSet;

use mam_db::{DbPool, PoolError, Priority};
use rusqlite::Connection;

use super::JobKind;

pub use cancel::{cancel_pending, cancel_pending_upto};
pub use clear::{DismissOutcome, dismiss_failed};
pub use list::{FailedJobRow, FailedListPage, failed_ids_sql, failed_list};

/// 한 트랜잭션이 다루는 행 수 (쓰기 스레드를 오래 잡지 않는다)
pub(super) const CHUNK: i64 = 10_000;
/// 자산 지정 정리·재시도의 id 상한
pub const MAX_IDS: usize = 10_000;
/// 목록 페이지 크기 상한
pub const MAX_LIMIT: u32 = 500;

#[derive(Debug, thiserror::Error)]
pub enum DismissError {
    #[error("invalid input: {0}")]
    InvalidInput(&'static str),
    #[error("not found")]
    NotFound,
    #[error(transparent)]
    Pool(#[from] PoolError),
    #[error("database error: {0}")]
    Sql(#[from] rusqlite::Error),
}

/// 실패 목록·정리가 다루는 종류 (meta·thumb·hash·ai)
pub fn check_failure_kind(kind: JobKind) -> Result<(), DismissError> {
    match kind {
        JobKind::Meta | JobKind::Thumb | JobKind::Hash | JobKind::Ai => Ok(()),
        _ => Err(DismissError::InvalidInput("kind")),
    }
}

/// 자산 지정 id 검증 — 비어 있지 않고 [`MAX_IDS`] 이하, 모두 양수. 정렬·중복 제거한 목록을 돌려준다.
pub fn check_asset_ids(ids: &[i64]) -> Result<Vec<i64>, DismissError> {
    if ids.is_empty() || ids.len() > MAX_IDS || ids.iter().any(|i| *i <= 0) {
        return Err(DismissError::InvalidInput("assetIds"));
    }
    let mut v = ids.to_vec();
    v.sort_unstable();
    v.dedup();
    Ok(v)
}

/// 쓰기 스레드에서 실행한다 (사용자 명령이라 `High`).
pub(super) fn write<T, F>(pool: &DbPool, f: F) -> Result<T, DismissError>
where
    T: Send + 'static,
    F: FnOnce(&mut Connection) -> Result<T, DismissError> + Send + 'static,
{
    pool.write(Priority::High, move |c| Ok(f(c)))?
}

/// `json_each` 로 넘기는 id 배열 문자열
pub(super) fn json_ids(ids: &[i64]) -> String {
    serde_json::to_string(ids).unwrap_or_else(|_| "[]".to_owned())
}

/// 같은 종류에서 지금 실행 중인 자산 (R1) — 이 자산들은 대기 삭제·상태 전환에서 제외한다.
pub(super) fn running_assets(conn: &Connection, kind: JobKind) -> rusqlite::Result<HashSet<i64>> {
    let mut stmt = conn.prepare_cached(
        "SELECT asset_id FROM jobs WHERE kind = ?1 AND status = 'running' AND asset_id IS NOT NULL",
    )?;
    let rows = stmt.query_map([kind.as_str()], |r| r.get(0))?;
    rows.collect()
}

/// `kind`(`meta`·`thumb`·`hash`) 자산들에 표시를 남긴다. `dismissed` 는 `cancelled` 를 덮고, `cancelled` 는 `dismissed` 를 덮지 않는다.
/// 존재하지 않는 자산(FK)은 건너뛴다.
pub(super) fn mark(
    conn: &Connection,
    kind: &str,
    reason: &str,
    ids: &[i64],
    now: i64,
) -> rusqlite::Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let on_conflict = if reason == "dismissed" {
        "DO UPDATE SET reason = 'dismissed', at = excluded.at"
    } else {
        "DO NOTHING"
    };
    conn.execute(
        &format!(
            "INSERT INTO job_dismissals (kind, asset_id, reason, at)
             SELECT ?1, a.asset_id, ?2, ?3 FROM json_each(?4) e
             JOIN media_assets a ON a.asset_id = e.value WHERE true
             ON CONFLICT (kind, asset_id) {on_conflict}"
        ),
        rusqlite::params![kind, reason, now, json_ids(ids)],
    )?;
    Ok(())
}
