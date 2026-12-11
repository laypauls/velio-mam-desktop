//! 인물 행 보조 — 대표 벡터 인코딩, 통계 갱신, 다시 계산, 빈 인물 정리.

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, params};

use super::hub::FaceHub;
use super::store::read_vectors;
use super::types::Result;

pub(crate) fn encode_centroid(sum: &[f32]) -> Vec<u8> {
    sum.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// 길이가 4 의 배수가 아니면 남는 바이트는 버린다 (손상된 BLOB 이 패닉을 만들지 않게).
pub(crate) fn decode_centroid(blob: &[u8]) -> Vec<f32> {
    blob.chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

pub(crate) fn create(conn: &Connection, now: i64, cover_face: Option<i64>) -> Result<i64> {
    conn.execute(
        "INSERT INTO persons (name, cover_face_id, created_at, updated_at) VALUES (NULL, ?1, ?2, ?2)",
        params![cover_face, now],
    )?;
    Ok(conn.last_insert_rowid())
}

/// 얼굴·자산 수를 `faces` 에서 다시 센다 (인덱스 `(person_id, asset_id)` 범위 스캔). 얼굴이 없으면 인물 행을 지운다.
/// 지웠으면 `false`.
pub(crate) fn refresh_stats(conn: &Connection, now: i64, person_id: i64) -> Result<bool> {
    let (faces, assets): (i64, i64) = conn.query_row(
        "SELECT COUNT(*), COUNT(DISTINCT asset_id) FROM faces WHERE person_id = ?1",
        [person_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if faces == 0 {
        conn.execute("DELETE FROM persons WHERE person_id = ?1", [person_id])?;
        return Ok(false);
    }
    conn.execute(
        "UPDATE persons SET face_count = ?2, asset_count = ?3, updated_at = ?4,
           cover_face_id = COALESCE((SELECT face_id FROM faces WHERE face_id = persons.cover_face_id AND person_id = ?1),
                                    (SELECT face_id FROM faces WHERE person_id = ?1 ORDER BY quality DESC, face_id LIMIT 1))
         WHERE person_id = ?1",
        params![person_id, faces, assets, now],
    )?;
    Ok(true)
}

/// 구성원 벡터를 파일에서 다시 읽어 대표 벡터를 새로 만들고 통계를 갱신한다 (병합·분리·이동·거부 뒤).
/// 벡터를 읽을 수 없는 얼굴은 대표 벡터에서 빠진다. 얼굴이 없으면 인물 행을 지우고 `false`.
pub(crate) fn recompute(
    hub: &FaceHub,
    conn: &Connection,
    now: i64,
    person_id: i64,
) -> Result<bool> {
    if !refresh_stats(conn, now, person_id)? {
        return Ok(false);
    }
    let mut stmt =
        conn.prepare("SELECT model_id, dimension, raw_offset FROM faces WHERE person_id = ?1")?;
    let rows: Vec<(String, i64, i64)> = stmt
        .query_map([person_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    drop(stmt);
    // 모델·차원별로 묶는다 (다른 모델의 벡터를 섞지 않는다 — 가장 많은 쪽의 합만 대표 벡터로 쓴다)
    let mut groups: HashMap<(String, i64), Vec<u64>> = HashMap::new();
    for (model, dim, off) in rows {
        groups.entry((model, dim)).or_default().push(off as u64);
    }
    let best = groups.into_iter().max_by_key(|(_, v)| v.len());
    let mut sum: Option<Vec<f32>> = None;
    if let Some(((model, dim), offsets)) = best {
        let vectors = read_vectors(&hub.vectors_root(), &model, dim as usize, &offsets)?;
        let mut acc = vec![0f32; dim as usize];
        let mut n = 0;
        for v in vectors.into_iter().flatten() {
            acc.iter_mut().zip(&v).for_each(|(a, x)| *a += x);
            n += 1;
        }
        if n > 0 {
            sum = Some(acc);
        }
    }
    conn.execute(
        "UPDATE persons SET centroid = ?2 WHERE person_id = ?1",
        params![person_id, sum.as_deref().map(encode_centroid)],
    )?;
    Ok(true)
}

/// 이 인물이 있는가
pub(crate) fn exists(conn: &Connection, person_id: i64) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM persons WHERE person_id = ?1",
            [person_id],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

impl FaceHub {
    /// 저장된 인물 통계(얼굴·자산 수)가 실제와 다른 인물을 최대 `limit` 개 다시 계산한다 — 자산 삭제 정리(`purge`)가 얼굴 행을 지운 뒤 등.
    /// 얼굴이 없어진 인물은 지운다. 바로잡은 인물 수를 돌려준다.
    pub fn reconcile(self: &std::sync::Arc<Self>, limit: usize) -> Result<usize> {
        let hub = std::sync::Arc::clone(self);
        let now = self.clock.now_ms();
        let out = self.write(mam_db::Priority::Low, move |c| {
            let tx = c.transaction()?;
            let ids: Vec<i64> = {
                let mut stmt = tx.prepare(
                    "SELECT p.person_id FROM persons p
                     LEFT JOIN (SELECT person_id, COUNT(*) AS n, COUNT(DISTINCT asset_id) AS a
                                FROM faces WHERE person_id IS NOT NULL GROUP BY person_id) f
                       ON f.person_id = p.person_id
                     WHERE COALESCE(f.n, 0) <> p.face_count OR COALESCE(f.a, 0) <> p.asset_count
                     LIMIT ?1",
                )?;
                stmt.query_map([limit as i64], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?
            };
            for id in &ids {
                recompute(&hub, &tx, now, *id)?;
            }
            tx.commit()?;
            Ok(ids.len())
        });
        self.invalidate_centroids();
        out
    }

    /// 가장 큰 `face_id` (없으면 0) — 기본키 끝 한 건
    pub fn max_face_id(&self) -> Result<i64> {
        self.read(|c| {
            Ok(
                c.query_row("SELECT COALESCE(MAX(face_id), 0) FROM faces", [], |r| {
                    r.get(0)
                })?,
            )
        })
    }

    /// 미분류 묶기가 아직 한 바퀴를 다 돌지 않았다 (저장된 커서가 끝이 아니다)
    pub fn group_in_progress(&self) -> Result<bool> {
        self.read(|c| Ok(super::group::get_cursor(c)? != 0))
    }
}
