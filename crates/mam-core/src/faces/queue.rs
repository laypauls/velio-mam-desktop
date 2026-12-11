//! 얼굴 작업 등록 — 꺼져 있으면 아무것도 등록하지 않는다. 켤 때 기존 자산 전체, 이후 새 자산, 오프라인·모델 없음으로 건너뛴 자산의
//! 재대기, 실패 재시도, 끌 때 대기분 정리.
//!
//! 상태는 `face_task_state`(자산당 1행), 실행은 `jobs.kind='ai'`(우선순위 [`FACE_JOB_PRIORITY`]). 한 자산의 `ai` 대기 작업은 하나뿐이라
//! (`uq_jobs_pending_asset`) AI 분석 작업이 이미 있으면 같은 작업이 AI 단계 뒤에 얼굴 단계를 처리한다.

use std::sync::Arc;

use mam_db::Priority;
use rusqlite::{OptionalExtension, params};

use super::FACE_JOB_PRIORITY;
use super::hub::FaceHub;
use super::settings::is_enabled;
use super::types::Result;
use crate::jobs::{JobKind, JobQueue, NewJob};

/// 한 번의 쓰기 트랜잭션이 다루는 최대 행 수
const CHUNK: usize = 2_000;
/// 대기열에 둘 얼굴 작업 수 (이보다 많이 한꺼번에 등록하지 않는다 — 대기 상태 행만 늘려 둔다).
/// AI 백그라운드 등록 예산(`sweep_batch` 200 − 대기 중 `ai` 작업 수)을 굶기지 않도록 작게 둔다.
pub const DISPATCH_BATCH: usize = 50;
/// 새 자산 감시 위치를 저장하는 설정 키 (이 값보다 큰 `asset_id` 가 새 자산)
const WATERMARK_KEY: &str = "faces.watermark";

pub struct FaceScheduler {
    hub: Arc<FaceHub>,
    queue: Arc<JobQueue>,
}

impl FaceScheduler {
    pub fn new(hub: Arc<FaceHub>, queue: Arc<JobQueue>) -> Self {
        Self { hub, queue }
    }

    pub fn hub(&self) -> &Arc<FaceHub> {
        &self.hub
    }

    fn enabled(&self) -> Result<bool> {
        self.hub.read(|c| Ok(is_enabled(c)?))
    }

    fn enqueue_job(&self, asset_id: i64) -> Result<()> {
        self.queue.enqueue(NewJob {
            kind: Some(JobKind::Ai),
            asset_id: Some(asset_id),
            priority: Some(FACE_JOB_PRIORITY),
            ..NewJob::default()
        })?;
        Ok(())
    }

    /// 새 자산 한 개 등록 (꺼져 있거나 이미 상태 행이 있으면 0). 등록했으면 1.
    pub fn enqueue_new_asset(&self, asset_id: i64) -> Result<usize> {
        if !self.enabled()? {
            return Ok(0);
        }
        let now = self.hub.clock.now_ms();
        let n = self.hub.write(Priority::Low, move |c| {
            Ok(c.execute(
                "INSERT OR IGNORE INTO face_task_state (asset_id, state, updated_at)
                 SELECT asset_id, 'queued', ?2 FROM media_assets
                 WHERE asset_id = ?1 AND status = 'active' AND media_type = 'image'",
                params![asset_id, now],
            )?)
        })?;
        if n > 0 {
            self.enqueue_job(asset_id)?;
        }
        Ok(n)
    }

