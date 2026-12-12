//! AI 종류의 상태 전환 — 대기 삭제는 `skipped(user_cancelled)`, 실패 정리는 `skipped(user_dismissed)`.
//!
//! 행을 지우지 않고 `skipped` 로 둔다: `UNANALYZED_SQL`·`EMBEDDING_BACKFILL_SQL` 은 행이 있는 자산을 다시 고르지 않아 백필·스윕이
//! 되살리지 않고, 사용자의 명시 재분석(`upsert_queued`, `skipped` 를 `queued` 로)만 되살린다. 얼굴 상태(`face_task_state`)도 같다.
//! 호출자의 트랜잭션 안에서 부른다.

use rusqlite::{Connection, params};

use super::{CHUNK, DismissError, json_ids, running_assets, write};
use crate::jobs::JobKind;
use mam_db::DbPool;

const AI_KINDS: &str = "('describe', 'keywords', 'ocr', 'summary', 'stt', 'embedding')";

/// 대기(queued)·남은 실행(running) 단계를 `user_cancelled` 로 건너뛴다. 실행 중 자산은 호출자가 이미 뺐다.
pub(super) fn cancel_steps(conn: &Connection, ids: &[i64], now: i64) -> rusqlite::Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let json = json_ids(ids);
    conn.execute(
        "UPDATE ai_task_state SET state = 'skipped', error_code = 'user_cancelled', wait_since = NULL, updated_at = ?2
         WHERE state IN ('queued', 'running') AND asset_id IN (SELECT value FROM json_each(?1))",
        params![json, now],
    )?;
    conn.execute(
        "UPDATE face_task_state SET state = 'skipped', error_code = 'user_cancelled', updated_at = ?2
         WHERE state IN ('queued', 'running') AND asset_id IN (SELECT value FROM json_each(?1))",
        params![json, now],
    )?;
    Ok(())
}

/// 실패 단계를 `user_dismissed` 로 건너뛰고 `jobs` 의 `ai` 실패 행을 지운다 (실패 집계·목록에서 빠진다).
pub(super) fn dismiss_steps(conn: &Connection, ids: &[i64], now: i64) -> rusqlite::Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let json = json_ids(ids);
    conn.execute(
        &format!(
            "UPDATE ai_task_state SET state = 'skipped', error_code = 'user_dismissed', wait_since = NULL, updated_at = ?2
             WHERE kind IN {AI_KINDS} AND state = 'failed' AND asset_id IN (SELECT value FROM json_each(?1))"
        ),
        params![json, now],
    )?;
    conn.execute(
        "UPDATE face_task_state SET state = 'skipped', error_code = 'user_dismissed', updated_at = ?2
         WHERE state = 'failed' AND asset_id IN (SELECT value FROM json_each(?1))",
        params![json, now],
    )?;
    conn.execute(
        "DELETE FROM jobs WHERE kind = 'ai' AND status = 'failed' AND asset_id IN (SELECT value FROM json_each(?1))",
        [&json],
    )?;
    Ok(())
}

/// 대기 `ai` 작업이 없어도 대기 단계만 남은 자산(재시작 직후 등)을 정리한다 — 디스패처가 단계에서 작업을 다시 만들기 때문이다.
/// 시작 시각(`now`) 이후에 대기된 단계는 남긴다. 키셋(자산 id) 청크.
pub(super) fn cancel_orphan_steps(pool: &DbPool, now: i64) -> Result<(), DismissError> {
    for kind in ["describe", "keywords", "ocr", "summary", "stt", "embedding"] {
        let mut after = 0i64;
        loop {
            let last = write(pool, move |c| {
                let tx = c.transaction()?;
                let ids: Vec<i64> = {
                    let mut stmt = tx.prepare_cached(
                        "SELECT asset_id FROM ai_task_state
                         WHERE kind = ?1 AND state = 'queued' AND asset_id > ?2 AND updated_at <= ?3
                         ORDER BY asset_id LIMIT ?4",
                    )?;
                    stmt.query_map(params![kind, after, now, CHUNK], |r| r.get(0))?
                        .collect::<rusqlite::Result<_>>()?
                };
                let running = running_assets(&tx, JobKind::Ai)?;
                let todo: Vec<i64> = ids
                    .iter()
                    .copied()
                    .filter(|i| !running.contains(i))
                    .collect();
                cancel_steps(&tx, &todo, now)?;
                tx.commit()?;
                Ok(ids.last().copied())
            })?;
            match last {
                Some(id) => after = id,
                None => break,
            }
        }
    }
    let mut after = 0i64;
    loop {
        let last = write(pool, move |c| {
            let tx = c.transaction()?;
            let ids: Vec<i64> = {
                let mut stmt = tx.prepare_cached(
                    "SELECT asset_id FROM face_task_state
                     WHERE state IN ('queued', 'running') AND asset_id > ?1 AND updated_at <= ?2
                     ORDER BY asset_id LIMIT ?3",
                )?;
                stmt.query_map(params![after, now, CHUNK], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?
            };
            let running = running_assets(&tx, JobKind::Ai)?;
            let todo: Vec<i64> = ids
                .iter()
                .copied()
                .filter(|i| !running.contains(i))
                .collect();
            cancel_steps(&tx, &todo, now)?;
            tx.commit()?;
            Ok(ids.last().copied())
        })?;
        match last {
            Some(id) => after = id,
            None => break,
        }
    }
    Ok(())
}
