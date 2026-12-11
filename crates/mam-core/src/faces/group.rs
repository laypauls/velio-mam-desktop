//! 자동 묶기 — 새 얼굴은 인물 대표 벡터와 비교하고, 어디에도 안 맞는 얼굴(미분류)은 주기적으로 서로 묶어 새 인물을 만든다.
//!
//! 규칙: 코사인 >= 설정 임계값(`faces.groupThreshold`, 기본 [`GROUP_THRESHOLD_DEFAULT`](super::GROUP_THRESHOLD_DEFAULT)) 일 때만 같은 사람. `face_rejects` 의 인물에는 절대 넣지 않는다. 이미 인물이 있는 얼굴은
//! (특히 `assign='user'`) 자동으로 옮기지 않는다 — 이 모듈은 `person_id IS NULL` 얼굴만 건드린다.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use mam_db::Priority;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use super::hub::{Centroid, FaceHub, dot, norm_of};
use super::outbox::{AUTO_PRIORITY, bump_changed, person_sets};
use super::person::{create, encode_centroid, refresh_stats};
use super::settings::group_threshold;
use super::store::read_vectors;
use super::types::{FaceError, Result};

/// 자동 묶기에 쓰는 최소 얼굴 품질(`faces.quality`, mam-ai `gate::quality_score` 0..1). 이보다 낮은 얼굴은 저장은 되지만 어떤 인물에도
/// 자동으로 묶이지 않고 미분류로 남는다 (흐리거나 작거나 비스듬한 얼굴이 서로 다른 사람을 한 인물로 합치는 것을 막는다).
/// 저장 관문(mam-ai `gate`)을 통과한 얼굴만 오므로 이 값은 그보다 엄격하다.
pub const GROUP_MIN_QUALITY: f32 = 0.60;
/// 한 번의 미분류 묶기가 보는 얼굴 수 (비교 비용 상한)
pub const GROUP_BATCH: usize = 5_000;
/// 미분류 묶기가 마지막으로 본 `face_id` 를 저장하는 설정 키 — 재시작해도 처음부터 다시 돌지 않는다 (0 = 한 바퀴 끝)
const CURSOR_KEY: &str = "faces.groupCursor";

pub(crate) fn get_cursor(conn: &Connection) -> rusqlite::Result<i64> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            [CURSOR_KEY],
            |r| r.get(0),
        )
        .optional()?;
    Ok(raw
        .and_then(|s| s.trim().parse().ok())
        .filter(|v| *v >= 0)
        .unwrap_or(0))
}

fn set_cursor(conn: &Connection, v: i64) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![CURSOR_KEY, v.to_string()],
    )?;
    Ok(())
}

