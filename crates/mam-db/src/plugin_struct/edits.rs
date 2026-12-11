//! 구성 사용자 수정 — 자산 옮기기·되돌리기·제안 수락, 노드 합치기·분리 (모두 호출자의 트랜잭션 안에서).
//!
//! 수정(`plugin_struct_overrides`)은 provider 재실행이 건드리지 않는다. 합치기는 하위 트리 쌍으로 기록하고
//! (`plugin_struct_remaps`), `to_node_id` 는 항상 `orig_to` 를 끝까지 따라간 **재매핑되지 않은 노드**로 유지한다
//! ([`recompute_targets`]). 쓰는 함수는 모두 구성 세대를 올린다.

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, Transaction, params};

use super::KEY_SEP;
use super::StructError;
use super::members::bump_generation;
use super::nodes::{NodeRow, ensure_child, get_owned, prune_chain, resolve, subtree};

fn asset_active(tx: &Connection, asset_id: i64) -> rusqlite::Result<bool> {
    tx.prepare_cached("SELECT 1 FROM media_assets WHERE asset_id = ?1 AND status = 'active'")?
        .exists([asset_id])
}

fn previous_override(
    tx: &Connection,
    pr: i64,
    vr: i64,
    asset_id: i64,
) -> rusqlite::Result<Option<Option<i64>>> {
    tx.prepare_cached(
        "SELECT node_id FROM plugin_struct_overrides WHERE plugin_ref = ?1 AND provider_ref = ?2 AND asset_id = ?3",
    )?
    .query_row(params![pr, vr, asset_id], |r| r.get(0))
    .optional()
}

fn upsert_override(
    tx: &Connection,
    pr: i64,
    vr: i64,
    asset_id: i64,
    node: Option<i64>,
    now: i64,
) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "INSERT INTO plugin_struct_overrides (plugin_ref, provider_ref, asset_id, node_id, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (plugin_ref, provider_ref, asset_id) DO UPDATE SET node_id = excluded.node_id, updated_at = excluded.updated_at",
    )?
    .execute(params![pr, vr, asset_id, node, now])?;
    Ok(())
}

/// 정리 후보 노드를 한 번씩 정리한다 (중복 제거)
fn prune_all(tx: &Transaction<'_>, nodes: impl IntoIterator<Item = i64>) -> rusqlite::Result<()> {
    let mut seen = HashSet::new();
    for n in nodes {
        if seen.insert(n) {
            prune_chain(tx, n)?;
        }
    }
    Ok(())
}

/// 자산들을 노드로 옮긴다(수정 기록). `node = None` 은 "구성에서 제외". 활성이 아닌 자산은 건너뛴다.
/// 노드가 이 구성의 것이 아니면 `NotFound`. 실제로 기록한 자산 수 (입력 중복은 한 번만 센다). 바뀐 수정의 옛 노드는 정리한다.
pub fn move_assets(
    tx: &Transaction<'_>,
    plugin_ref: i64,
    provider_ref: i64,
    asset_ids: &[i64],
    node: Option<i64>,
    now: i64,
) -> Result<usize, StructError> {
    if let Some(n) = node {
        get_owned(tx, plugin_ref, provider_ref, n)?;
    }
    let mut seen = HashSet::new();
    let mut updated = 0;
    let mut old_nodes = Vec::new();
    for &id in asset_ids {
        if !seen.insert(id) || !asset_active(tx, id)? {
            continue;
        }
        if let Some(Some(old)) = previous_override(tx, plugin_ref, provider_ref, id)?
            && Some(old) != node
        {
            old_nodes.push(old);
        }
        upsert_override(tx, plugin_ref, provider_ref, id, node, now)?;
        updated += 1;
    }
    if updated > 0 {
        bump_generation(tx, plugin_ref, provider_ref)?;
    }
    prune_all(tx, old_nodes)?;
    Ok(updated)
}

