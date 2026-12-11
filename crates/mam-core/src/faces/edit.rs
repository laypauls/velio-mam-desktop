//! 사용자 편집 — 이름·병합·분리·이동·"이 사람 아님". 모두 높은 우선순위 쓰기 한 트랜잭션이며, 얼굴을 옮기면 `assign='user'` 로
//! 기록해 자동 묶기가 되돌리지 않게 한다. 인물 구성이 바뀐 자산은 revision + `search_outbox`(사용자 편집 우선순위)를 같은 트랜잭션에 남긴다.
//! 이름은 색인에 들어가지 않으므로 이름 변경은 revision 을 올리지 않는다.

use std::collections::BTreeSet;
use std::sync::Arc;

use mam_db::Priority;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use unicode_normalization::UnicodeNormalization;

use super::hub::FaceHub;
use super::outbox::{USER_PRIORITY, bump_changed, person_sets};
use super::person::{create, exists, recompute};
use super::types::{FaceError, MAX_FACE_IDS, MAX_NAME_CHARS, MAX_PERSON_IDS, Result};

/// 편집 결과
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EditOutcome {
    /// 만들어졌거나 대상이 된 인물 (분리 = 새 인물, 병합·이동 = 대상 인물)
    pub person_id: Option<i64>,
    /// 인물 지정이 바뀐 얼굴 수
    pub faces: usize,
    /// 색인을 다시 해야 해서 revision 을 올린 자산 수
    pub assets: usize,
}

/// 이름 정제: trim + NFC, 1..=100자, 제어 문자 없음. 빈 이름은 `Ok(None)` (이름 지우기).
fn clean_name(raw: &str) -> Result<Option<String>> {
    let name: String = raw.trim().nfc().collect();
    if name.is_empty() {
        return Ok(None);
    }
    if name.chars().count() > MAX_NAME_CHARS || name.chars().any(char::is_control) {
        return Err(FaceError::Invalid("name"));
    }
    Ok(Some(name))
}

fn dedup(ids: &[i64], max: usize, field: &'static str) -> Result<Vec<i64>> {
    if ids.is_empty() || ids.len() > max || ids.iter().any(|id| *id <= 0) {
        return Err(FaceError::Invalid(field));
    }
    let mut seen = std::collections::HashSet::new();
    Ok(ids.iter().copied().filter(|id| seen.insert(*id)).collect())
}

fn json(ids: &[i64]) -> Result<String> {
    serde_json::to_string(ids).map_err(|_| FaceError::Invalid("ids"))
}

