//! 사용자가 장면 검출 대기를 지울 때의 `asset_scene_cuts` 정리 — 출처(`auto`·`manual`)와 무관하다.
//! (`drop_auto_pending_tx` 는 자동 옵션을 끌 때 자동 출처만 정리한다.)

use rusqlite::Connection;

use super::{ORIGIN_MANUAL, SceneError};

/// 주어진 자산들의 대기(pending) 행을 정리한다: 컷·숨김이 이미 있는 행(편집 보존)은 `done`, 없는 행은 삭제 — 되살아나지 않게 한다.
/// 대기 `jobs` 행은 호출자가 지운다. 호출자의 트랜잭션 안에서 부른다. 정리한 행 수를 돌려준다. 멱등.
pub fn cancel_pending_assets_tx(
    conn: &Connection,
    asset_ids: &[i64],
    now: i64,
) -> Result<usize, SceneError> {
    if asset_ids.is_empty() {
        return Ok(0);
    }
    let json =
        serde_json::to_string(asset_ids).map_err(|_| SceneError::InvalidInput("assetIds"))?;
    let kept = conn.execute(
        &format!(
            "UPDATE asset_scene_cuts SET state = 'done', origin = '{ORIGIN_MANUAL}',
                    requested_sensitivity = NULL, updated_at = ?2
             WHERE state = 'pending' AND asset_id IN (SELECT value FROM json_each(?1))
               AND (auto_cuts IS NOT NULL OR user_cuts IS NOT NULL OR suppressed IS NOT NULL)"
        ),
        rusqlite::params![json, now],
    )?;
    let deleted = conn.execute(
        "DELETE FROM asset_scene_cuts
         WHERE state = 'pending' AND asset_id IN (SELECT value FROM json_each(?1))",
        [&json],
    )?;
    Ok(kept + deleted)
}