    /// 켤 때: 상태 행이 없는 활성 이미지 전체를 `queued` 로 만든다 (청크 단위 트랜잭션, 멱등). 새 자산 감시 위치를 현재 최대값으로 옮긴다.
    /// 꺼져 있으면 0. 만든 행 수를 돌려준다. 실제 작업 등록은 [`Self::dispatch`] 가 예산만큼 한다.
    pub fn enqueue_existing(&self) -> Result<usize> {
        if !self.enabled()? {
            return Ok(0);
        }
        let now = self.hub.clock.now_ms();
        let upper: i64 = self.hub.write(Priority::Low, move |c| {
            let max: i64 = c.query_row(
                "SELECT COALESCE(MAX(asset_id), 0) FROM media_assets",
                [],
                |r| r.get(0),
            )?;
            set_watermark(c, max)?;
            Ok(max)
        })?;
        let mut after = 0i64;
        let mut total = 0usize;
        loop {
            let (n, last) = self.hub.write(Priority::Low, move |c| {
                let tx = c.transaction()?;
                let ids: Vec<i64> = {
                    let mut stmt = tx.prepare_cached(
                        "SELECT a.asset_id FROM media_assets a
                         WHERE a.asset_id > ?1 AND a.asset_id <= ?2 AND a.status = 'active'
                           AND a.media_type = 'image'
                           AND NOT EXISTS (SELECT 1 FROM face_task_state s WHERE s.asset_id = a.asset_id)
                         ORDER BY a.asset_id LIMIT ?3",
                    )?;
                    stmt.query_map(params![after, upper, CHUNK as i64], |r| r.get(0))?
                        .collect::<rusqlite::Result<_>>()?
                };
                {
                    let mut ins = tx.prepare_cached(
                        "INSERT OR IGNORE INTO face_task_state (asset_id, state, updated_at)
                         VALUES (?1, 'queued', ?2)",
                    )?;
                    for id in &ids {
                        ins.execute(params![id, now])?;
                    }
                }
                tx.commit()?;
                Ok((ids.len(), ids.last().copied()))
            })?;
            total += n;
            match last {
                Some(l) if n == CHUNK => after = l,
                _ => return Ok(total),
            }
        }
    }

    /// 감시 위치 뒤의 새 자산을 `queued` 로 만든다 (켜져 있을 때만). 등록한 수를 돌려준다.
    pub fn enqueue_new_since_watermark(&self) -> Result<usize> {
        if !self.enabled()? {
            return Ok(0);
        }
        let now = self.hub.clock.now_ms();
        self.hub.write(Priority::Low, move |c| {
            let tx = c.transaction()?;
            let mark = get_watermark(&tx)?;
            let (n, top): (usize, i64) = {
                let ids: Vec<i64> = {
                    let mut stmt = tx.prepare_cached(
                        "SELECT asset_id FROM media_assets WHERE asset_id > ?1 ORDER BY asset_id LIMIT ?2",
                    )?;
                    stmt.query_map(params![mark, CHUNK as i64], |r| r.get(0))?
                        .collect::<rusqlite::Result<_>>()?
                };
                let mut added = 0;
                for id in &ids {
                    added += tx.execute(
                        "INSERT OR IGNORE INTO face_task_state (asset_id, state, updated_at)
                         SELECT asset_id, 'queued', ?2 FROM media_assets
                         WHERE asset_id = ?1 AND status = 'active' AND media_type = 'image'",
                        params![id, now],
                    )?;
                }
                (added, ids.last().copied().unwrap_or(mark))
            };
            set_watermark(&tx, top)?;
            tx.commit()?;
            Ok(n)
        })
    }

