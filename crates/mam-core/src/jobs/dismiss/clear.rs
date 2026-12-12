//! 실패 정리 — 실패를 집계·목록·일괄 재시도에서 뺀다. 실패 원문 행(`asset_derivatives`·`hash_state`·`jobs`)은 유지한다 (원인 이력 보존).

use mam_db::DbPool;
use rusqlite::Connection;

use super::list::{Scope, failed_ids};
use super::{CHUNK, DismissError, ai, check_asset_ids, check_failure_kind, json_ids, mark, write};
use crate::jobs::JobKind;

/// 정리 결과 — `skipped` 는 자산 지정 요청 중 실패가 아니라서 건너뛴 수 (멱등: 이미 정리했거나 정상)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DismissOutcome {
    pub dismissed: u64,
    pub skipped: u64,
}

/// `ids = None` 은 종류 전체. `Some` 은 그 자산만: 비었거나 [`super::MAX_IDS`] 초과·0 이하 id 는 `InvalidInput`,
/// 존재하지 않는 id 가 하나라도 있으면 `NotFound` 이고 아무것도 바꾸지 않는다. kind 는 meta·thumb·hash·ai 만.
pub fn dismiss_failed(
    pool: &DbPool,
    now: i64,
    kind: JobKind,
    ids: Option<&[i64]>,
) -> Result<DismissOutcome, DismissError> {
    check_failure_kind(kind)?;
    match ids {
        None => {
            let (mut after, mut dismissed) = (0i64, 0u64);
            loop {
                let (last, n) = write(pool, move |c| all_chunk(c, now, kind, after))?;
                dismissed += n;
                match last {
                    Some(id) => after = id,
                    None => break,
                }
            }
            Ok(DismissOutcome {
                dismissed,
                skipped: 0,
            })
        }
        Some(ids) => {
            let ids = check_asset_ids(ids)?;
            write(pool, move |c| targeted(c, now, kind, &ids))
        }
    }
}

fn all_chunk(
    c: &mut Connection,
    now: i64,
    kind: JobKind,
    after: i64,
) -> Result<(Option<i64>, u64), DismissError> {
    let tx = c.transaction()?;
    let ids = failed_ids(&tx, kind, Scope::After(after, CHUNK))?;
    let Some(&last) = ids.last() else {
        return Ok((None, 0));
    };
    apply(&tx, now, kind, &ids)?;
    tx.commit()?;
    Ok((Some(last), ids.len() as u64))
}

fn targeted(
    c: &mut Connection,
    now: i64,
    kind: JobKind,
    ids: &[i64],
) -> Result<DismissOutcome, DismissError> {
    let tx = c.transaction()?;
    let found: i64 = tx.query_row(
        "SELECT COUNT(*) FROM media_assets WHERE asset_id IN (SELECT value FROM json_each(?1))",
        [json_ids(ids)],
        |r| r.get(0),
    )?;
    if usize::try_from(found).ok() != Some(ids.len()) {
        return Err(DismissError::NotFound);
    }
    let failed = failed_ids(&tx, kind, Scope::Ids(ids))?;
    apply(&tx, now, kind, &failed)?;
    tx.commit()?;
    let dismissed = failed.len() as u64;
    Ok(DismissOutcome {
        dismissed,
        skipped: ids.len() as u64 - dismissed,
    })
}

fn apply(tx: &Connection, now: i64, kind: JobKind, ids: &[i64]) -> Result<(), DismissError> {
    match kind {
        JobKind::Ai => ai::dismiss_steps(tx, ids, now)?,
        _ => mark(tx, kind.as_str(), "dismissed", ids, now)?,
    }
    Ok(())
}