/// 수정을 지워 원래 분류로 되돌린다 (`reset`, 명세 §9 O10 확정). 지운 수정 수.
pub fn reset_assets(
    tx: &Transaction<'_>,
    plugin_ref: i64,
    provider_ref: i64,
    asset_ids: &[i64],
) -> Result<usize, StructError> {
    let mut seen = HashSet::new();
    let mut removed = 0;
    let mut old_nodes = Vec::new();
    {
        let mut stmt = tx.prepare_cached(
            "DELETE FROM plugin_struct_overrides WHERE plugin_ref = ?1 AND provider_ref = ?2 AND asset_id = ?3
             RETURNING node_id",
        )?;
        for &id in asset_ids {
            if !seen.insert(id) {
                continue;
            }
            let rows: Vec<Option<i64>> = stmt
                .query_map(params![plugin_ref, provider_ref, id], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            for old in rows {
                removed += 1;
                old_nodes.extend(old);
            }
        }
    }
    if removed > 0 {
        bump_generation(tx, plugin_ref, provider_ref)?;
    }
    prune_all(tx, old_nodes)?;
    Ok(removed)
}

/// "확인 필요" 자산의 제안(원래 노드를 재매핑으로 해석한 최종 노드)을 수정으로 기록한다.
/// 확인 필요 = 활성·수정 없음·원래 노드 있음·`confidence < min_confidence`. 아닌 자산은 건너뛴다. 기록한 자산 수.
pub fn accept_suggestions(
    tx: &Transaction<'_>,
    plugin_ref: i64,
    provider_ref: i64,
    asset_ids: &[i64],
    min_confidence: f64,
    now: i64,
) -> Result<usize, StructError> {
    let mut seen = HashSet::new();
    let mut accepted = 0;
    for &id in asset_ids {
        if !seen.insert(id) || !asset_active(tx, id)? {
            continue;
        }
        let suggestion: Option<(Option<i64>, f64)> = tx
            .prepare_cached(
                "SELECT m.node_id, m.confidence FROM plugin_struct_members m
                 WHERE m.plugin_ref = ?1 AND m.provider_ref = ?2 AND m.asset_id = ?3
                   AND NOT EXISTS (SELECT 1 FROM plugin_struct_overrides o
                                   WHERE o.plugin_ref = m.plugin_ref AND o.provider_ref = m.provider_ref AND o.asset_id = m.asset_id)",
            )?
            .query_row(params![plugin_ref, provider_ref, id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        let Some((Some(node), confidence)) = suggestion else {
            continue;
        };
        if confidence >= min_confidence {
            continue;
        }
        upsert_override(
            tx,
            plugin_ref,
            provider_ref,
            id,
            Some(resolve(tx, node)?),
            now,
        )?;
        accepted += 1;
    }
    if accepted > 0 {
        bump_generation(tx, plugin_ref, provider_ref)?;
    }
    Ok(accepted)
}

/// `to_node_id` 를 모두 다시 계산한다 — `final(orig_to)`: `orig_to` 가 다른 쌍의 `from` 이면 그 쌍의 `orig_to` 를 따라간다.
/// 순환(또는 자기 자신으로 귀결)이면 `Invalid("cycle")` — 호출자가 트랜잭션을 롤백한다.
fn recompute_targets(tx: &Transaction<'_>, pr: i64, vr: i64) -> Result<(), StructError> {
    let pairs: Vec<(i64, i64, i64)> = tx
        .prepare_cached(
            "SELECT from_node_id, orig_to, to_node_id FROM plugin_struct_remaps WHERE plugin_ref = ?1 AND provider_ref = ?2",
        )?
        .query_map([pr, vr], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    let direct: HashMap<i64, i64> = pairs.iter().map(|&(f, o, _)| (f, o)).collect();
    let mut update = tx.prepare_cached(
        "UPDATE plugin_struct_remaps SET to_node_id = ?2 WHERE from_node_id = ?1",
    )?;
    for (from, orig_to, current) in pairs {
        let mut target = orig_to;
        let mut hops = 0;
        while let Some(&next) = direct.get(&target) {
            target = next;
            hops += 1;
            if hops > direct.len() {
                return Err(StructError::Invalid("cycle"));
            }
        }
        if target == from {
            return Err(StructError::Invalid("cycle"));
        }
        if target != current {
            update.execute(params![from, target])?;
        }
    }
    Ok(())
}

/// `from` 노드(와 하위 트리)를 `to` 노드 아래로 합친다. 돌려주는 값 = 최종 대상 노드.
/// - 깊이가 다르면(`depth`)·같은 노드면(`same_node`)·대상이 `from` 하위면(`cycle`)·`from` 이 다른 합치기의 하위 쌍이면(`already_merged`) `Invalid`
/// - `from` 이 이미 재매핑돼 있으면(origin 이 `from`) 기존 쌍을 지우고 새로 만든다
/// - 하위 노드 `d` 마다 대상 아래 같은 상대 key 경로의 노드를 ensure 하고(제목·정렬은 `d` 의 값, 노드 상한 검사) 쌍을 넣는다.
///   이미 다른 합치기의 쌍인 하위 노드는 그 하위 트리째 건너뛴다.
pub fn merge_node(
    tx: &Transaction<'_>,
    plugin_ref: i64,
    provider_ref: i64,
    from: i64,
    to: i64,
    now: i64,
) -> Result<i64, StructError> {
    let from_node = get_owned(tx, plugin_ref, provider_ref, from)?;
    let to_node = get_owned(tx, plugin_ref, provider_ref, to)?;
    let to_final = get_owned(tx, plugin_ref, provider_ref, resolve(tx, to)?)?;
    if from == to || from == to_final.node_id {
        return Err(StructError::Invalid("same_node"));
    }
    if from_node.depth != to_final.depth {
        return Err(StructError::Invalid("depth"));
    }
    let prefix = format!("{}{KEY_SEP}", from_node.key_path);
    if to_final.key_path.starts_with(&prefix) || to_node.key_path.starts_with(&prefix) {
        return Err(StructError::Invalid("cycle"));
    }
    let existing_origin: Option<i64> = tx
        .prepare_cached("SELECT origin_from FROM plugin_struct_remaps WHERE from_node_id = ?1")?
        .query_row([from], |r| r.get(0))
        .optional()?;
    if existing_origin.is_some_and(|o| o != from) {
        return Err(StructError::Invalid("already_merged"));
    }
    let old_targets = delete_origin_pairs(tx, from)?;

    let nodes = subtree(tx, &from_node)?;
    let mut twin_of: HashMap<i64, NodeRow> = HashMap::new();
    let mut skipped: HashSet<i64> = HashSet::new();
    twin_of.insert(from, to_final.clone());
    for d in &nodes {
        let twin = if d.node_id == from {
            to_final.clone()
        } else {
            let parent_id = d.parent_id.ok_or(StructError::Invalid("tree"))?;
            if skipped.contains(&parent_id) {
                skipped.insert(d.node_id);
                continue;
            }
            let foreign: bool = tx
                .prepare_cached(
                    "SELECT EXISTS (SELECT 1 FROM plugin_struct_remaps WHERE from_node_id = ?1)",
                )?
                .query_row([d.node_id], |r| r.get(0))?;
            if foreign {
                skipped.insert(d.node_id);
                continue;
            }
            let parent_twin = twin_of
                .get(&parent_id)
                .ok_or(StructError::Invalid("tree"))?;
            let key = d
                .key_path
                .rsplit(KEY_SEP)
                .next()
                .unwrap_or(&d.key_path)
                .to_owned();
            ensure_child(tx, parent_twin, &key, &d.title, d.sort_key.as_deref(), now)?
        };
        if twin.node_id == d.node_id {
            return Err(StructError::Invalid("cycle"));
        }
        tx.prepare_cached(
            "INSERT INTO plugin_struct_remaps (from_node_id, to_node_id, origin_from, orig_to, plugin_ref, provider_ref, created_at)
             VALUES (?1, ?2, ?3, ?2, ?4, ?5, ?6)",
        )?
        .execute(params![d.node_id, twin.node_id, from, plugin_ref, provider_ref, now])?;
        twin_of.insert(d.node_id, twin);
    }
    recompute_targets(tx, plugin_ref, provider_ref)?;
    bump_generation(tx, plugin_ref, provider_ref)?;
    prune_all(tx, old_targets)?;
    resolve(tx, to_final.node_id).map_err(Into::into)
}

/// `origin_from = from` 쌍을 모두 지우고, 지운 쌍의 대상 노드(`to_node_id`·`orig_to`)를 돌려준다
fn delete_origin_pairs(tx: &Transaction<'_>, from: i64) -> rusqlite::Result<Vec<i64>> {
    let mut out = Vec::new();
    let rows: Vec<(i64, i64)> = tx
        .prepare_cached(
            "DELETE FROM plugin_struct_remaps WHERE origin_from = ?1 RETURNING to_node_id, orig_to",
        )?
        .query_map([from], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    for (to, orig) in rows {
        out.push(to);
        out.push(orig);
    }
    Ok(out)
}

/// 합치기를 풀어 `from`(과 하위)을 원래 자리로 되돌린다. 합친 기록이 없으면 `NotFound`.
/// 그 합치기 때문에 이어진 다른 쌍(`orig_to` 가 이 노드로 끝나던 것)의 대상을 다시 계산하고, 대상 쪽 빈 노드를 정리한다.
pub fn unmerge_node(
    tx: &Transaction<'_>,
    plugin_ref: i64,
    provider_ref: i64,
    from: i64,
) -> Result<(), StructError> {
    get_owned(tx, plugin_ref, provider_ref, from)?;
    let targets = delete_origin_pairs(tx, from)?;
    if targets.is_empty() {
        return Err(StructError::NotFound);
    }
    recompute_targets(tx, plugin_ref, provider_ref)?;
    bump_generation(tx, plugin_ref, provider_ref)?;
    prune_all(tx, targets)?;
    Ok(())
}

/// 이 노드로 합쳐진 원래 노드 `(node_id, title)` — `origin_from` 기준 (노드 id 순)
pub fn merged_origins(
    conn: &Connection,
    plugin_ref: i64,
    provider_ref: i64,
    node: i64,
) -> Result<Vec<(i64, String)>, StructError> {
    get_owned(conn, plugin_ref, provider_ref, node)?;
    let rows = conn
        .prepare_cached(
            "SELECT n.node_id, n.title FROM plugin_struct_remaps r
             JOIN plugin_struct_nodes n ON n.node_id = r.origin_from
             WHERE r.to_node_id = ?1 AND r.from_node_id = r.origin_from ORDER BY n.node_id",
        )?
        .query_map([node], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}
