//! 시작 시 정합성 점검 — DB 의 `faces.raw_offset`·`dimension` 이 현재 벡터 파일에 맞는지 본다.
//!
//! DB 만 백업에서 복원하면(벡터 파일·조각은 백업 대상이 아니다) 파일이 없거나 짧거나 다른 모델의 것일 수 있다. 그런 얼굴 행은 읽으면 쓰레기
//! 벡터가 되므로 **지운다** (얼굴 조각 폴더도). 영향받은 자산은 얼굴 인식이 켜져 있으면 `queued` 로 되돌려 다시 처리하고, 꺼져 있으면
//! 상태 행을 지워 다음에 켤 때 다시 등록되게 한다. 인물 통계·대표 벡터는 다시 계산하고, 인물 지정이 바뀐 자산은 색인 이벤트를 남긴다.

use std::collections::BTreeSet;
use std::sync::Arc;

use mam_db::Priority;
use rusqlite::{TransactionBehavior, params};

use super::hub::FaceHub;
use super::outbox::{AUTO_PRIORITY, bump_changed, person_sets};
use super::person::recompute;
use super::settings::is_enabled;
use super::store::{MAX_DIM, model_file_len, remove_crops};
use super::types::{FaceError, Result};

const CHUNK: usize = 500;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VerifyReport {
    /// 지운 얼굴 행 수
    pub faces: usize,
    /// 영향받은 자산 수
    pub assets: usize,
    /// 다시 대기시킨 자산 수 (얼굴 인식이 켜져 있을 때)
    pub requeued: usize,
}

/// 파일 길이에 맞지 않는 (모델, 차원) 묶음
struct BadGroup {
    model_id: String,
    dimension: i64,
    /// 이 길이 안에 들어오는 레코드는 유효하다 (`None` = 묶음 전체가 무효 — 모델 ID·차원이 이상하다)
    valid_len: Option<u64>,
}

impl FaceHub {
    /// 얼굴 행이 벡터 파일 밖을 가리키면 그 자산의 얼굴을 지우고 다시 대기시킨다. 멱등.
    pub fn verify_vectors(self: &Arc<Self>) -> Result<VerifyReport> {
        let groups: Vec<(String, i64, i64)> = self.read(|c| {
            let mut stmt = c.prepare(
                "SELECT model_id, dimension, MAX(raw_offset) FROM faces GROUP BY model_id, dimension",
            )?;
            Ok(stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<rusqlite::Result<_>>()?)
        })?;
        let root = self.vectors_root();
        let mut bad = Vec::new();
        for (model_id, dimension, max_off) in groups {
            let dim_ok = usize::try_from(dimension).is_ok_and(|d| (1..=MAX_DIM).contains(&d));
            let len = dim_ok.then(|| model_file_len(&root, &model_id)).flatten();
            let rec = (dimension.max(1) as u64) * 2;
            match len {
                Some(l) if dim_ok && (max_off as u64).saturating_add(rec) <= l => {}
                Some(l) if dim_ok => bad.push(BadGroup {
                    model_id,
                    dimension,
                    valid_len: Some(l),
                }),
                _ => bad.push(BadGroup {
                    model_id,
                    dimension,
                    valid_len: if dim_ok { Some(0) } else { None },
                }),
            }
        }
        let mut report = VerifyReport::default();
        if bad.is_empty() {
            return Ok(report);
        }
        let _files = self.file_lock.lock().unwrap_or_else(|e| e.into_inner());
        let enabled = self.read(|c| Ok(is_enabled(c)?))?;
        loop {
            let hub = Arc::clone(self);
            let groups: Vec<(String, i64, Option<u64>)> = bad
                .iter()
                .map(|g| (g.model_id.clone(), g.dimension, g.valid_len))
                .collect();
            let now = self.clock.now_ms();
            let (faces, assets) = self.write(Priority::Low, move |c| {
                let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let mut affected: BTreeSet<i64> = BTreeSet::new();
                for (model, dim, valid_len) in &groups {
                    let rec = (*dim).max(1) * 2;
                    let limit = valid_len.map_or(0, |l| l as i64);
                    let mut stmt = tx.prepare(
                        "SELECT DISTINCT asset_id FROM faces WHERE model_id = ?1 AND dimension = ?2
                           AND (?3 OR raw_offset + ?4 > ?5) LIMIT ?6",
                    )?;
                    let ids = stmt.query_map(
                        params![model, dim, valid_len.is_none(), rec, limit, CHUNK as i64],
                        |r| r.get::<_, i64>(0),
                    )?;
                    for id in ids {
                        affected.insert(id?);
                        if affected.len() >= CHUNK {
                            break;
                        }
                    }
                }
                if affected.is_empty() {
                    return Ok((0usize, Vec::new()));
                }
                let ids: Vec<i64> = affected.into_iter().collect();
                let json = serde_json::to_string(&ids).map_err(|_| FaceError::Invalid("ids"))?;
                let before = person_sets(&tx, &ids)?;
                let people: Vec<i64> = {
                    let mut stmt = tx.prepare(
                        "SELECT DISTINCT f.person_id FROM json_each(?1) j CROSS JOIN faces f ON f.asset_id = j.value
                         WHERE f.person_id IS NOT NULL",
                    )?;
                    stmt.query_map([&json], |r| r.get(0))?
                        .collect::<rusqlite::Result<_>>()?
                };
                let n = tx.execute(
                    "DELETE FROM faces WHERE asset_id IN (SELECT value FROM json_each(?1))",
                    [&json],
                )?;
                if enabled {
                    tx.execute(
                        "INSERT INTO face_task_state (asset_id, state, updated_at)
                         SELECT value, 'queued', ?2 FROM json_each(?1) WHERE 1
                         ON CONFLICT (asset_id) DO UPDATE SET state = 'queued', error_code = NULL,
                           attempts = 0, face_count = 0, updated_at = excluded.updated_at",
                        params![json, now],
                    )?;
                } else {
                    tx.execute(
                        "DELETE FROM face_task_state WHERE asset_id IN (SELECT value FROM json_each(?1))",
                        [&json],
                    )?;
                }
                for p in people {
                    recompute(&hub, &tx, now, p)?;
                }
                bump_changed(&tx, now, &before, AUTO_PRIORITY)?;
                tx.commit()?;
                Ok((n, ids))
            })?;
            if assets.is_empty() {
                break;
            }
            for id in &assets {
                remove_crops(&self.cache_root, *id);
            }
            report.faces += faces;
            report.assets += assets.len();
            if enabled {
                report.requeued += assets.len();
            }
        }
        self.invalidate_centroids();
        Ok(report)
    }
}
