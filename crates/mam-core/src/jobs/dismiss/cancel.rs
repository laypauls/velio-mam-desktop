//! 대기 작업 삭제 — 종류별 라우팅은 명세 §3. 스냅샷(시작 시 `MAX(job_id)`) 이하의 대기 행만 청크 트랜잭션으로 지운다.

use mam_db::DbPool;
use rusqlite::{Connection, params};

use super::{CHUNK, DismissError, ai, json_ids, mark, running_assets, write};
use crate::jobs::JobKind;

/// 종류의 대기(pending) 작업을 지운다. 지운 `jobs` 행 수 = 팝오버 대기 숫자와 같은 기준. `scan`·`index` 는 `InvalidInput`.
/// 실행 중(running)인 자산의 대기 행·상태는 건드리지 않는다. 일시정지와 무관하다. 0건이면 0 (멱등).
pub fn cancel_pending(pool: &DbPool, now: i64, kind: JobKind) -> Result<u64, DismissError> {
    if matches!(kind, JobKind::Scan | JobKind::Index) {
        return Err(DismissError::InvalidInput("kind"));
    }
    let snapshot: i64 = pool.read(|c| {
        Ok(
            c.query_row("SELECT COALESCE(MAX(job_id), 0) FROM jobs", [], |r| {
                r.get(0)
            }),
        )
    })??;
    cancel_pending_upto(pool, now, kind, snapshot)
}

/// [`cancel_pending`] 의 스냅샷 지정판 — `job_id <= snapshot` 인 대기 행만 지운다 (이후에 들어온 작업은 새 사건이라 남긴다).
pub fn cancel_pending_upto(
    pool: &DbPool,
    now: i64,
    kind: JobKind,
    snapshot: i64,
) -> Result<u64, DismissError> {
    if matches!(kind, JobKind::Scan | JobKind::Index) {
        return Err(DismissError::InvalidInput("kind"));
    }
    let (mut after, mut removed) = (0i64, 0u64);
    loop {
        let (last, n) = write(pool, move |c| chunk(c, now, kind, after, snapshot))?;
        removed += n;
        match last {
            Some(id) => after = id,
            None => break,
        }
    }
    if kind == JobKind::Ai {
        ai::cancel_orphan_steps(pool, now)?;
    }
    Ok(removed)
}

/// 한 청크: (마지막으로 읽은 `job_id`, 지운 행 수). 대기 행이 더 없으면 `None`.
fn chunk(
    c: &mut Connection,
    now: i64,
    kind: JobKind,
    after: i64,
    snapshot: i64,
) -> Result<(Option<i64>, u64), DismissError> {
    let tx = c.transaction()?;
    let rows: Vec<(i64, Option<i64>)> = {
        let mut stmt = tx.prepare_cached(
            "SELECT job_id, asset_id FROM jobs
             WHERE kind = ?1 AND status = 'pending' AND job_id > ?2 AND job_id <= ?3
             ORDER BY job_id LIMIT ?4",
        )?;
        stmt.query_map(params![kind.as_str(), after, snapshot, CHUNK], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?
        .collect::<rusqlite::Result<_>>()?
    };
    let Some(&(last, _)) = rows.last() else {
        return Ok((None, 0));
    };
    let running = running_assets(&tx, kind)?;
    let doomed: Vec<&(i64, Option<i64>)> = rows
        .iter()
        .filter(|(_, a)| a.is_none_or(|a| !running.contains(&a)))
        .collect();
    let assets: Vec<i64> = doomed.iter().filter_map(|(_, a)| *a).collect();
    match kind {
        JobKind::Meta | JobKind::Thumb | JobKind::Hash => {
            mark(&tx, kind.as_str(), "cancelled", &assets, now)?;
        }
        JobKind::Ai => ai::cancel_steps(&tx, &assets, now)?,
        JobKind::Scene => {
            mam_db::scene_cuts::cancel_pending_assets_tx(&tx, &assets, now)
                .map_err(|_| DismissError::InvalidInput("assetIds"))?;
        }
        JobKind::Plugin => cancel_plugin_tasks(&tx, &assets, now)?,
        JobKind::Scan | JobKind::Index => {}
    }
    let job_ids: Vec<i64> = doomed.iter().map(|(j, _)| *j).collect();
    let removed = tx.execute(
        "DELETE FROM jobs WHERE status = 'pending' AND job_id IN (SELECT value FROM json_each(?1))",
        [json_ids(&job_ids)],
    )?;
    tx.commit()?;
    Ok((Some(last), removed as u64))
}

/// 대기 플러그인 작업을 끝난 것으로 닫는다 (`MARK_INACTIVE_SQL` 선례 — 새 revision 이 오면 다시 `pending`).
fn cancel_plugin_tasks(conn: &Connection, ids: &[i64], now: i64) -> rusqlite::Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    conn.execute(
        "UPDATE plugin_tasks SET status = 'done', done_revision = target_revision,
                last_error = 'user_cancelled', updated_at = ?2
         WHERE status = 'pending' AND asset_id IN (SELECT value FROM json_each(?1))",
        params![json_ids(ids), now],
    )?;
    Ok(())
}
