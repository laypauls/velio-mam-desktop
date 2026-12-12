//! 지운 처리 대기(`cancelled`)·정리한 실패(`dismissed`) 표시(`job_dismissals`, V41)의 해제 — 수동 재시도가 쓴다.
//! 표시는 백필(두 사유)·실패 집계와 일괄 재시도(`dismissed`)만 막고, 자산 지정 재시도가 풀어 준다.

use rusqlite::{Connection, OptionalExtension, params};

use super::ProcError;
use super::retry::json_ids;

/// 이 자산의 `kind`(`meta`·`thumb`·`hash`) 표시를 풀고 사유를 돌려준다 (없으면 `None`). PK 탐색.
pub(super) fn clear_asset_mark(
    tx: &Connection,
    kind: &str,
    asset_id: i64,
) -> Result<Option<String>, ProcError> {
    Ok(tx
        .prepare_cached(
            "DELETE FROM job_dismissals WHERE kind = ?1 AND asset_id = ?2 RETURNING reason",
        )?
        .query_row(params![kind, asset_id], |r| r.get(0))
        .optional()?)
}

/// 일괄 재시도가 되돌린 자산들의 표시를 푼다 (남은 것은 대기를 지운 `cancelled` 뿐이다 — `dismissed` 는 되돌리지 않는다).
pub(super) fn clear_marks(tx: &Connection, kind: &str, ids: &[i64]) -> Result<(), ProcError> {
    for chunk in ids.chunks(super::retry::CHUNK) {
        tx.execute(
            "DELETE FROM job_dismissals WHERE kind = ?1
               AND asset_id IN (SELECT value FROM json_each(?2))",
            params![kind, json_ids(chunk)],
        )?;
    }
    Ok(())
}

/// 대기를 지웠던 자산이 아직 처리되지 않았는가 (그 뒤 새 사건으로 처리가 끝났다면 다시 등록하지 않는다).
/// 메타·썸네일 = 완료·미지원 행이 없음, 해시 = `hash_state` 가 `pending`.
pub(super) fn still_unprocessed(
    tx: &Connection,
    kind: &str,
    asset_id: i64,
) -> Result<bool, ProcError> {
    Ok(if kind == "hash" {
        tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM media_assets WHERE asset_id = ?1 AND hash_state = 'pending')",
            [asset_id],
            |r| r.get(0),
        )?
    } else {
        tx.query_row(
            "SELECT NOT EXISTS (SELECT 1 FROM asset_derivatives
                                WHERE asset_id = ?2 AND kind = ?1 AND state IN ('done', 'unsupported'))",
            params![kind, asset_id],
            |r| r.get(0),
        )?
    })
}