    /// 대기(`queued`)·실행 중(`running`, 비정상 종료로 남은 것 포함)인데 작업이 없는 자산에 작업을 등록한다 — 대기열에 쌓이는 수를 [`DISPATCH_BATCH`] 로 묶는다.
    /// 꺼져 있으면 0. 등록 요청한 수를 돌려준다 (이미 있는 작업과 합쳐진 것 포함).
    pub fn dispatch(&self) -> Result<usize> {
        if !self.enabled()? {
            return Ok(0);
        }
        let ids: Vec<i64> = self.hub.read(|c| {
            let pending: i64 = c.query_row(
                "SELECT COUNT(*) FROM jobs WHERE kind = 'ai' AND status = 'pending' AND priority = ?1",
                [FACE_JOB_PRIORITY],
                |r| r.get(0),
            )?;
            let budget = DISPATCH_BATCH.saturating_sub(usize::try_from(pending).unwrap_or(usize::MAX));
            if budget == 0 {
                return Ok(Vec::new());
            }
            let mut stmt = c.prepare_cached(
                "SELECT s.asset_id FROM face_task_state s
                 WHERE s.state IN ('queued', 'running')
                   AND NOT EXISTS (SELECT 1 FROM jobs j WHERE j.kind = 'ai' AND j.asset_id = s.asset_id
                                   AND j.status IN ('pending', 'running'))
                 ORDER BY s.asset_id LIMIT ?1",
            )?;
            Ok(stmt
                .query_map([budget as i64], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?)
        })?;
        for id in &ids {
            self.enqueue_job(*id)?;
        }
        Ok(ids.len())
    }

    /// 건너뛴 자산을 다시 대기시킨다: 원본이 다시 온라인이 된 `source_unavailable`(과 디스크가 DB 와 달라 미뤘던 `source_changed`), 모델이 준비된 `model_missing`
    /// (`models_ready`). 꺼져 있으면 0. 바꾼 행 수를 돌려준다.
    pub fn requeue_waiting(&self, models_ready: bool) -> Result<usize> {
        if !self.enabled()? {
            return Ok(0);
        }
        let now = self.hub.clock.now_ms();
        self.hub.write(Priority::Low, move |c| {
            let mut changed = c.execute(
                "UPDATE face_task_state SET state = 'queued', error_code = NULL, attempts = 0, updated_at = ?1
                 WHERE asset_id IN (
                   SELECT s.asset_id FROM face_task_state s
                   CROSS JOIN file_locations l ON l.asset_id = s.asset_id AND l.detached_at IS NULL AND l.presence = 'present'
                   CROSS JOIN volumes v ON v.volume_id = l.volume_id AND v.availability = 'online'
                   WHERE s.state = 'skipped'
                     AND s.error_code IN ('source_unavailable', 'source_changed') LIMIT ?2)",
                params![now, CHUNK as i64],
            )?;
            if models_ready {
                changed += c.execute(
                    "UPDATE face_task_state SET state = 'queued', error_code = NULL, attempts = 0, updated_at = ?1
                     WHERE asset_id IN (SELECT asset_id FROM face_task_state
                                        WHERE state = 'skipped' AND error_code = 'model_missing' LIMIT ?2)",
                    params![now, CHUNK as i64],
                )?;
            }
            Ok(changed)
        })
    }

    /// 실패한 자산을 다시 대기시킨다 (수동 재시도). 꺼져 있으면 0.
    pub fn retry_failed(&self) -> Result<usize> {
        if !self.enabled()? {
            return Ok(0);
        }
        let now = self.hub.clock.now_ms();
        self.hub.write(Priority::Low, move |c| {
            Ok(c.execute(
                "UPDATE face_task_state SET state = 'queued', error_code = NULL, attempts = 0, updated_at = ?1
                 WHERE state = 'failed'",
                [now],
            )?)
        })
    }

    /// 끄거나 모두 삭제할 때: 대기·실행 중 상태 행과, 그 때문에만 있던 대기 `ai` 작업을 지운다 (청크 단위, 멱등).
    /// 이미 끝난 결과(`done`)·실패·건너뜀 행은 그대로다. 지운 상태 행 수를 돌려준다.
    pub fn cancel_pending(&self) -> Result<usize> {
        let mut total = 0;
        loop {
            let n = self.hub.write(Priority::Low, move |c| {
                let tx = c.transaction()?;
                let ids: Vec<i64> = {
                    let mut stmt = tx.prepare_cached(
                        "SELECT asset_id FROM face_task_state WHERE state IN ('queued', 'running') LIMIT ?1",
                    )?;
                    stmt.query_map([CHUNK as i64], |r| r.get(0))?
                        .collect::<rusqlite::Result<_>>()?
                };
                let json = serde_json::to_string(&ids).map_err(|_| super::FaceError::Invalid("ids"))?;
                tx.execute(
                    "DELETE FROM jobs WHERE kind = 'ai' AND status = 'pending'
                       AND asset_id IN (SELECT value FROM json_each(?1))
                       AND NOT EXISTS (SELECT 1 FROM ai_task_state a WHERE a.asset_id = jobs.asset_id
                                       AND a.state IN ('queued', 'running'))",
                    [&json],
                )?;
                tx.execute(
                    "DELETE FROM face_task_state WHERE asset_id IN (SELECT value FROM json_each(?1))
                       AND state IN ('queued', 'running')",
                    [&json],
                )?;
                tx.commit()?;
                Ok(ids.len())
            })?;
            total += n;
            if n < CHUNK {
                return Ok(total);
            }
        }
    }
}

fn get_watermark(conn: &rusqlite::Connection) -> Result<i64> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            [WATERMARK_KEY],
            |r| r.get(0),
        )
        .optional()?;
    Ok(raw.and_then(|s| s.trim().parse().ok()).unwrap_or(0))
}

fn set_watermark(conn: &rusqlite::Connection, v: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![WATERMARK_KEY, v.to_string()],
    )?;
    Ok(())
}
