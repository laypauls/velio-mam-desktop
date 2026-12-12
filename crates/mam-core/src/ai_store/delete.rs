//! 생성 자막 삭제 - 전사·구간 제거 + revision 증가 + outbox upsert + 단계 표시를 한 트랜잭션으로.
//!
//! MAM 관리 데이터(전사)만 지운다 - 원본 미디어는 건드리지 않는다.

use mam_db::Clock;
use rusqlite::{Connection, OptionalExtension, params};

use super::{AiStoreError, DeleteOutcome, Result, requeue_semantic_embedding};

/// 사용자 편집과 같은 고우선 (db.md §3) - 삭제 결과가 색인에 바로 반영되게 한다.
const USER_PRIORITY: i64 = 0;
/// 사용자가 자막을 직접 지운 단계 표식. 자동 분석(`UNANALYZED_SQL`)과 일괄 자막 생성(`MISSING_SUBTITLE_SQL`)이
/// 지운 자막을 되살리지 않게 한다. 개별 [자막 생성] 은 언제든 다시 만들 수 있다.
pub const USER_DELETED_CODE: &str = "user_deleted";

/// `asset_id` 의 전사(와 구간)를 지운다.
///
/// - `stt` 단계가 `queued`·`running` 이면 [`AiStoreError::Busy`] (진행 중 저장이 삭제를 덮어쓰지 못하게) - 변경 없음
/// - 자산이 없거나 `active` 가 아니면 [`AiStoreError::NotFound`] - 변경 없음
/// - 전사가 없으면 `deleted = false` 로 성공 (멱등) - 변경 없음
pub fn delete_transcript(
    conn: &mut Connection,
    clock: &dyn Clock,
    asset_id: i64,
) -> Result<DeleteOutcome> {
    let now = clock.now_ms();
    let tx = conn.transaction()?;

    let stt_state: Option<String> = tx
        .query_row(
            "SELECT state FROM ai_task_state WHERE asset_id = ?1 AND kind = 'stt'",
            [asset_id],
            |r| r.get(0),
        )
        .optional()?;
    if matches!(stt_state.as_deref(), Some("queued" | "running")) {
        return Err(AiStoreError::Busy);
    }

    let active = tx
        .query_row(
            "SELECT 1 FROM media_assets WHERE asset_id = ?1 AND status = 'active'",
            [asset_id],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if !active {
        return Err(AiStoreError::NotFound(asset_id));
    }

    // 구간은 ON DELETE CASCADE 로 함께 삭제된다 (foreign_keys = ON)
    if tx.execute("DELETE FROM transcripts WHERE asset_id = ?1", [asset_id])? == 0 {
        return Ok(DeleteOutcome {
            deleted: false,
            revision: None,
        });
    }

    let revision: i64 = tx.query_row(
        "UPDATE media_assets SET revision = revision + 1, updated_at = ?2
         WHERE asset_id = ?1 RETURNING revision",
        params![asset_id, now],
        |r| r.get(0),
    )?;
    tx.execute(
        "INSERT INTO search_outbox (asset_id, revision, event_type, priority, created_at)
         VALUES (?1, ?2, 'upsert', ?3, ?4)",
        params![asset_id, revision, USER_PRIORITY, now],
    )?;
    tx.execute(
        "INSERT INTO ai_task_state (asset_id, kind, state, error_code, attempts, updated_at, origin)
         VALUES (?1, 'stt', 'skipped', ?3, 0, ?2, 'manual')
         ON CONFLICT (asset_id, kind) DO UPDATE SET
           state = 'skipped', error_code = excluded.error_code, attempts = 0,
           updated_at = excluded.updated_at, origin = 'manual'",
        params![asset_id, now, USER_DELETED_CODE],
    )?;
    // 전사 텍스트가 빠졌으므로 완료된 의미 벡터는 낡았다
    requeue_semantic_embedding(&tx, now, asset_id)?;
    tx.commit()?;
    Ok(DeleteOutcome {
        deleted: true,
        revision: Some(revision),
    })
}
