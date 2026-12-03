//! 구성 집계(Census) — 배치 위치별 건수를 하위 포함 합계·minMembers·표시 노드 트리로 만든다 (명세 §2.2·§2.3).
//!
//! SQL 이 숨김·범위·종류·파일 없음을 이미 걸러 준 건수를 받으므로, 여기서는 순수 Rust 로 합계와 작은 1단 노드 판정만 한다.
//! 숨김 폴더에만 있는 노드는 합계 0 이라 표시 노드가 아니다(V13) — 노드 행은 지우지 않는다.

use std::collections::{HashMap, HashSet};

use rusqlite::Connection;

use super::StructParams;
use super::placement::{CENSUS_SQL, NODES_SQL, REMAPS_SQL, UNPROCESSED_SQL};

/// 노드 한 개의 집계 보기
#[derive(Debug, Clone, PartialEq)]
pub struct NodeView {
    pub parent: Option<i64>,
    pub depth: i64,
    pub title: String,
    pub sort_key: Option<String>,
    /// 하위 포함 건수 (표시 대상 소속만)
    pub total: i64,
    /// 트리·검색·이동 Dialog 에 나온다 (`total > 0` 이고 작은 1단 노드 아래가 아님)
    pub visible: bool,
    /// 이 노드로 합쳐진 원래 노드(`origin_from`) — merged 배지·합친 목록
    pub merged_from: Vec<i64>,
}

/// 구성 하나의 집계 결과 (캐시 단위)
#[derive(Debug, Clone, PartialEq)]
pub struct Census {
    /// 이 집계를 만들 때의 지문 ([`super::cache::fingerprint`])
    pub fingerprint: u64,
    pub nodes: HashMap<i64, NodeView>,
    /// 부모 -> 정렬된 **표시** 자식 (`None` = 1단). 정렬: `sort_key`(NULL 은 맨 뒤) -> 제목 -> `node_id`
    pub children: HashMap<Option<i64>, Vec<i64>>,
    /// minMembers 미만이라 숨겨진 1단 노드
    pub small_roots: Vec<i64>,
    /// `small_roots` 와 그 모든 하위 노드 (갤러리 "분류되지 않음" 질의용)
    pub small_nodes: Vec<i64>,
    /// 합쳐진 대상 -> 그리로 합쳐진 모든 원래 노드(하위 쌍 포함) — 갤러리가 소속의 원래 노드 집합을 계산할 때 쓴다
    pub remap_sources: HashMap<i64, Vec<i64>>,
    pub classified: i64,
    pub unclassified: i64,
    pub review: i64,
    pub unprocessed: i64,
}

impl Census {
    /// 표시 노드인가
    pub fn is_visible(&self, node: i64) -> bool {
        self.nodes.get(&node).is_some_and(|n| n.visible)
    }

    /// 표시 하위 노드 집합 `S` (자신 포함) — 자신이 표시 노드가 아니면 `None`.
    /// 순서는 **표시 순서의 전위 순회**(자신 -> 첫 자식의 하위 전체 -> 다음 자식 …, 자식 정렬은 `children` 과 같다)다 —
    /// 갤러리가 이 위치를 노드 순위(rank)로 쓴다. 그래서 열린 노드 자신의 소속이 하위 노드의 소속보다 앞선다.
    pub fn visible_subtree(&self, node: i64) -> Option<Vec<i64>> {
        if !self.is_visible(node) {
            return None;
        }
        let mut out = Vec::new();
        let mut stack = vec![node];
        while let Some(n) = stack.pop() {
            out.push(n);
            if let Some(kids) = self.children.get(&Some(n)) {
                stack.extend(kids.iter().rev().copied());
            }
        }
        Some(out)
    }

