//! 집계 질의 행의 누적 — 전역은 질의 1회, 그룹은 폴더 범위마다 1회 실행한 행을 같은 방식으로 합산한다 (명세 §3.3).

use std::collections::{HashMap, HashSet};

/// 1단 노드 하위에서 지금까지 본 서로 다른 정렬 키 — 상한(`cap`)에 닿으면 더 담지 않는다 (메모리 상한)
#[derive(Default)]
pub(super) struct RootKeys {
    keys: HashSet<String>,
    /// 빈 정렬 키 소속 수 — 각각 다른 키로 센다
    empties: i64,
}

impl RootKeys {
    pub(super) fn distinct(&self) -> i64 {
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

/// 집계 질의의 한 행 — `(eff, sk, ex, count, ids)`
pub(super) type CensusRow = (Option<i64>, Option<String>, i64, i64, Option<String>);

/// 쉼표로 이은 asset_id 목록을 정렬해 돌려준다 — 상한(`cap`)을 넘거나 형식이 틀리면 `None`
pub(super) fn parse_ids(text: &str, cap: usize) -> Option<Vec<i64>> {
    let mut ids = Vec::new();
    for part in text.split(',') {
        if ids.len() >= cap {
            return None;
        }
        ids.push(part.parse().ok()?);
    }
    // 집계 순서는 보장되지 않는다 (GROUP BY 정렬기)
    ids.sort_unstable();
    Some(ids)
}

/// id 목록 누적 — 행마다 목록을 이어 붙이고 합계가 상한을 넘으면 `None` (SQL 경로로 둔다). 마지막에 정렬한다
struct IdList(Option<Vec<i64>>);

impl IdList {
    fn add(&mut self, text: Option<String>, cap: usize) {
        let Some(list) = &mut self.0 else { return };
        match text.and_then(|t| parse_ids(&t, cap)) {
            Some(part) if list.len() + part.len() <= cap => list.extend(part),
            _ => self.0 = None,
        }
    }

    fn finish(self) -> Option<Vec<i64>> {
        self.0.map(|mut v| {
            v.sort_unstable();
            v
        })
    }
}

/// 행 누적기
pub(super) struct Tally {
    min_members: i64,
    id_cap: usize,
    /// 배치 위치별 건수
    pub(super) own: HashMap<i64, i64>,
    /// 1단 노드별 서로 다른 정렬 키 수 (minMembers 판정용, 상한 `min_members` 까지만 센다)
    pub(super) root_keys: HashMap<i64, RootKeys>,
    pub(super) unclassified: i64,
    pub(super) review: i64,
    pub(super) excluded: i64,
    unclassified_ids: IdList,
    review_ids: IdList,
}

impl Tally {
    pub(super) fn new(min_members: i64, id_cap: usize) -> Self {
        Self {
            min_members,
            id_cap,
            own: HashMap::new(),
            root_keys: HashMap::new(),
            unclassified: 0,
            review: 0,
            excluded: 0,
            // 목록은 행이 없으면 빈 목록이다 (건수 0 과 일치) — 상한 초과·형식 오류만 `None`
            unclassified_ids: IdList(Some(Vec::new())),
            review_ids: IdList(Some(Vec::new())),
        }
    }

    /// 행 하나를 더한다. `root_of` = 노드의 1단 조상 (알 수 없는 노드면 `None`)
    pub(super) fn add(&mut self, row: CensusRow, root_of: impl Fn(i64) -> Option<i64>) {
        match row {
            (None, _, 1, n, _) => self.excluded += n,
            (None, _, _, n, ids) => {
                self.unclassified += n;
                self.unclassified_ids.add(ids, self.id_cap);
            }
            (Some(-1), _, _, n, ids) => {
                self.review += n;
                self.review_ids.add(ids, self.id_cap);
            }
            (Some(node), sort, _, n, _) => {
                *self.own.entry(node).or_default() += n;
                if self.min_members > 1
                    && let Some(root) = root_of(node)
                {
                    self.root_keys.entry(root).or_default().add(
                        sort.as_deref().unwrap_or(""),
                        n,
                        self.min_members,
                    );
                }
            }
        }
    }

    /// 두 id 목록을 꺼낸다 (한 번만 부른다)
    pub(super) fn take_ids(&mut self) -> (Option<Vec<i64>>, Option<Vec<i64>>) {
        let un = std::mem::replace(&mut self.unclassified_ids, IdList(None));
        let rv = std::mem::replace(&mut self.review_ids, IdList(None));
        (un.finish(), rv.finish())
    }
}
