//! 형제 재처리(V15)용 SQL — 변경 폴더 찾기·완료 작업 재대기. 피드에 연결하는 코드는 런타임 crate 몫이다.
//!
//! 재대기는 `plugin_tasks.rs` 모듈 문서의 "`done_revision` 은 `MAX` 로만 오른다" 불변식의 **명시적 예외**다:
//! revision 이 오르지 않은 자산을 다시 대기시키는 방법은 `done_revision` 을 낮추는 것뿐이다(명세 §0-5, O7).
//! 새 revision 이 와도 `MAX` 규칙이 그대로라 역전이 없다 (`T-pstruct-07`).

use rusqlite::{Connection, OptionalExtension, Transaction, params};

/// 피드 구간 `(after, upto]` 의 이벤트 자산별 소속 폴더와 현재 폴더.
/// `?1` plugin_ref, `?2` provider_ref, `?3` after, `?4` upto, `?5` assetKinds JSON 배열.
/// `cur_dir` = 활성 위치의 마지막 `/` 까지(루트 직속은 `''`).
pub const SIBLING_CHANGES_SQL: &str = "SELECT e.asset_id, a.status, a.media_type,
       m.seen_volume_id, m.seen_dir_key, (m.asset_id IS NOT NULL) AS has_member,
       l.volume_id, rtrim(l.path_key, replace(l.path_key, '/', '')) AS cur_dir, l.presence
FROM (SELECT DISTINCT asset_id FROM search_outbox WHERE event_id > ?3 AND event_id <= ?4) e
JOIN media_assets a ON a.asset_id = e.asset_id AND a.media_type IN (SELECT value FROM json_each(?5))
LEFT JOIN plugin_struct_members m ON m.plugin_ref = ?1 AND m.provider_ref = ?2 AND m.asset_id = e.asset_id
LEFT JOIN file_locations l ON l.asset_id = e.asset_id AND l.detached_at IS NULL";

/// 삭제된 자산의 마지막 폴더 (`idx_file_locations_asset`) — `?1` asset_id
pub const LAST_DIR_SQL: &str =
    "SELECT volume_id, rtrim(path_key, replace(path_key, '/', '')) FROM file_locations
 WHERE asset_id = ?1 ORDER BY COALESCE(detached_at, 0) DESC, location_id DESC LIMIT 1";

/// 완료(정상) 행만 대기로 되돌린다 — `done_revision` 을 `target - 1` 로 낮춰 pending 으로 만든다.
/// `?1` plugin_ref, `?2` provider_ref, `?3` asset_id, `?4` now. `failed`·`last_error` 가 있는 행(`inactive`·`out_of_scope` 포함)은 건드리지 않는다.
pub const SIBLING_REQUEUE_SQL: &str = "UPDATE plugin_tasks SET done_revision = MIN(done_revision, target_revision - 1), status = 'pending',
       attempts = 0, last_error = NULL, updated_at = ?4
WHERE plugin_ref = ?1 AND provider_ref = ?2 AND asset_id = ?3 AND status = 'done' AND last_error IS NULL
RETURNING asset_id";

/// [`SIBLING_CHANGES_SQL`] 한 행 — 판정(추가·제거·삭제)은 호출자가 한다 (명세 §5.2)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiblingChange {
    pub asset_id: i64,
    pub status: String,
    pub media_type: String,
    pub seen_volume_id: Option<i64>,
    pub seen_dir_key: Option<String>,
    pub has_member: bool,
    pub volume_id: Option<i64>,
    pub cur_dir: Option<String>,
    pub presence: Option<String>,
}

/// 구간의 변경 자산 행 (`assetKinds` 에 맞는 종류만)
pub fn sibling_changes(
    conn: &Connection,
    plugin_ref: i64,
    provider_ref: i64,
    after: i64,
    upto: i64,
    kinds_json: &str,
) -> rusqlite::Result<Vec<SiblingChange>> {
    conn.prepare_cached(SIBLING_CHANGES_SQL)?
        .query_map(
            params![plugin_ref, provider_ref, after, upto, kinds_json],
            |r| {
                Ok(SiblingChange {
                    asset_id: r.get(0)?,
                    status: r.get(1)?,
                    media_type: r.get(2)?,
                    seen_volume_id: r.get(3)?,
                    seen_dir_key: r.get(4)?,
                    has_member: r.get(5)?,
                    volume_id: r.get(6)?,
                    cur_dir: r.get(7)?,
                    presence: r.get(8)?,
                })
            },
        )?
        .collect()
}

/// 삭제된 자산의 마지막 위치 폴더 `(volume_id, dir)` — 위치 행이 없으면 `None`
pub fn last_dir(conn: &Connection, asset_id: i64) -> rusqlite::Result<Option<(i64, String)>> {
    conn.prepare_cached(LAST_DIR_SQL)?
        .query_row([asset_id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()
}

/// 자산들의 완료 작업을 재대기한다. 실제로 pending 이 된 자산 id (정렬·중복 제거) — 호출자가
/// `enqueue_jobs_tx(ids, SIBLING_PRIORITY)` 에 넘긴다. 작업 행이 없는 자산은 만들지 않는다(Q3 원칙). 멱등.
pub fn requeue_done(
    tx: &Transaction<'_>,
    plugin_ref: i64,
    provider_ref: i64,
    asset_ids: &[i64],
    now: i64,
) -> rusqlite::Result<Vec<i64>> {
    let mut stmt = tx.prepare_cached(SIBLING_REQUEUE_SQL)?;
    let mut out = Vec::new();
    for id in asset_ids {
        let rows = stmt.query_map(params![plugin_ref, provider_ref, id, now], |r| {
            r.get::<_, i64>(0)
        })?;
        for row in rows {
            out.push(row?);
        }
    }
    out.sort_unstable();
    out.dedup();
    Ok(out)
}