    /// `S` 에 합쳐 들어온 원래 노드까지 포함한 집합 `B` = `S ∪ { from | remap.to ∈ S }`
    pub fn origin_set(&self, subtree: &[i64]) -> Vec<i64> {
        let mut set: HashSet<i64> = subtree.iter().copied().collect();
        for n in subtree {
            if let Some(froms) = self.remap_sources.get(n) {
                set.extend(froms.iter().copied());
            }
        }
        let mut out: Vec<i64> = set.into_iter().collect();
        out.sort_unstable();
        out
    }

    /// JS 안전 정수(하위 53 비트)로 줄인 세대 값 — `search_index`/`search_assets` 의 `generation`
    pub fn generation(&self) -> i64 {
        (self.fingerprint & ((1u64 << 53) - 1)) as i64
    }
}

struct RawNode {
    parent: Option<i64>,
    depth: i64,
    title: String,
    sort_key: Option<String>,
}

/// 1단 노드 하위에서 지금까지 본 서로 다른 정렬 키 — 상한(`cap`)에 닿으면 더 담지 않는다 (메모리 상한)
#[derive(Default)]
struct RootKeys {
    keys: HashSet<String>,
    /// 빈 정렬 키 소속 수 — 각각 다른 키로 센다
    empties: i64,
}

impl RootKeys {
    fn distinct(&self) -> i64 {
        self.keys.len() as i64 + self.empties
    }

    fn add(&mut self, sort: &str, files: i64, cap: i64) {
        if self.distinct() >= cap {
            return;
        }
        if sort.is_empty() {
            self.empties += files;
        } else {
            self.keys.insert(sort.to_owned());
        }
    }
}

fn sort_children(ids: &mut [i64], nodes: &HashMap<i64, NodeView>) {
    ids.sort_by(|a, b| {
        let (x, y) = (&nodes[a], &nodes[b]);
        // sort_key NULL 은 맨 뒤
        let key = |n: &NodeView| (n.sort_key.is_none(), n.sort_key.clone());
        key(x)
            .cmp(&key(y))
            .then_with(|| x.title.cmp(&y.title))
            .then_with(|| a.cmp(b))
    });
}

