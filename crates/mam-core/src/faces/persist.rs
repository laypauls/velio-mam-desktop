//! 분석 결과 저장 — 벡터 파일 추가(fsync) -> 한 트랜잭션: 얼굴 행 + 자동 인물 지정 + 조각 + 상태 `done` + revision/outbox.

use std::collections::BTreeSet;
use std::sync::Arc;

use mam_db::Priority;
use rusqlite::{OptionalExtension, TransactionBehavior, params};

use super::analyzer::{FoundFace, ModelInfo};
use super::group::{GROUP_MIN_QUALITY, best_person};
use super::hub::FaceHub;
use super::outbox::{AUTO_PRIORITY, bump_changed, person_sets};
use super::person::{encode_centroid, recompute, refresh_stats};
use super::settings::is_enabled;
use super::store::{append_vectors, remove_crops, write_crop};
use super::types::{FaceError, Result};
use crate::purge::asset_is_active;

/// 저장 결과
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Persisted {
    /// 저장한 얼굴 수 (취소·비활성이면 0)
    pub faces: usize,
    /// 그중 기존 인물에 자동 지정된 수
    pub assigned: usize,
    /// 상태가 이미 사라졌거나(꺼짐·모두 삭제) 자산이 비활성이라 아무것도 쓰지 않았다
    pub discarded: bool,
}

impl FaceHub {
    /// 자산의 얼굴을 통째로 교체한다 (같은 자산을 다시 처리해도 결과가 같다 — 멱등). 사용자 판단이 걸린 옛 얼굴도 함께 지워진다.
    pub fn persist(
        self: &Arc<Self>,
        asset_id: i64,
        model: &ModelInfo,
        found: Vec<FoundFace>,
        threshold: f32,
    ) -> Result<Persisted> {
        for f in &found {
            if f.embedding.len() != model.dimension || !f.embedding.iter().all(|x| x.is_finite()) {
                return Err(FaceError::Invalid("embedding"));
            }
        }
        let _files = self.file_lock.lock().unwrap_or_else(|e| e.into_inner());
        // 벡터 파일을 건드리기 전에 확인한다 — 끄거나 모두 삭제한 뒤 늦게 끝난 작업이 파일을 되살리지 않게 (삭제도 같은 잠금을 쓴다)
        let alive = self.read(|c| {
            Ok(is_enabled(c)?
                && c.query_row(
                    "SELECT EXISTS (SELECT 1 FROM face_task_state WHERE asset_id = ?1 AND state IN ('queued', 'running'))",
                    [asset_id],
                    |r| r.get::<_, bool>(0),
                )?)
        })?;
        if !alive {
            return Ok(Persisted {
                discarded: true,
                ..Persisted::default()
            });
        }
        let vectors: Vec<Vec<f32>> = found.iter().map(|f| f.embedding.clone()).collect();
        let offsets = if vectors.is_empty() {
            Vec::new()
        } else {
            append_vectors(
                &self.vectors_root(),
                &model.model_id,
                model.dimension,
                &vectors,
            )?
        };
        let (hub, model) = (Arc::clone(self), model.clone());
        let now = self.clock.now_ms();
        let out = self.write(Priority::Low, move |c| {
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let waiting: bool = tx
                .query_row(
                    "SELECT state IN ('queued', 'running') FROM face_task_state WHERE asset_id = ?1",
                    [asset_id],
                    |r| r.get(0),
                )
                .optional()?
                .unwrap_or(false);
            if !waiting || !asset_is_active(&tx, asset_id)? {
                return Ok(Persisted {
                    discarded: true,
                    ..Persisted::default()
                });
            }
            let before = person_sets(&tx, &[asset_id])?;
            let old_people: BTreeSet<i64> = {
                let mut stmt = tx.prepare(
                    "SELECT DISTINCT person_id FROM faces WHERE asset_id = ?1 AND person_id IS NOT NULL",
                )?;
                stmt.query_map([asset_id], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?
            };
            tx.execute("DELETE FROM faces WHERE asset_id = ?1", [asset_id])?;
            remove_crops(&hub.cache_root, asset_id);

            let mut guard = hub.lock_centroids();
            hub.ensure_centroids(&tx, &mut guard)?;
            let mut assigned = 0;
            let mut touched: BTreeSet<i64> = BTreeSet::new();
            let no_rejects = std::collections::HashSet::new();
            for (f, off) in found.iter().zip(&offsets) {
                tx.execute(
                    "INSERT INTO faces (asset_id, frame_ms, bbox_x, bbox_y, bbox_w, bbox_h, det_score, quality,
                                        model_id, model_version, dimension, raw_offset, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                    params![
                        asset_id,
                        f.frame_ms,
                        f.bbox[0],
                        f.bbox[1],
                        f.bbox[2],
                        f.bbox[3],
                        f.det_score,
                        f.quality,
                        model.model_id,
                        model.model_version,
                        model.dimension as i64,
                        *off as i64,
                        now
                    ],
                )?;
                let face_id = tx.last_insert_rowid();
                write_crop(&hub.cache_root, asset_id, face_id, &f.crop_webp)?;
                let cents = guard.as_mut().ok_or(FaceError::Invalid("centroids"))?;
                // 품질이 낮은 얼굴은 저장만 하고 인물에 묶지 않는다 (미분류)
                let candidate = (f.quality >= GROUP_MIN_QUALITY)
                    .then(|| best_person(cents, &f.embedding, &no_rejects, threshold))
                    .flatten();
                if let Some((pid, _)) = candidate {
                    tx.execute(
                        "UPDATE faces SET person_id = ?2 WHERE face_id = ?1",
                        params![face_id, pid],
                    )?;
                    if let Some(c) = cents.iter_mut().find(|c| c.person_id == pid) {
                        c.add(&f.embedding);
                        tx.execute(
                            "UPDATE persons SET centroid = ?2 WHERE person_id = ?1",
                            params![pid, encode_centroid(&c.sum)],
                        )?;
                    }
                    touched.insert(pid);
                    assigned += 1;
                }
            }
            drop(guard);
            // 옛 얼굴이 빠진 인물은 파일에서 대표 벡터를 다시 만든다 (캐시도 비운다)
            let lost: Vec<i64> = old_people.difference(&touched).copied().collect();
            for pid in &lost {
                recompute(&hub, &tx, now, *pid)?;
            }
            for pid in touched.iter().filter(|p| old_people.contains(p)) {
                recompute(&hub, &tx, now, *pid)?;
            }
            for pid in touched.iter().filter(|p| !old_people.contains(p)) {
                refresh_stats(&tx, now, *pid)?;
            }
            if !lost.is_empty() || !old_people.is_empty() {
                hub.invalidate_centroids();
            }
            tx.execute(
                "UPDATE face_task_state SET state = 'done', model_version = ?2, error_code = NULL,
                   face_count = ?3, updated_at = ?4 WHERE asset_id = ?1",
                params![asset_id, model.model_version, found.len() as i64, now],
            )?;
            bump_changed(&tx, now, &before, AUTO_PRIORITY)?;
            tx.commit()?;
            Ok(Persisted {
                faces: found.len(),
                assigned,
                discarded: false,
            })
        });
        if out.is_err() {
            self.invalidate_centroids(); // 롤백된 쓰기가 캐시에 남기지 않게
        }
        out
    }
}
