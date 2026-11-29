//! 인물 지정 변경 -> 자산 revision 증가 + `search_outbox` (같은 트랜잭션, db.md §3).
//!
//! 색인에는 자산이 가진 **person id 집합**만 들어가므로, 변경 전후 집합이 달라진 자산만 올린다 (이름 변경은 색인과 무관하다).

use std::collections::{BTreeSet, HashMap};

use rusqlite::{Connection, params};

use super::types::Result;
use crate::userdata::bump_assets;

/// 사용자 편집 (높은 우선순위)
pub(crate) const USER_PRIORITY: i64 = 0;
/// 자동 묶기·대량 처리 (낮은 우선순위)
pub(crate) const AUTO_PRIORITY: i64 = 1;

pub(crate) type PersonSets = HashMap<i64, BTreeSet<i64>>;

/// 자산별 person id 집합 (얼굴이 없는 자산은 빈 집합). `json_each` 로 질의 1회.
pub(crate) fn person_sets(conn: &Connection, asset_ids: &[i64]) -> Result<PersonSets> {
    let mut out: PersonSets = asset_ids.iter().map(|id| (*id, BTreeSet::new())).collect();
    if asset_ids.is_empty() {
        return Ok(out);
    }
    let json = serde_json::to_string(asset_ids).map_err(|_| super::FaceError::Invalid("ids"))?;
    let mut stmt = conn.prepare_cached(
        "SELECT f.asset_id, f.person_id FROM json_each(?1) j
         CROSS JOIN faces f ON f.asset_id = j.value
         WHERE f.person_id IS NOT NULL",
    )?;
    let rows = stmt.query_map(params![json], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
    })?;
    for row in rows {
        let (asset, person) = row?;
        out.entry(asset).or_default().insert(person);
    }
    Ok(out)
}

/// `before` 에 있던 자산 중 지금 집합이 달라진 자산의 revision 을 올리고 outbox 를 남긴다. 올린 자산 수를 돌려준다.
pub(crate) fn bump_changed(
    conn: &Connection,
    now: i64,
    before: &PersonSets,
    priority: i64,
) -> Result<usize> {
    let ids: Vec<i64> = before.keys().copied().collect();
    let after = person_sets(conn, &ids)?;
    let changed: Vec<i64> = ids
        .into_iter()
        .filter(|id| before.get(id) != after.get(id))
        .collect();
    let changed = active_ids(conn, &changed)?;
    bump_assets(conn, now, &changed, priority).map_err(|_| super::FaceError::Invalid("outbox"))?;
    Ok(changed.len())
}

/// 자산 id 중 지금 유효한(활성) 것만 (삭제 표시된 자산은 revision 을 올리지 않는다)
pub(crate) fn active_ids(conn: &Connection, ids: &[i64]) -> Result<Vec<i64>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let json = serde_json::to_string(ids).map_err(|_| super::FaceError::Invalid("ids"))?;
    let mut stmt = conn.prepare_cached(
        "SELECT a.asset_id FROM json_each(?1) j CROSS JOIN media_assets a ON a.asset_id = j.value
         WHERE a.status = 'active'",
    )?;
    let rows = stmt.query_map(params![json], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
