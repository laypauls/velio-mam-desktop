//! 구성 트리 탐색 — 자식 목록·경로·노드 검색 (명세 §2.5). 모두 [`Census`] 의 **표시 노드**만 대상으로 하는 메모리 연산이다.

use serde::Serialize;
use unicode_normalization::UnicodeNormalization;

use super::census::Census;
use crate::scan::IngestError;

/// 트리 노드 한 칸 (계약 `StructNodeInfo`)
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeInfo {
    pub node_id: i64,
    pub title: String,
    pub depth: i64,
    /// 하위 포함 건수
    pub count: i64,
    pub has_children: bool,
    /// 다른 노드가 합쳐져 있다 (merged 배지)
    pub merged: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChildrenPage {
    pub items: Vec<NodeInfo>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PathEntry {
    pub node_id: i64,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NodePath {
    pub path: Vec<PathEntry>,
    pub count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeMatch {
    #[serde(flatten)]
    pub info: NodeInfo,
    pub path: Vec<PathEntry>,
}

/// 자식 목록 한 번에 돌려주는 최대 수
pub const MAX_CHILDREN_LIMIT: usize = 500;
/// 노드 검색 결과 최대 수
pub const MAX_FIND_LIMIT: usize = 50;
const CURSOR_PREFIX: &str = "c1:";

fn info(census: &Census, id: i64) -> Option<NodeInfo> {
    let n = census.nodes.get(&id)?;
    Some(NodeInfo {
        node_id: id,
        title: n.title.clone(),
        depth: n.depth,
        count: n.total,
        has_children: census
            .children
            .get(&Some(id))
            .is_some_and(|k| !k.is_empty()),
        merged: !n.merged_from.is_empty(),
    })
}

/// 루트에서 `node` 까지의 경로 — 표시 여부와 무관하게 부모 사슬을 따른다 (제안 경로처럼 표시되지 않는 노드에도 쓴다)
pub fn path_entries(census: &Census, node: i64) -> Vec<PathEntry> {
    let mut out = Vec::new();
    let mut cur = Some(node);
    while let Some(id) = cur {
        let Some(n) = census.nodes.get(&id) else {
            break;
        };
        out.push(PathEntry {
            node_id: id,
            title: n.title.clone(),
        });
        cur = n.parent;
    }
    out.reverse();
    out
}

/// 자식(표시 노드만). `parent = None` 은 1단. 부모가 표시 노드가 아니면 `NotFound`.
/// 커서는 정렬된 자식 목록의 위치(`c1:<n>`)다 — 형식이 다르면 `InvalidInput`.
pub fn children_page(
    census: &Census,
    parent: Option<i64>,
    cursor: Option<&str>,
    limit: usize,
) -> Result<ChildrenPage, IngestError> {
    if limit == 0 || limit > MAX_CHILDREN_LIMIT {
        return Err(IngestError::InvalidInput("limit"));
    }
    if parent.is_some_and(|p| !census.is_visible(p)) {
        return Err(IngestError::NotFound);
    }
    let start = match cursor {
        None => 0,
        Some(c) => c
            .strip_prefix(CURSOR_PREFIX)
            .and_then(|n| n.parse::<usize>().ok())
            .ok_or(IngestError::InvalidInput("cursor"))?,
    };
    let all = census
        .children
        .get(&parent)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let end = start.saturating_add(limit).min(all.len());
    let items = all
        .get(start..end)
        .unwrap_or(&[])
        .iter()
        .filter_map(|id| info(census, *id))
        .collect();
    Ok(ChildrenPage {
        items,
        next_cursor: (end < all.len()).then(|| format!("{CURSOR_PREFIX}{end}")),
    })
}

/// 표시 노드의 경로. 표시 노드가 아니면 `NotFound`.
pub fn node_path(census: &Census, node: i64) -> Result<NodePath, IngestError> {
    if !census.is_visible(node) {
        return Err(IngestError::NotFound);
    }
    Ok(NodePath {
        path: path_entries(census, node),
        count: census.nodes[&node].total,
    })
}

fn fold(text: &str) -> String {
    text.nfc().collect::<String>().to_lowercase()
}

/// 제목에 대한 NFC·소문자 부분 일치 (표시 노드만). 제목이 질의로 시작하는 것을 앞에, 그다음 얕은 깊이·제목·id 순.
/// 빈 질의는 빈 결과. `limit` 는 1..=50 으로 맞춘다.
pub fn find_nodes(census: &Census, query: &str, limit: usize) -> Vec<NodeMatch> {
    let needle = fold(query.trim());
    if needle.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<(bool, i64, String, i64)> = census
        .nodes
        .iter()
        .filter(|(_, n)| n.visible)
        .filter_map(|(id, n)| {
            let folded = fold(&n.title);
            folded
                .contains(&needle)
                .then(|| (!folded.starts_with(&needle), n.depth, folded, *id))
        })
        .collect();
    hits.sort();
    hits.into_iter()
        .take(limit.clamp(1, MAX_FIND_LIMIT))
        .filter_map(|(_, _, _, id)| {
            Some(NodeMatch {
                info: info(census, id)?,
                path: path_entries(census, id),
            })
        })
        .collect()
}
