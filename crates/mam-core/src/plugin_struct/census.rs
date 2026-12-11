//! 구성 집계(Census) — 배치 위치별 건수를 하위 포함 합계·minMembers·표시 노드 트리로 만든다 (명세 §2.2·§2.3).
//!
//! SQL 이 숨김·범위·종류·파일 없음을 이미 걸러 준 건수를 받으므로, 여기서는 순수 Rust 로 합계와 작은 1단 노드 판정만 한다.
//! 숨김 폴더에만 있는 노드는 합계 0 이라 표시 노드가 아니다(V13) — 노드 행은 지우지 않는다.

use std::collections::{HashMap, HashSet};

use rusqlite::Connection;

use super::StructParams;
use super::census_tally::{RootKeys, Tally};
use super::exclude::{self, ExcludeSlot};
use super::placement::{
    NODES_SQL, REMAPS_SQL, UNPROCESSED_RANGE_SQL, UNPROCESSED_SQL, census_range_sql, census_sql,
};
use crate::library_groups::FolderRange;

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
    /// 분류되지 않음 = eff NULL 중 다른 구성 제외 뒤 + 작은 1단 노드 합계
    pub unclassified: i64,
    pub review: i64,
    pub unprocessed: i64,
    /// 다른 구성에 분류돼 뺀 건수 (시험·로그용, IPC 미전송)
    pub excluded: i64,
    /// 집계 때 해석한 제외 슬롯 — 갤러리·건수 질의가 그대로 바인딩 (빈 목록 = 제외 없음)
    pub(crate) exclude: Vec<ExcludeSlot>,
    /// 기본 필터의 "분류되지 않음" 자산 id (오름차순) — 기본 필터 가상 페이지가 SQL 없이 이 목록을 이진 탐색한다 (명세 F1).
    /// `None` = 목록이 상한을 넘었거나 작은 1단 노드 소속이 섞여 있어 SQL 경로를 쓴다
    pub(super) unclassified_ids: Option<Vec<i64>>,
    /// 기본 필터의 "확인 필요" 자산 id (오름차순) — `None` = 상한 초과
    pub(super) review_ids: Option<Vec<i64>>,
}

/// id 목록 상한 기본값 — 목록 하나당 8 B × 262,144 = 2 MiB (집계당 최대 4 MiB). 100만 건 합성 데이터의 "분류되지 않음"(2.8%)은
/// 이 상한의 11% 라 여유가 있다. 상한을 넘는다는 것은 소속의 4분의 1 이상이 분류되지 않았다는 뜻이라 SQL 경로가 `asset_id` 순으로
/// 훑어도 첫 페이지(100건)를 수백 행 안에 채운다(분포가 한쪽에 몰리지 않는 한). 목록은 집계 캐시(최대 32 구성)에 머무르므로 상한이 곧 메모리 상한이다.
pub const DEFAULT_ID_LIST_CAP: usize = 262_144;

impl Census {
    /// 기본 필터의 "분류되지 않음" id 목록 (오름차순) — 없으면 SQL 경로
    pub fn unclassified_ids(&self) -> Option<&[i64]> {
        self.unclassified_ids.as_deref()
    }