/// `(face_id, asset_id, person_id)` — 없는 얼굴 id 가 있으면 `NotFound`
fn load_faces(conn: &Connection, face_ids: &[i64]) -> Result<Vec<(i64, i64, Option<i64>)>> {
    let mut stmt = conn.prepare(
        "SELECT f.face_id, f.asset_id, f.person_id FROM json_each(?1) j
         CROSS JOIN faces f ON f.face_id = j.value",
    )?;
    let rows: Vec<_> = stmt
        .query_map(params![json(face_ids)?], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    if rows.len() != face_ids.len() {
        return Err(FaceError::NotFound);
    }
    Ok(rows)
}

fn assets_of(rows: &[(i64, i64, Option<i64>)]) -> Vec<i64> {
    rows.iter()
        .map(|r| r.1)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

impl FaceHub {
    /// 이름 지정 (`None` 또는 빈 문자열 = 이름 지우기). 없는 인물이면 `NotFound`.
    pub fn rename(self: &Arc<Self>, person_id: i64, name: Option<&str>) -> Result<()> {
        let name = match name {
            Some(n) => clean_name(n)?,
            None => None,
        };
        let now = self.clock.now_ms();
        self.write(Priority::High, move |c| {
            let n = c.execute(
                "UPDATE persons SET name = ?2, updated_at = ?3 WHERE person_id = ?1",
                params![person_id, name, now],
            )?;
            if n == 0 {
                Err(FaceError::NotFound)
            } else {
                Ok(())
            }
        })
    }

    /// `sources` 의 얼굴을 모두 `target` 으로 옮기고 원본 인물을 지운다. 대상에 이름이 없으면 원본의 이름 하나를 물려받는다.
    pub fn merge(self: &Arc<Self>, target: i64, sources: &[i64]) -> Result<EditOutcome> {
        let sources: Vec<i64> = dedup(sources, MAX_PERSON_IDS, "sourceIds")?
            .into_iter()
            .filter(|s| *s != target)
            .collect();
        if sources.is_empty() || target <= 0 {
            return Err(FaceError::Invalid("sourceIds"));
        }
        let (hub, now) = (Arc::clone(self), self.clock.now_ms());
        let out = self.write(Priority::High, move |c| {
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if !exists(&tx, target)? {
                return Err(FaceError::NotFound);
            }
            let src_json = json(&sources)?;
            let found: i64 = tx.query_row(
                "SELECT COUNT(*) FROM json_each(?1) j JOIN persons p ON p.person_id = j.value",
                [&src_json],
                |r| r.get(0),
            )?;
            if found as usize != sources.len() {
                return Err(FaceError::NotFound);
            }
            let assets: Vec<i64> = {
                let mut stmt = tx.prepare(
                    "SELECT DISTINCT f.asset_id FROM json_each(?1) j
                     CROSS JOIN faces f ON f.person_id = j.value",
                )?;
                stmt.query_map([&src_json], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?
            };
            let before = person_sets(&tx, &assets)?;
            let target_name: Option<String> = tx.query_row(
                "SELECT name FROM persons WHERE person_id = ?1",
                [target],
                |r| r.get(0),
            )?;
            let inherited: Option<String> = if target_name.is_none() {
                tx.query_row(
                    "SELECT s.name FROM json_each(?1) j JOIN persons s ON s.person_id = j.value
                     WHERE s.name IS NOT NULL ORDER BY j.key LIMIT 1",
                    [&src_json],
                    |r| r.get(0),
                )
                .optional()?
            } else {
                None
            };
            let moved = tx.execute(
                "UPDATE faces SET person_id = ?1, assign = 'user'
                 WHERE person_id IN (SELECT value FROM json_each(?2))",
                params![target, src_json],
            )?;
            tx.execute(
                "DELETE FROM face_rejects WHERE person_id = ?1
                   AND face_id IN (SELECT face_id FROM faces WHERE person_id = ?1)",
                [target],
            )?;
            tx.execute(
                "DELETE FROM persons WHERE person_id IN (SELECT value FROM json_each(?1))",
                [&src_json],
            )?;
            if let Some(name) = inherited {
                tx.execute(
                    "UPDATE persons SET name = ?2 WHERE person_id = ?1",
                    params![target, name],
                )?;
            }
            recompute(&hub, &tx, now, target)?;
            let bumped = bump_changed(&tx, now, &before, USER_PRIORITY)?;
            tx.commit()?;
            Ok(EditOutcome {
                person_id: Some(target),
                faces: moved,
                assets: bumped,
            })
        });
        self.invalidate_centroids();
        out
    }

    /// 인물 행만 지운다. 그 인물의 얼굴은 미분류(`person_id NULL`, `assign='auto'`)로 풀려 다음 자동 묶기가 다시 묶을 수 있다.
    /// 반환: `faces` = 풀린 얼굴 수, `assets` = revision 을 올린 자산 수. 없는 인물이면 `NotFound`.
    pub fn delete_person(self: &Arc<Self>, person_id: i64) -> Result<EditOutcome> {
        if person_id <= 0 {
            return Err(FaceError::Invalid("personId"));
        }
        let now = self.clock.now_ms();
        let out = self.write(Priority::High, move |c| {
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if !exists(&tx, person_id)? {
                return Err(FaceError::NotFound);
            }
            let assets: Vec<i64> = {
                let mut stmt =
                    tx.prepare("SELECT DISTINCT asset_id FROM faces WHERE person_id = ?1")?;
                stmt.query_map([person_id], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?
            };
            let before = person_sets(&tx, &assets)?;
            let released = tx.execute(
                "UPDATE faces SET person_id = NULL, assign = 'auto' WHERE person_id = ?1",
                [person_id],
            )?;
            tx.execute("DELETE FROM persons WHERE person_id = ?1", [person_id])?;
            let bumped = bump_changed(&tx, now, &before, USER_PRIORITY)?;
            tx.commit()?;
            Ok(EditOutcome {
                person_id: None,
                faces: released,
                assets: bumped,
            })
        });
        self.invalidate_centroids();
        out
    }

    /// 선택한 얼굴을 새 인물로 분리한다.
    pub fn split(self: &Arc<Self>, face_ids: &[i64]) -> Result<EditOutcome> {
        let face_ids = dedup(face_ids, MAX_FACE_IDS, "faceIds")?;
        let (hub, now) = (Arc::clone(self), self.clock.now_ms());
        let out = self.write(Priority::High, move |c| {
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let rows = load_faces(&tx, &face_ids)?;
            let before = person_sets(&tx, &assets_of(&rows))?;
            let new_id = create(&tx, now, None)?;
            tx.execute(
                "UPDATE faces SET person_id = ?1, assign = 'user'
                 WHERE face_id IN (SELECT value FROM json_each(?2))",
                params![new_id, json(&face_ids)?],
            )?;
            recompute(&hub, &tx, now, new_id)?;
            for old in rows.iter().filter_map(|r| r.2).collect::<BTreeSet<_>>() {
                recompute(&hub, &tx, now, old)?;
            }
            let bumped = bump_changed(&tx, now, &before, USER_PRIORITY)?;
            tx.commit()?;
            Ok(EditOutcome {
                person_id: Some(new_id),
                faces: face_ids.len(),
                assets: bumped,
            })
        });
        self.invalidate_centroids();
        out
    }

    /// 선택한 얼굴을 기존 인물로 옮긴다 (`assign='user'`). 그 인물의 "이 사람 아님" 기록은 사용자 결정이 덮는다.
    pub fn move_faces(self: &Arc<Self>, face_ids: &[i64], person_id: i64) -> Result<EditOutcome> {
        let face_ids = dedup(face_ids, MAX_FACE_IDS, "faceIds")?;
        let (hub, now) = (Arc::clone(self), self.clock.now_ms());
        let out = self.write(Priority::High, move |c| {
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if !exists(&tx, person_id)? {
                return Err(FaceError::NotFound);
            }
            let rows = load_faces(&tx, &face_ids)?;
            let before = person_sets(&tx, &assets_of(&rows))?;
            let ids = json(&face_ids)?;
            tx.execute(
                "UPDATE faces SET person_id = ?1, assign = 'user'
                 WHERE face_id IN (SELECT value FROM json_each(?2))",
                params![person_id, ids],
            )?;
            tx.execute(
                "DELETE FROM face_rejects WHERE person_id = ?1
                   AND face_id IN (SELECT value FROM json_each(?2))",
                params![person_id, ids],
            )?;
            recompute(&hub, &tx, now, person_id)?;
            for old in rows
                .iter()
                .filter_map(|r| r.2)
                .filter(|p| *p != person_id)
                .collect::<BTreeSet<_>>()
            {
                recompute(&hub, &tx, now, old)?;
            }
            let bumped = bump_changed(&tx, now, &before, USER_PRIORITY)?;
            tx.commit()?;
            Ok(EditOutcome {
                person_id: Some(person_id),
                faces: face_ids.len(),
                assets: bumped,
            })
        });
        self.invalidate_centroids();
        out
    }

    /// "이 사람 아님": 얼굴을 `person_id` 인물에서 빼 미분류로 돌리고 거부를 기록한다 — 자동 묶기가 그 인물에 다시 넣지 않는다.
    /// 다른 인물에 속한 얼굴이면 거부만 기록하고 지정은 그대로 둔다.
    pub fn reject(self: &Arc<Self>, face_ids: &[i64], person_id: i64) -> Result<EditOutcome> {
        let face_ids = dedup(face_ids, MAX_FACE_IDS, "faceIds")?;
        let (hub, now) = (Arc::clone(self), self.clock.now_ms());
        let out = self.write(Priority::High, move |c| {
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if !exists(&tx, person_id)? {
                return Err(FaceError::NotFound);
            }
            let rows = load_faces(&tx, &face_ids)?;
            let before = person_sets(&tx, &assets_of(&rows))?;
            let ids = json(&face_ids)?;
            tx.execute(
                "INSERT OR IGNORE INTO face_rejects (face_id, person_id)
                 SELECT value, ?1 FROM json_each(?2)",
                params![person_id, ids],
            )?;
            let freed = tx.execute(
                "UPDATE faces SET person_id = NULL, assign = 'auto'
                 WHERE person_id = ?1 AND face_id IN (SELECT value FROM json_each(?2))",
                params![person_id, ids],
            )?;
            recompute(&hub, &tx, now, person_id)?;
            let bumped = bump_changed(&tx, now, &before, USER_PRIORITY)?;
            tx.commit()?;
            Ok(EditOutcome {
                person_id: Some(person_id),
                faces: freed,
                assets: bumped,
            })
        });
        self.invalidate_centroids();
        out
    }
}