/// 집계를 계산한다 — 소속 전체를 한 번 훑는 질의 한 번(`CENSUS_SQL`) + 노드·재매핑 두 번 + 분류 전 한 번.
pub(super) fn compute(
    conn: &Connection,
    plugin_ref: i64,
    provider_ref: i64,
    params: &StructParams,
    fingerprint: u64,
) -> rusqlite::Result<Census> {
    let kinds = params.kinds_json();
    let bind = rusqlite::params![plugin_ref, provider_ref, params.min_confidence, kinds, 0];

    // 1. 노드·재매핑
    let mut raw: HashMap<i64, RawNode> = HashMap::new();
    for row in conn
        .prepare_cached(NODES_SQL)?
        .query_map([plugin_ref, provider_ref], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                RawNode {
                    parent: r.get(1)?,
                    depth: r.get(2)?,
                    title: r.get(3)?,
                    sort_key: r.get(4)?,
                },
            ))
        })?
    {
        let (id, node) = row?;
        raw.insert(id, node);
    }
    let mut remap_sources: HashMap<i64, Vec<i64>> = HashMap::new();
    let mut origins: HashMap<i64, Vec<i64>> = HashMap::new();
    for row in conn
        .prepare_cached(REMAPS_SQL)?
        .query_map([plugin_ref, provider_ref], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?
    {
        let (from, to, origin) = row?;
        remap_sources.entry(to).or_default().push(from);
        if from == origin {
            origins.entry(to).or_default().push(origin);
        }
    }

    let min_members = i64::from(params.min_members.max(1));
    let root_of = |mut id: i64| -> i64 {
        while let Some(p) = raw[&id].parent {
            id = p;
        }
        id
    };

    // 2. 배치 위치별 건수 + 1단 노드별 서로 다른 정렬 키 수 (minMembers 판정용, 상한 `min_members` 까지만 센다)
    let mut own: HashMap<i64, i64> = HashMap::new();
    let mut root_keys: HashMap<i64, RootKeys> = HashMap::new();
    let (mut unclassified, mut review) = (0i64, 0i64);
    {
        let mut stmt = conn.prepare_cached(CENSUS_SQL)?;
        let rows = stmt.query_map(bind, |r| {
            Ok((
                r.get::<_, Option<i64>>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        for row in rows {
            match row? {
                (None, _, n) => unclassified += n,
                (Some(-1), _, n) => review += n,
                (Some(node), sort, n) => {
                    *own.entry(node).or_default() += n;
                    if min_members > 1 && raw.contains_key(&node) {
                        root_keys
                            .entry(root_of(node))
                            .or_default()
                            .add(sort.as_deref().unwrap_or(""), n, min_members);
                    }
                }
            }
        }
    }

    // 3. 하위 포함 합계 — 깊은 노드부터 부모에 더한다
    let mut order: Vec<i64> = raw.keys().copied().collect();
    order.sort_by_key(|id| std::cmp::Reverse(raw[id].depth));
    let mut total: HashMap<i64, i64> = raw
        .keys()
        .map(|id| (*id, own.get(id).copied().unwrap_or(0)))
        .collect();
    for id in &order {
        let t = total[id];
        if let Some(p) = raw[id].parent
            && let Some(slot) = total.get_mut(&p)
        {
            *slot += t;
        }
    }

    // 4. minMembers — 1단 노드 하위의 **서로 다른 정렬 키 수**가 미만이면 그 하위 트리째 숨기고 건수(파일 수)를
    //    "분류되지 않음" 으로 옮긴다. 정렬 키가 빈 문자열인 소속은 각각 다른 것으로 센다(정렬 정보가 없어 중복이라 단정 못 함)
    let small_roots: Vec<i64> = {
        let mut v: Vec<i64> = raw
            .iter()
            .filter(|(id, n)| {
                n.parent.is_none()
                    && total[id] > 0
                    && root_keys
                        .get(id)
                        .map_or(total[id], RootKeys::distinct)
                        < min_members
            })
            .map(|(id, _)| *id)
            .collect();
        v.sort_unstable();
        v
    };
    for r in &small_roots {
        unclassified += total[r];
    }
    let small_set: HashSet<i64> = small_roots.iter().copied().collect();

    let mut nodes: HashMap<i64, NodeView> = HashMap::with_capacity(raw.len());
    let mut small_nodes = Vec::new();
    for (id, n) in &raw {
        let under_small = small_set.contains(&root_of(*id));
        if under_small {
            small_nodes.push(*id);
        }
        nodes.insert(
            *id,
            NodeView {
                parent: n.parent,
                depth: n.depth,
                title: n.title.clone(),
                sort_key: n.sort_key.clone(),
                total: total[id],
                visible: total[id] > 0 && !under_small,
                merged_from: origins
                    .remove(id)
                    .map(|mut v| {
                        v.sort_unstable();
                        v
                    })
                    .unwrap_or_default(),
            },
        );
    }
    small_nodes.sort_unstable();

    // 5. 표시 자식 목록
    let mut children: HashMap<Option<i64>, Vec<i64>> = HashMap::new();
    for (id, n) in &nodes {
        if n.visible {
            children.entry(n.parent).or_default().push(*id);
        }
    }
    for list in children.values_mut() {
        sort_children(list, &nodes);
    }
    let classified = children
        .get(&None)
        .map(|roots| roots.iter().map(|r| nodes[r].total).sum())
        .unwrap_or(0);

    let unprocessed: i64 = conn
        .prepare_cached(UNPROCESSED_SQL)?
        .query_row(bind, |r| r.get(0))?;

    for sources in remap_sources.values_mut() {
        sources.sort_unstable();
    }
    Ok(Census {
        fingerprint,
        nodes,
        children,
        small_roots,
        small_nodes,
        remap_sources,
        classified,
        unclassified,
        review,
        unprocessed,
    })
}
