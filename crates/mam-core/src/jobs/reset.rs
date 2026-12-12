//! `failed` 작업 행을 대기로 되돌리는 SQL (수동 재시도) — 큐의 `retry_failed` 와 처리 재시도가 같은 문장을 쓴다.

use rusqlite::{Connection, params};

use super::JobKind;

// 일괄(`?2` 가 NULL) 재시도는 "정리함(dismissed)" 자산을 건너뛴다 — 자산 지정 재시도(`?2` 있음)는 정리한 실패도 되돌린다 (D10).
// `x` 는 `job_dismissals` PK `(kind, asset_id)` 탐색이다.
/// 대기 쌍둥이가 있는 실패 행 삭제 (아래 설명)
pub(crate) const DELETE_TWINS_SQL: &str = "DELETE FROM jobs
     WHERE kind = ?1 AND status = 'failed' AND (?2 IS NULL OR asset_id = ?2)
       AND (?2 IS NOT NULL OR NOT EXISTS (SELECT 1 FROM job_dismissals x
                   WHERE x.kind = jobs.kind AND x.asset_id = jobs.asset_id AND x.reason = 'dismissed'))
       AND EXISTS (SELECT 1 FROM jobs p
                   WHERE p.kind = jobs.kind AND p.status = 'pending'
                     AND p.asset_id IS jobs.asset_id AND p.folder_id IS jobs.folder_id)";
pub(crate) const RESET_SQL: &str =
    "UPDATE OR IGNORE jobs SET status = 'pending', attempts = 0, not_before = 0, updated_at = ?3
     WHERE kind = ?1 AND status = 'failed' AND (?2 IS NULL OR asset_id = ?2)
       AND (?2 IS NOT NULL OR NOT EXISTS (SELECT 1 FROM job_dismissals x
                   WHERE x.kind = jobs.kind AND x.asset_id = jobs.asset_id AND x.reason = 'dismissed'))
     RETURNING asset_id";

/// 한 종류의 `failed` 행을 `pending` 으로 되돌리고(시도 횟수·대기 시각 초기화) 되돌린 행의 `asset_id` 를 돌려준다.
/// `asset` 이 있으면 그 자산의 행만. `(kind, status)` 인덱스만 탐색한다.
///
/// 같은 대상의 대기 작업(쌍둥이)이 이미 있는 실패 행은 지운다 — 부분 UNIQUE 때문에 `UPDATE OR IGNORE` 가 건너뛰면
/// 영구히 `failed` 로 남아 재시도해도 실패 수가 줄지 않는다. 쌍둥이가 같은 일을 하므로 잃는 것이 없다.
pub(crate) fn reset_failed(
    conn: &Connection,
    now_ms: i64,
    kind: JobKind,
    asset: Option<i64>,
) -> rusqlite::Result<Vec<Option<i64>>> {
    conn.execute(DELETE_TWINS_SQL, params![kind.as_str(), asset])?;
    let mut stmt = conn.prepare_cached(RESET_SQL)?;
    let rows = stmt.query_map(params![kind.as_str(), asset, now_ms], |r| r.get(0))?;
    rows.collect()
}
