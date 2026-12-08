//! 구성 노드 — ensure(+재매핑 전파)·빈 노드 정리·구성당 상한.
//!
//! 노드는 (플러그인, 구성) 안에서 `key_path`(루트부터의 key 를 [`KEY_SEP`] 로 이은 값)가 같으면 같은 노드다.
//! 정리 규칙(명세 §1.3): 소속·수정·재매핑 참조·자식이 모두 0 인 노드만 지운다 — FK 는 NO ACTION 이라 참조가 남은
//! 노드를 지우면 오류가 난다(조용히 지우지 않는다).

use rusqlite::{Connection, OptionalExtension, Transaction, params};

use super::{KEY_SEP, MAX_DEPTH, MAX_NODES_PER_PROVIDER, StructError};

/// 플러그인이 돌려준 경로의 한 단계 (검증은 호출자 — 게이트웨이 `record_structure_output` — 가 끝낸 값)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PathStep<'a> {
    pub key: &'a str,
    pub title: &'a str,
    pub sort_key: Option<&'a str>,
}

/// 노드 행
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeRow {
    pub node_id: i64,
    pub plugin_ref: i64,
    pub provider_ref: i64,
    pub parent_id: Option<i64>,
    pub depth: i64,
    pub key_path: String,
    pub title: String,
    pub sort_key: Option<String>,
}

const NODE_COLS: &str =
    "node_id, plugin_ref, provider_ref, parent_id, depth, key_path, title, sort_key";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<NodeRow> {
    Ok(NodeRow {
        node_id: r.get(0)?,
        plugin_ref: r.get(1)?,
        provider_ref: r.get(2)?,
        parent_id: r.get(3)?,
        depth: r.get(4)?,
        key_path: r.get(5)?,
        title: r.get(6)?,
        sort_key: r.get(7)?,
    })
}

/// 노드 하나 (없으면 `None`)
pub fn get_node(conn: &Connection, node_id: i64) -> rusqlite::Result<Option<NodeRow>> {
    conn.prepare_cached(&format!(
        "SELECT {NODE_COLS} FROM plugin_struct_nodes WHERE node_id = ?1"
    ))?
    .query_row([node_id], row)
    .optional()
}

/// 이 구성의 노드 (없거나 다른 구성의 노드면 `NotFound`)
pub fn get_owned(
    conn: &Connection,
    plugin_ref: i64,
    provider_ref: i64,
    node_id: i64,
) -> Result<NodeRow, StructError> {
    get_node(conn, node_id)?
        .filter(|n| n.plugin_ref == plugin_ref && n.provider_ref == provider_ref)
        .ok_or(StructError::NotFound)
}

/// 노드와 모든 하위 노드 (깊이 오름차순 — 부모가 항상 자식보다 앞). 깊이 ≤ 4 라 넓이 우선 4 번 이내에 끝난다.
pub fn subtree(conn: &Connection, root: &NodeRow) -> rusqlite::Result<Vec<NodeRow>> {
    let mut out = vec![root.clone()];
    let mut frontier = vec![root.node_id];
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT {NODE_COLS} FROM plugin_struct_nodes WHERE parent_id = ?1 ORDER BY node_id"
    ))?;
    for _ in 0..MAX_DEPTH {
        let mut next = Vec::new();
        for parent in &frontier {
            for child in stmt.query_map([parent], row)? {
                let child = child?;
                next.push(child.node_id);
                out.push(child);
            }
        }
        if next.is_empty() {
            break;
        }
        frontier = next;
    }
    Ok(out)
}

/// 재매핑을 따라간 최종 노드 (재매핑 없으면 자신). `to_node_id` 는 저장 시 이미 편 값이라 보통 한 번에 끝난다 —
/// 방어적으로 최대 8 단계만 따라간다.
pub fn resolve(conn: &Connection, node_id: i64) -> rusqlite::Result<i64> {
    let mut stmt =
        conn.prepare_cached("SELECT to_node_id FROM plugin_struct_remaps WHERE from_node_id = ?1")?;
    let mut cur = node_id;
    for _ in 0..8 {
        match stmt.query_row([cur], |r| r.get::<_, i64>(0)).optional()? {
            Some(next) if next != cur => cur = next,
            _ => break,
        }
    }
    Ok(cur)
}

/// 구성당 노드 수 상한 확인 — 첫 새 노드에서만 센다 (한 호출 안에서 한 번)
struct Quota {
    count: Option<i64>,
}