/// 임계값 이상 중 가장 비슷한 인물 (거부된 인물 제외). `(person_id, cosine)`
pub(crate) fn best_person(
    cents: &[Centroid],
    v: &[f32],
    rejects: &HashSet<i64>,
    threshold: f32,
) -> Option<(i64, f32)> {
    cents
        .iter()
        .filter(|c| !rejects.contains(&c.person_id))
        .map(|c| (c.person_id, c.cosine(v)))
        .filter(|(_, s)| *s >= threshold)
        .max_by(|a, b| a.1.total_cmp(&b.1))
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GroupReport {
    /// 이번에 살펴본 미분류 얼굴 수
    pub examined: usize,
    /// 기존 인물에 들어간 얼굴 수
    pub joined: usize,
    /// 새로 만든 인물 수
    pub new_persons: usize,
    /// 새 인물에 들어간 얼굴 수
    pub grouped: usize,
}

struct Pending {
    face_id: i64,
    asset_id: i64,
    vector: Vec<f32>,
}

/// 미분류 중간 묶음 (탐욕적 중심 묶기)
struct Cluster {
    sum: Vec<f32>,
    members: Vec<usize>,
}

type Row = (i64, i64, String, i64, i64);

impl FaceHub {
    /// 현재 설정된 임계값(없으면 기본값)
    pub fn group_threshold(&self) -> Result<f32> {
        self.read(|c| Ok(group_threshold(c)? as f32))
    }

    /// 설정의 임계값으로 미분류를 묶는다 — 앞으로 묶는 얼굴에만 적용되고 이미 인물에 속한 얼굴은 다시 판정하지 않는다.
    pub fn group_unassigned_configured(self: &Arc<Self>) -> Result<GroupReport> {
        self.group_unassigned(self.group_threshold()?)
    }

    /// 미분류 얼굴(`person_id IS NULL`) 최대 [`GROUP_BATCH`] 개(커서 이후, 끝나면 처음부터)를 묶는다.
    /// **창(window) 한계**: 한 번에 보는 얼굴이 [`GROUP_BATCH`] 개라 같은 창 안의 얼굴끼리만(그리고 기존 인물과) 비교한다. 서로 다른 창에
    /// 있는 미분류 얼굴 둘은 둘 다 인물 대표 벡터에 안 맞는 한 묶이지 않는다. 비교 비용을 O(GROUP_BATCH²) 로 묶으려는 선택이다.
    /// 커서(`faces.groupCursor`)는 DB 에 저장돼 재시작 뒤 이어서 돈다.
    ///
    /// 순서: (1) 기존 인물에 맞으면(거부 제외) 넣고, (2) 나머지끼리 임계값 이상이면 묶어 2개 이상일 때 새 인물을 만든다.
    ///
    /// 인물 지정이 바뀐 자산은 revision + outbox(낮은 우선순위)를 같은 트랜잭션에 남긴다.
    pub fn group_unassigned(self: &Arc<Self>, threshold: f32) -> Result<GroupReport> {
        let hub = Arc::clone(self);
        let now = self.clock.now_ms();
        let _files = self.file_lock.lock().unwrap_or_else(|e| e.into_inner());
        let out = self.write(Priority::Low, move |c| {
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let after = get_cursor(&tx)?;
            let rows: Vec<Row> = {
                let mut stmt = tx.prepare(
                    "SELECT f.face_id, f.asset_id, f.model_id, f.dimension, f.raw_offset
                     FROM faces f WHERE f.person_id IS NULL AND f.face_id > ?1 AND f.quality >= ?3
                     ORDER BY f.face_id LIMIT ?2",
                )?;
                stmt.query_map(params![after, GROUP_BATCH as i64, GROUP_MIN_QUALITY], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })?
                .collect::<rusqlite::Result<_>>()?
            };
            let mut report = GroupReport {
                examined: rows.len(),
                ..GroupReport::default()
            };
            let Some(last) = rows.last().map(|r| r.0) else {
                set_cursor(&tx, 0)?; // 끝까지 봤다 — 다음에는 처음부터
                tx.commit()?;
                return Ok(report);
            };
            let pending = load_vectors(&hub, &rows)?;
            let rejects = load_rejects(&tx, &pending)?;
            let assets: Vec<i64> = pending
                .iter()
                .map(|p| p.asset_id)
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            let before = person_sets(&tx, &assets)?;
            let mut guard = hub.lock_centroids();
            hub.ensure_centroids(&tx, &mut guard)?;
            let cents = guard.as_mut().ok_or(FaceError::Invalid("centroids"))?;
            let mut leftovers: Vec<&Pending> = Vec::new();
            let mut touched: BTreeSet<i64> = BTreeSet::new();
            let none = HashSet::new();
            for p in &pending {
                let rej = rejects.get(&p.face_id).unwrap_or(&none);
                match best_person(cents, &p.vector, rej, threshold) {
                    Some((pid, _)) => {
                        tx.execute(
                            "UPDATE faces SET person_id = ?2 WHERE face_id = ?1 AND person_id IS NULL",
                            params![p.face_id, pid],
                        )?;
                        if let Some(c) = cents.iter_mut().find(|c| c.person_id == pid) {
                            c.add(&p.vector);
                            tx.execute(
                                "UPDATE persons SET centroid = ?2 WHERE person_id = ?1",
                                params![pid, encode_centroid(&c.sum)],
                            )?;
                        }
                        touched.insert(pid);
                        report.joined += 1;
                    }
                    None => leftovers.push(p),
                }
            }
            for cluster in cluster_leftovers(&leftovers, threshold) {
                if cluster.members.len() < 2 {
                    continue;
                }
                let first = leftovers[cluster.members[0]].face_id;
                let pid = create(&tx, now, Some(first))?;
                for &m in &cluster.members {
                    tx.execute(
                        "UPDATE faces SET person_id = ?2 WHERE face_id = ?1 AND person_id IS NULL",
                        params![leftovers[m].face_id, pid],
                    )?;
                }
                tx.execute(
                    "UPDATE persons SET centroid = ?2 WHERE person_id = ?1",
                    params![pid, encode_centroid(&cluster.sum)],
                )?;
                cents.push(Centroid::new(pid, cluster.sum.clone()));
                touched.insert(pid);
                report.new_persons += 1;
                report.grouped += cluster.members.len();
            }
            drop(guard);
            for pid in &touched {
                refresh_stats(&tx, now, *pid)?;
            }
            bump_changed(&tx, now, &before, AUTO_PRIORITY)?;
            set_cursor(&tx, last)?; // 지정 결과와 같은 트랜잭션 — 중간에 죽어도 어긋나지 않는다
            tx.commit()?;
            Ok(report)
        });
        if out.is_err() {
            self.invalidate_centroids();
        }
        out
    }
}

