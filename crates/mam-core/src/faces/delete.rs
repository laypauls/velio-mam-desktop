//! 인물 데이터 모두 삭제 — DB 행(얼굴·인물·거부·작업 상태) + 벡터 파일 + 얼굴 조각 캐시를 지우고 기능을 끈다.
//! 원본 미디어는 건드리지 않는다. 인물 id 가 색인돼 있던 자산은 재색인 이벤트를 남긴다 (같은 트랜잭션, 청크 단위).
//! 이전 백업(`pre_reset`·예약 백업) 안의 얼굴 데이터는 지우지 않는다 (백업 복원 무결성).

use std::sync::Arc;

use mam_db::Priority;

use super::hub::FaceHub;
use super::outbox::{AUTO_PRIORITY, bump_changed, person_sets};
use super::queue::FaceScheduler;
use super::settings::set_enabled;
use super::store::{remove_all_crops, remove_vectors};
use super::types::{FaceError, Result};

const CHUNK: usize = 2_000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DeleteReport {
    pub faces: usize,
    pub persons: usize,
    /// 재색인 이벤트를 남긴 자산 수
    pub reindexed_assets: usize,
}

impl FaceHub {
    /// 모두 삭제 + 끄기. 멱등 (두 번 불러도 안전).
    pub fn delete_all(self: &Arc<Self>, scheduler: &FaceScheduler) -> Result<DeleteReport> {
        // 1) 끄고 대기분을 치운다 — 실행 중인 작업은 저장 직전에 이 상태를 보고 결과를 버린다
        let now = self.clock.now_ms();
        self.write(Priority::High, move |c| {
            set_enabled(c, false)?;
            Ok(())
        })?;
        scheduler.cancel_pending()?;
        // 2) 파일 쓰기와 겹치지 않게 잠그고 행·파일을 지운다
        let _files = self.file_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut report = DeleteReport::default();
        loop {
            let (n, reindexed) = self.write(Priority::Low, move |c| {
                let tx = c.transaction()?;
                let ids: Vec<i64> = {
                    let mut stmt =
                        tx.prepare_cached("SELECT DISTINCT asset_id FROM faces LIMIT ?1")?;
                    stmt.query_map([CHUNK as i64], |r| r.get(0))?
                        .collect::<rusqlite::Result<_>>()?
                };
                if ids.is_empty() {
                    return Ok((0, 0));
                }
                let before = person_sets(&tx, &ids)?;
                let json = serde_json::to_string(&ids).map_err(|_| FaceError::Invalid("ids"))?;
                let n = tx.execute(
                    "DELETE FROM faces WHERE asset_id IN (SELECT value FROM json_each(?1))",
                    [&json],
                )?;
                let bumped = bump_changed(&tx, now, &before, AUTO_PRIORITY)?;
                tx.commit()?;
                Ok((n, bumped))
            })?;
            report.faces += n;
            report.reindexed_assets += reindexed;
            if n == 0 {
                break;
            }
        }
        report.persons = self.write(Priority::Low, move |c| {
            let tx = c.transaction()?;
            tx.execute("DELETE FROM face_rejects", [])?;
            let n = tx.execute("DELETE FROM persons", [])?;
            tx.execute(
                "DELETE FROM settings WHERE key IN ('faces.watermark', 'faces.groupCursor')",
                [],
            )?;
            tx.commit()?;
            Ok(n)
        })?;
        loop {
            let n = self.write(Priority::Low, move |c| {
                Ok(c.execute(
                    "DELETE FROM face_task_state WHERE asset_id IN
                       (SELECT asset_id FROM face_task_state LIMIT ?1)",
                    [CHUNK as i64],
                )?)
            })?;
            if n == 0 {
                break;
            }
        }
        remove_vectors(&self.vectors_root())?;
        remove_all_crops(&self.cache_root)?;
        self.invalidate_centroids();
        Ok(report)
    }
}