impl Quota {
    fn take(&mut self, conn: &Connection, pr: i64, vr: i64) -> Result<(), StructError> {
        let n = match self.count {
            Some(n) => n,
            None => conn
                .prepare_cached(
                    "SELECT count(*) FROM plugin_struct_nodes WHERE plugin_ref = ?1 AND provider_ref = ?2",
                )?
                .query_row([pr, vr], |r| r.get(0))?,
        };
        if n >= MAX_NODES_PER_PROVIDER {
            return Err(StructError::QuotaExceeded);
        }
        self.count = Some(n + 1);
        Ok(())
    }
}

/// 노드 하나의 변화 — 보강 작업을 다시 걸어야 하는 사건만 담는다 (제목이 같으면 변화 없음)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeChange {
    /// 새로 만들었다
    Created,
    /// 이미 있던 노드의 **제목**이 바뀌었다 (마지막 기록이 이긴다). 정렬 키만 바뀐 것은 변화가 아니다
    Retitled,
}

/// 한 노드를 ensure 한다 — 있으면 제목·정렬 키를 갱신하고(마지막 기록이 이긴다, 명세 O9), 없으면 만든다.
/// 새로 만들었고 부모가 재매핑돼 있으면(`propagate`) 합친 대상 아래에도 같은 key 노드를 만들어 재매핑을 잇는다(V17 학습).
/// 돌려주는 `Option<NodeChange>` 는 이 노드 자신의 변화다 (재매핑 전파로 생긴 쌍둥이 노드는 포함하지 않는다).
#[allow(clippy::too_many_arguments)]
fn ensure_node(
    tx: &Transaction<'_>,
    pr: i64,
    vr: i64,
    parent: Option<&NodeRow>,
    key: &str,
    title: &str,
    sort_key: Option<&str>,
    now: i64,
    quota: &mut Quota,
    propagate: bool,
) -> Result<(NodeRow, Option<NodeChange>), StructError> {
    let key_path = match parent {
        Some(p) => format!("{}{KEY_SEP}{key}", p.key_path),
        None => key.to_owned(),
    };
    let depth = parent.map_or(1, |p| p.depth + 1);
    let existing: Option<NodeRow> = tx
        .prepare_cached(&format!(
            "SELECT {NODE_COLS} FROM plugin_struct_nodes
             WHERE plugin_ref = ?1 AND provider_ref = ?2 AND key_path = ?3"
        ))?
        .query_row(params![pr, vr, key_path], row)
        .optional()?;
    if let Some(mut node) = existing {
        let retitled = node.title != title;
        if retitled || node.sort_key.as_deref() != sort_key {
            tx.prepare_cached(
                "UPDATE plugin_struct_nodes SET title = ?2, sort_key = ?3, updated_at = ?4 WHERE node_id = ?1",
            )?
            .execute(params![node.node_id, title, sort_key, now])?;
            node.title = title.to_owned();
            node.sort_key = sort_key.map(str::to_owned);
        }
        return Ok((node, retitled.then_some(NodeChange::Retitled)));
    }
    quota.take(tx, pr, vr)?;
    tx.prepare_cached(
        "INSERT INTO plugin_struct_nodes (plugin_ref, provider_ref, parent_id, depth, key_path, title, sort_key, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )?
    .execute(params![
        pr,
        vr,
        parent.map(|p| p.node_id),
        depth,
        key_path,
        title,
        sort_key,
        now
    ])?;
    let node = NodeRow {
        node_id: tx.last_insert_rowid(),
        plugin_ref: pr,
        provider_ref: vr,
        parent_id: parent.map(|p| p.node_id),
        depth,
        key_path,
        title: title.to_owned(),
        sort_key: sort_key.map(str::to_owned),
    };
    if propagate && let Some(p) = parent {
        propagate_remap(tx, pr, vr, p, &node, now, quota)?;
    }
    Ok((node, Some(NodeChange::Created)))
}

/// 새 노드 `child` 의 부모 `parent` 에 재매핑 `parent -> T`(origin F)가 있으면 T 아래 같은 key 노드 T' 를 만들고
/// `child -> T'`(origin F, orig_to T')를 넣는다.
fn propagate_remap(
    tx: &Transaction<'_>,
    pr: i64,
    vr: i64,
    parent: &NodeRow,
    child: &NodeRow,
    now: i64,
    quota: &mut Quota,
) -> Result<(), StructError> {
    let remap: Option<(i64, i64)> = tx
        .prepare_cached(
            "SELECT to_node_id, origin_from FROM plugin_struct_remaps WHERE from_node_id = ?1",
        )?
        .query_row([parent.node_id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let Some((to, origin)) = remap else {
        return Ok(());
    };
    let Some(target_parent) = get_node(tx, to)? else {
        return Ok(());
    };
    let key = child
        .key_path
        .rsplit(KEY_SEP)
        .next()
        .unwrap_or(&child.key_path);
    let (twin, _) = ensure_node(
        tx,
        pr,
        vr,
        Some(&target_parent),
        key,
        &child.title,
        child.sort_key.as_deref(),
        now,
        quota,
        false,
    )?;
    if twin.node_id == child.node_id {
        return Ok(());
    }
    let final_to = resolve(tx, twin.node_id)?;
    tx.prepare_cached(
        "INSERT OR IGNORE INTO plugin_struct_remaps
           (from_node_id, to_node_id, origin_from, orig_to, plugin_ref, provider_ref, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?
    .execute(params![
        child.node_id,
        final_to,
        origin,
        twin.node_id,
        pr,
        vr,
        now
    ])?;
    Ok(())
}

/// [`ensure_path_report`] 결과 — 잎 노드 id 와 1단(루트) 노드의 변화
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathOutcome {
    /// 잎 노드 id
    pub node_id: i64,
    /// 1단 노드의 `key_path` (= 첫 단계의 key) — 보강 작업의 키
    pub root_key_path: String,
    /// 1단 노드의 변화 (`None` = 이미 있었고 제목도 같다)
    pub root_change: Option<NodeChange>,
}

/// 경로(깊이 1..d)의 노드를 모두 ensure 하고 잎 노드 id 를 돌려준다. 단계 수는 1..=4, key 는 비어 있지 않고 제어 문자가 없어야 하며
/// 제목은 비어 있지 않아야 한다 (`Invalid`). 새 노드가 구성당 상한을 넘기면 `QuotaExceeded` — 호출자가 트랜잭션을 롤백한다.
pub fn ensure_path(
    tx: &Transaction<'_>,
    plugin_ref: i64,
    provider_ref: i64,
    steps: &[PathStep<'_>],
    now: i64,
) -> Result<i64, StructError> {
    ensure_path_report(tx, plugin_ref, provider_ref, steps, now).map(|o| o.node_id)
}

/// [`ensure_path`] 와 같되 1단 노드의 변화(생성·제목 변경)도 돌려준다 — 호출자가 같은 트랜잭션에서 보강 작업을 touch 한다.
pub fn ensure_path_report(
    tx: &Transaction<'_>,
    plugin_ref: i64,
    provider_ref: i64,
    steps: &[PathStep<'_>],
    now: i64,
) -> Result<PathOutcome, StructError> {
    if steps.is_empty() || steps.len() as i64 > MAX_DEPTH {
        return Err(StructError::Invalid("path depth"));
    }
    if steps
        .iter()
        .any(|s| s.key.is_empty() || s.title.is_empty() || s.key.chars().any(char::is_control))
    {
        return Err(StructError::Invalid("path step"));
    }
    let mut quota = Quota { count: None };
    let mut parent: Option<NodeRow> = None;
    let mut root_change = None;
    for step in steps {
        let (node, change) = ensure_node(
            tx,
            plugin_ref,
            provider_ref,
            parent.as_ref(),
            step.key,
            step.title,
            step.sort_key,
            now,
            &mut quota,
            true,
        )?;
        if parent.is_none() {
            root_change = change;
        }
        parent = Some(node);
    }
    Ok(PathOutcome {
        node_id: parent.ok_or(StructError::Invalid("path depth"))?.node_id,
        root_key_path: steps[0].key.to_owned(),
        root_change,
    })
}

/// 합치기 하위 쌍용 — `parent` 아래 `key` 노드를 ensure 한다 (재매핑 전파 포함, 상한 검사 포함).
pub(super) fn ensure_child(
    tx: &Transaction<'_>,
    parent: &NodeRow,
    key: &str,
    title: &str,
    sort_key: Option<&str>,
    now: i64,
) -> Result<NodeRow, StructError> {
    let mut quota = Quota { count: None };
    ensure_node(
        tx,
        parent.plugin_ref,
        parent.provider_ref,
        Some(parent),
        key,
        title,
        sort_key,
        now,
        &mut quota,
        true,
    )
    .map(|(node, _)| node)
}

/// 노드를 참조하는 것이 있는가 — 소속·수정·재매핑(from·to·origin_from·orig_to)·자식. 열마다 따로 확인해 각각 인덱스를 쓴다
/// (`tests/plugin_struct_eqp.rs` 가 EXPLAIN QUERY PLAN 으로 확인).
pub const NODE_REFERENCED_SQL: &str = "SELECT
     EXISTS (SELECT 1 FROM plugin_struct_members WHERE node_id = ?1)
  OR EXISTS (SELECT 1 FROM plugin_struct_overrides WHERE node_id = ?1)
  OR EXISTS (SELECT 1 FROM plugin_struct_remaps WHERE from_node_id = ?1)
  OR EXISTS (SELECT 1 FROM plugin_struct_remaps WHERE to_node_id = ?1)
  OR EXISTS (SELECT 1 FROM plugin_struct_remaps WHERE origin_from = ?1)
  OR EXISTS (SELECT 1 FROM plugin_struct_remaps WHERE orig_to = ?1)
  OR EXISTS (SELECT 1 FROM plugin_struct_nodes WHERE parent_id = ?1)";

pub const NODE_PARENT_SQL: &str = "SELECT parent_id FROM plugin_struct_nodes WHERE node_id = ?1";
pub const NODE_DELETE_SQL: &str = "DELETE FROM plugin_struct_nodes WHERE node_id = ?1";

/// 노드가 비었으면 지우고, 부모 방향으로 같은 검사를 반복한다 (최대 4 단계). 지운 노드 수.
/// 숨김 폴더에만 소속이 있는 노드는 소속이 있으므로 지우지 않는다. 재매핑된 원래 노드도 지우지 않는다(규칙 보존).
pub fn prune_chain(tx: &Transaction<'_>, node_id: i64) -> rusqlite::Result<usize> {
    let mut removed = 0;
    let mut cur = Some(node_id);
    for _ in 0..MAX_DEPTH {
        let Some(id) = cur else { break };
        let parent: Option<Option<i64>> = tx
            .prepare_cached(NODE_PARENT_SQL)?
            .query_row([id], |r| r.get(0))
            .optional()?;
        let Some(parent) = parent else { break }; // 이미 지워졌다
        let referenced: bool = tx
            .prepare_cached(NODE_REFERENCED_SQL)?
            .query_row([id], |r| r.get(0))?;
        if referenced {
            break;
        }
        removed += tx.prepare_cached(NODE_DELETE_SQL)?.execute([id])?;
        cur = parent;
    }
    Ok(removed)
}

/// 빈 잎 노드 후보 (깊은 노드부터) — 하우스키핑이 쓴다
pub const EMPTY_LEAVES_SQL: &str = "SELECT n.node_id FROM plugin_struct_nodes n
 WHERE n.plugin_ref = ?1 AND n.provider_ref = ?2
   AND NOT EXISTS (SELECT 1 FROM plugin_struct_nodes c WHERE c.parent_id = n.node_id)
   AND NOT EXISTS (SELECT 1 FROM plugin_struct_members m WHERE m.node_id = n.node_id)
   AND NOT EXISTS (SELECT 1 FROM plugin_struct_overrides o WHERE o.node_id = n.node_id)
   AND NOT EXISTS (SELECT 1 FROM plugin_struct_remaps r WHERE r.from_node_id = n.node_id)
   AND NOT EXISTS (SELECT 1 FROM plugin_struct_remaps r WHERE r.to_node_id = n.node_id)
   AND NOT EXISTS (SELECT 1 FROM plugin_struct_remaps r WHERE r.origin_from = n.node_id)
   AND NOT EXISTS (SELECT 1 FROM plugin_struct_remaps r WHERE r.orig_to = n.node_id)
 ORDER BY n.depth DESC LIMIT ?3";

/// 한 구성의 빈 노드를 최대 `limit` 개의 잎 후보에서 시작해 정리한다 (자산 삭제 뒤 남은 빈 노드용 하우스키핑 — Low 쓰기).
/// 지운 노드 수. 지워서 새로 빈 부모는 같은 호출에서 함께 지운다.
pub fn prune_empty(
    tx: &Transaction<'_>,
    plugin_ref: i64,
    provider_ref: i64,
    limit: usize,
) -> rusqlite::Result<usize> {
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let leaves: Vec<i64> = tx
        .prepare_cached(EMPTY_LEAVES_SQL)?
        .query_map(params![plugin_ref, provider_ref, limit], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let mut removed = 0;
    for id in leaves {
        removed += prune_chain(tx, id)?;
    }
    Ok(removed)
}