fn load_vectors(hub: &FaceHub, rows: &[Row]) -> Result<Vec<Pending>> {
    let root = hub.vectors_root();
    // 모델·차원별로 읽는다 (다른 모델의 벡터를 같은 묶음에 섞지 않는다 — 가장 많은 쪽만 쓴다)
    let mut by_model: HashMap<(&str, i64), Vec<usize>> = HashMap::new();
    for (i, r) in rows.iter().enumerate() {
        by_model.entry((r.2.as_str(), r.3)).or_default().push(i);
    }
    let mut out = Vec::new();
    if let Some(((model, dim), idx)) = by_model.into_iter().max_by_key(|(_, v)| v.len()) {
        let offsets: Vec<u64> = idx.iter().map(|&i| rows[i].4 as u64).collect();
        let vectors = read_vectors(&root, model, dim as usize, &offsets)?;
        for (i, v) in idx.into_iter().zip(vectors) {
            if let Some(vector) = v {
                out.push(Pending {
                    face_id: rows[i].0,
                    asset_id: rows[i].1,
                    vector,
                });
            }
        }
    }
    out.sort_by_key(|p| p.face_id);
    Ok(out)
}

/// 이 얼굴들의 "이 사람 아님" 목록 (`face_id -> person_id 집합`)
fn load_rejects(conn: &Connection, pending: &[Pending]) -> Result<HashMap<i64, HashSet<i64>>> {
    let ids: Vec<i64> = pending.iter().map(|p| p.face_id).collect();
    let json = serde_json::to_string(&ids).map_err(|_| FaceError::Invalid("ids"))?;
    let mut stmt = conn.prepare(
        "SELECT r.face_id, r.person_id FROM json_each(?1) j
         CROSS JOIN face_rejects r ON r.face_id = j.value",
    )?;
    let mut out: HashMap<i64, HashSet<i64>> = HashMap::new();
    for row in stmt.query_map(params![json], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
    })? {
        let (face, person) = row?;
        out.entry(face).or_default().insert(person);
    }
    Ok(out)
}

/// 탐욕적 중심 묶기: 각 얼굴을 임계값 이상으로 가장 비슷한 묶음의 중심에 넣고, 없으면 새 묶음을 연다.
/// 새 인물은 방금 만들어지므로 거부 기록이 있을 수 없다.
fn cluster_leftovers(items: &[&Pending], threshold: f32) -> Vec<Cluster> {
    let mut clusters: Vec<Cluster> = Vec::new();
    for (i, p) in items.iter().enumerate() {
        let best = clusters
            .iter()
            .enumerate()
            .map(|(ci, c)| {
                let n = norm_of(&c.sum);
                (
                    ci,
                    if n > 0.0 {
                        dot(&c.sum, &p.vector) / n
                    } else {
                        0.0
                    },
                )
            })
            .filter(|(_, s)| *s >= threshold)
            .max_by(|a, b| a.1.total_cmp(&b.1));
        match best {
            Some((ci, _)) => {
                let c = &mut clusters[ci];
                c.sum.iter_mut().zip(&p.vector).for_each(|(a, x)| *a += x);
                c.members.push(i);
            }
            None => clusters.push(Cluster {
                sum: p.vector.clone(),
                members: vec![i],
            }),
        }
    }
    clusters
}