    /// 기본 필터의 "확인 필요" id 목록 (오름차순) — 없으면 SQL 경로
    pub fn review_ids(&self) -> Option<&[i64]> {
        self.review_ids.as_deref()
    }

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

pub(super) fn sort_children(ids: &mut [i64], nodes: &HashMap<i64, NodeView>) {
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

/// 분류 전(소속 행 없음) 자산 수 — `bind5` = `[plugin_ref, provider_ref, min_confidence, kinds_json, 0]`. 범위가 있으면 폴더 범위별 합
fn unprocessed_count(
    conn: &Connection,
    bind5: [&dyn rusqlite::ToSql; 5],
    ranges: Option<&[FolderRange]>,
) -> rusqlite::Result<i64> {
    match ranges {
        None => conn
            .prepare_cached(UNPROCESSED_SQL)?
            .query_row(bind5, |r| r.get(0)),
        Some(ranges) => {
            let mut sum = 0i64;
            let mut stmt = conn.prepare_cached(UNPROCESSED_RANGE_SQL)?;
            for r in ranges {
                let mut b = bind5.to_vec();
                b.extend::<[&dyn rusqlite::ToSql; 3]>([&r.volume_id, &r.lo, &r.hi]);
                sum += stmt.query_row(b.as_slice(), |row| row.get::<_, i64>(0))?;
            }
            Ok(sum)
        }
    }
}

/// 레지스트리에 아직 없는(한 번도 기록되지 않은) 구성의 "분류 전" 수 — 대상 종류·적용 범위(플러그인이 등록돼 있으면 그 범위)·숨김 규칙을 따르는
/// 활성 자산 전부. 읽기만 한다(레지스트리 행을 만들지 않는다 — db.md §2). `plugin_ref` 가 없으면 `-1`(범위 행 없음 = 전체)
pub(super) fn unprocessed_unregistered(
    conn: &Connection,
    plugin_ref: Option<i64>,
    params: &StructParams,
    ranges: Option<&[FolderRange]>,
) -> rusqlite::Result<i64> {
    let (pr, vr, zero) = (plugin_ref.unwrap_or(-1), -1i64, 0i64);
    let kinds = params.kinds_json();
    let bind5: [&dyn rusqlite::ToSql; 5] = [&pr, &vr, &params.min_confidence, &kinds, &zero];
    unprocessed_count(conn, bind5, ranges)
}

/// 집계를 계산한다 — 소속 전체를 한 번 훑는 질의 한 번(`census_sql`) + 노드·재매핑 두 번 + 분류 전 한 번.
/// `ranges` = `Some` 이면 **그룹 집계** — 폴더 범위마다 `census_range_sql`·`UNPROCESSED_RANGE_SQL` 을 실행해 합산하고(빈 범위 = 모두 0),
/// 합계가 0 인 노드는 `nodes` 에 담지 않는다 (메모리). `None` 은 전역 집계.
/// `id_cap` = "분류되지 않음"·"확인 필요" id 목록 상한 ([`DEFAULT_ID_LIST_CAP`]) — 넘으면 그 목록은 만들지 않는다.
pub(super) fn compute(
    conn: &Connection,
    plugin_ref: i64,
    provider_ref: i64,
    params: &StructParams,
    fingerprint: u64,
    id_cap: usize,
    ranges: Option<&[FolderRange]>,
) -> rusqlite::Result<Census> {
    let kinds = params.kinds_json();
    let exclude = exclude::resolve(conn, plugin_ref, &params.exclude_by)?;
    let zero = 0i64;
    let bind5: [&dyn rusqlite::ToSql; 5] = [
        &plugin_ref,
        &provider_ref,
        &params.min_confidence,
        &kinds,
        &zero,
    ];
    let mut bind: Vec<&dyn rusqlite::ToSql> = bind5.to_vec();
    bind.extend(exclude::binds(&exclude));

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

    // 2. 배치 위치별 건수 + 1단 노드별 서로 다른 정렬 키 수 (minMembers 판정용, 상한 `min_members` 까지만 센다).
    //    전역은 질의 1회, 그룹은 폴더 범위마다 `census_range_sql` 1회 — 행은 같은 누적기에 더한다 (id 목록은 이어 붙여 정렬)
    let mut tally = Tally::new(min_members, id_cap);
    {
        let root_lookup = |node: i64| raw.contains_key(&node).then(|| root_of(node));
        let mut scan = |sql: &str, binds: &[&dyn rusqlite::ToSql]| -> rusqlite::Result<()> {
            let mut stmt = conn.prepare_cached(sql)?;
            let rows = stmt.query_map(binds, |r| {
                Ok((
                    r.get::<_, Option<i64>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, Option<String>>(4)?,
                ))
            })?;
            for row in rows {
                tally.add(row?, root_lookup);
            }
            Ok(())
        };
        match ranges {
            None => scan(&census_sql(exclude.len()), bind.as_slice())?,
            Some(ranges) => {
                let sql = census_range_sql(exclude.len());
                for r in ranges {
                    let mut b = bind.clone();
                    b.extend::<[&dyn rusqlite::ToSql; 3]>([&r.volume_id, &r.lo, &r.hi]);
                    scan(&sql, b.as_slice())?;
                }
            }
        }
    }
    let (unclassified_ids, review_ids) = tally.take_ids();
    let Tally {
        own,
        root_keys,
        mut unclassified,
        review,
        excluded,
        ..
    } = tally;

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
                    && root_keys.get(id).map_or(total[id], RootKeys::distinct) < min_members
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

    // 그룹 집계는 합계가 0 인 노드를 담지 않는다 — 그룹 소속이 없는 노드는 표시도 건수 질의도 필요 없다 (메모리)
    let mut nodes: HashMap<i64, NodeView> =
        HashMap::with_capacity(if ranges.is_some() { 0 } else { raw.len() });
    let mut small_nodes = Vec::new();
    for (id, n) in &raw {
        if ranges.is_some() && total[id] == 0 {
            continue;
        }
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
    let small_nodes_empty = small_roots.is_empty();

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

    let unprocessed = unprocessed_count(conn, bind5, ranges)?;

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
        excluded,
        exclude,
        // 작은 1단 노드 소속이 "분류되지 않음"에 섞이면 목록에 없는 id 가 생긴다 — SQL 경로로 둔다
        unclassified_ids: if small_nodes_empty {
            unclassified_ids
        } else {
            None
        },
        review_ids,
    })
}
