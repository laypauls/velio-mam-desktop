//! 그룹 시리즈 그리드 command 의 본문 — `struct_group_series`(카드 페이지)·`struct_group_series_index`(첫 글자 구간).
//!
//! 시리즈 = 그룹 범위 집계의 **1단 표시 노드**. 그룹에 보이는 모든 구성 트리의 1단 노드를 하나의 목록으로 합쳐 제목 키
//! (NFC + 소문자, 코드포인트 순 — 검색 이름 정렬의 `name_hi` 와 같은 키)로 정렬한다. 같은 키 순서라 첫 글자 구간
//! (`mam_search::coordinator::name_initial_bounds`)이 목록에서 연속이다. 합친 목록은 그룹 집계 지문 묶음을 키로 캐시한다 —
//! 구성·그룹이 바뀌면 지문이 달라져 자연히 다시 만든다 (페이지마다 재정렬하지 않는다).

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use mam_core::plugin_struct::{StructParams, StructScope};
use mam_core::query::{IndexKind, IndexSection, SearchIndex};
use mam_core::scan::IngestError;
use mam_plugin_runtime::{PluginStatus, ProviderKind};
use mam_search::coordinator::{name_initial_bounds, name_initial_slot};
use unicode_normalization::UnicodeNormalization;

use crate::struct_api::StructApi;
use crate::struct_dto::{
    EnrichmentRef, StructFail, StructSeriesItem, StructSeriesPage, params_from,
};
use crate::struct_enrich::enrichments_of;

/// 한 페이지 최대 카드 수
pub(crate) const MAX_SERIES_LIMIT: i64 = 200;
/// 커서 접두어 — 합친 목록의 위치 (`sr1:<n>`). 다른 형식은 `invalid_input`
const CURSOR_PREFIX: &str = "sr1:";
/// 캐시에 두는 그룹 수 상한 (넘으면 비운다)
const MAX_CACHED_GROUPS: usize = 16;

struct TreeRef {
    plugin_id: String,
    provider_id: String,
    /// manifest 의 구성 `shape` — 시리즈 그리드는 `series` 트리만 모은다
    shape: Option<&'static str>,
    enrichments: Vec<EnrichmentRef>,
    params: StructParams,
}

/// 시리즈 그리드가 모으는 구성 shape (`mam_plugin_manifest::SHAPES` 의 `series`)
const SERIES_SHAPE: &str = "series";

struct Entry {
    tree: usize,
    node_id: i64,
    title: String,
    count: i64,
    /// NFC + 소문자 정렬 키
    key: String,
}

/// 캐시 키 한 칸 — `(plugin_id, provider_id, 그룹 집계 지문, enrichments 지문)`.
/// 보강 provider 를 켜고 끄거나 동의가 바뀌면 `enrichments` 가 달라져 캐시된 목록(카드의 `enrichments` 포함)이 무효화된다
type Stamp = (String, String, u64, Vec<EnrichmentRef>);

/// 그룹 하나의 합친 시리즈 목록 (정렬 완료) + 첫 글자 구간
pub(crate) struct SeriesList {
    stamps: Vec<Stamp>,
    trees: Vec<TreeRef>,
    entries: Vec<Entry>,
    generation: i64,
    /// `(구간 키, 개수)` — 목록 순서, 빈 구간 없음
    sections: Vec<(String, i64)>,
}

#[derive(Default)]
pub(crate) struct SeriesCache(Mutex<HashMap<i64, Arc<SeriesList>>>);

impl SeriesCache {
    fn get(&self, group: i64, stamps: &[Stamp]) -> Option<Arc<SeriesList>> {
        let map = self.0.lock().unwrap_or_else(|p| p.into_inner());
        map.get(&group).filter(|l| l.stamps == stamps).cloned()
    }

    fn put(&self, group: i64, list: Arc<SeriesList>) {
        let mut map = self.0.lock().unwrap_or_else(|p| p.into_inner());
        if map.len() >= MAX_CACHED_GROUPS && !map.contains_key(&group) {
            map.clear();
        }
        map.insert(group, list);
    }
}

fn fold(text: &str) -> String {
    text.nfc().collect::<String>().to_lowercase()
}

/// 지문 묶음 -> JS 안전 정수 (FNV-1a, 하위 53 비트) — 목록이 바뀌면 달라진다
fn generation_of(group: i64, stamps: &[Stamp]) -> i64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |bytes: &[u8]| {
        for b in bytes {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x0100_0000_01b3);
    };
    eat(&group.to_le_bytes());
    for (p, v, fp, enrichments) in stamps {
        eat(p.as_bytes());
        eat(v.as_bytes());
        eat(&fp.to_le_bytes());
        for e in enrichments {
            eat(e.plugin_id.as_bytes());
            eat(e.source.as_bytes());
        }
    }
    i64::try_from(h & ((1u64 << 53) - 1)).unwrap_or(0)
}

fn parse_cursor(cursor: Option<&str>) -> Result<usize, StructFail> {
    match cursor {
        None => Ok(0),
        Some(c) => c
            .strip_prefix(CURSOR_PREFIX)
            .and_then(|n| n.parse::<usize>().ok())
            .ok_or(StructFail::Invalid("cursor")),
    }
}

impl StructApi {
    /// 그룹의 합친 시리즈 목록 — 없는 그룹은 `not_found`. 지문 묶음이 같으면 캐시를 쓴다
    fn series_list(&self, group_id: i64) -> Result<Arc<SeriesList>, StructFail> {
        let StructScope::Group(group) = Self::scope(Some(group_id))? else {
            return Err(StructFail::Invalid("groupId"));
        };
        if self.groups.ranges(group)?.is_none() {
            return Err(IngestError::NotFound.into());
        }
        let scope = StructScope::Group(group);
        // `trees_in` 과 같은 구성 집합 — 활성·Ok 플러그인의 구성 provider (제목 로케일은 쓰지 않으므로 `en`)
        let mut trees: Vec<TreeRef> = Vec::new();
        let mut censuses = Vec::new();
        for info in self.runtime.list("en") {
            if !(info.enabled && info.status == PluginStatus::Ok) {
                continue;
            }
            for p in info
                .providers
                .iter()
                .filter(|p| p.kind == ProviderKind::Structure)
            {
                let Some(opts) = p.structure else { continue };
                let Ok(view) = self.runtime.struct_view_spec(&info.id, &p.id, "en") else {
                    continue;
                };
                let params = params_from(&p.asset_kinds, opts, &view);
                let census = match self.svc.census_in(scope, &info.id, &p.id, &params) {
                    Ok(c) => c,
                    // 아직 한 번도 기록되지 않은 구성 — 보이는 노드가 없다
                    Err(IngestError::NotFound) => continue,
                    Err(e) => return Err(e.into()),
                };
                trees.push(TreeRef {
                    plugin_id: info.id.clone(),
                    provider_id: p.id.clone(),
                    shape: opts.shape,
                    enrichments: enrichments_of(&self.runtime, &info.id, &p.id),
                    params,
                });
                censuses.push(census);
            }
        }
        // `shape == series` 트리만 합친다 — 그런 트리가 하나도 없으면(shape 를 선언하지 않은 사용자 구성뿐) 지금처럼 전부 합친다 (명세 Q11)
        if trees.iter().any(|t| t.shape == Some(SERIES_SHAPE)) {
            (trees, censuses) = trees
                .into_iter()
                .zip(censuses)
                .filter(|(t, _)| t.shape == Some(SERIES_SHAPE))
                .unzip();
        }
        let mut order: Vec<usize> = (0..trees.len()).collect();
        order.sort_by(|a, b| {
            (&trees[*a].plugin_id, &trees[*a].provider_id)
                .cmp(&(&trees[*b].plugin_id, &trees[*b].provider_id))
        });
        let stamps: Vec<Stamp> = order
            .iter()
            .map(|i| {
                (
                    trees[*i].plugin_id.clone(),
                    trees[*i].provider_id.clone(),
                    censuses[*i].fingerprint,
                    trees[*i].enrichments.clone(),
                )
            })
            .collect();
        if let Some(hit) = self.series.get(group, &stamps) {
            return Ok(hit);
        }

        let mut entries = Vec::new();
        for (ti, census) in censuses.iter().enumerate() {
            for id in census.children.get(&None).map_or(&[][..], Vec::as_slice) {
                let Some(n) = census.nodes.get(id).filter(|n| n.visible) else {
                    continue;
                };
                entries.push(Entry {
                    tree: ti,
                    node_id: *id,
                    title: n.title.clone(),
                    count: n.total,
                    key: fold(&n.title),
                });
            }
        }
        entries.sort_by(|a, b| {
            a.key
                .cmp(&b.key)
                .then_with(|| a.title.cmp(&b.title))
                .then_with(|| {
                    (&trees[a.tree].plugin_id, &trees[a.tree].provider_id)
                        .cmp(&(&trees[b.tree].plugin_id, &trees[b.tree].provider_id))
                })
                .then_with(|| a.node_id.cmp(&b.node_id))
        });
        let bounds = name_initial_bounds();
        let mut per_slot = vec![0i64; bounds.len()];
        for e in &entries {
            if let Some(c) = per_slot.get_mut(name_initial_slot(&bounds, &e.title)) {
                *c += 1;
            }
        }
        let sections = bounds
            .iter()
            .zip(per_slot)
            .filter(|(_, c)| *c > 0)
            .map(|((k, _), c)| (k.clone(), c))
            .collect();
        let list = Arc::new(SeriesList {
            generation: generation_of(group, &stamps),
            stamps,
            trees,
            entries,
            sections,
        });
        self.series.put(group, Arc::clone(&list));
        Ok(list)
    }

    /// 그룹 시리즈 카드 한 페이지 — 인자 검사(`groupId`·`limit`·`cursor`) -> 그룹 존재(`not_found`).
    /// 대표 자산은 페이지의 카드를 구성별로 묶어 구성당 질의 1회로 구한다 (보통 구성 1개 = 질의 1회)
    pub fn group_series(
        &self,
        group_id: i64,
        cursor: Option<&str>,
        limit: i64,
    ) -> Result<StructSeriesPage, StructFail> {
        Self::scope(Some(group_id))?;
        if !(1..=MAX_SERIES_LIMIT).contains(&limit) {
            return Err(StructFail::Invalid("limit"));
        }
        let start = parse_cursor(cursor)?;
        let limit = usize::try_from(limit).map_err(|_| StructFail::Invalid("limit"))?;
        let list = self.series_list(group_id)?;
        let total = list.entries.len();
        let begin = start.min(total);
        let end = begin.saturating_add(limit).min(total);
        let page = &list.entries[begin..end];

        let mut by_tree: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (i, e) in page.iter().enumerate() {
            by_tree.entry(e.tree).or_default().push(i);
        }
        let mut covers: Vec<Option<i64>> = vec![None; page.len()];
        for (ti, slots) in by_tree {
            let tree = &list.trees[ti];
            let nodes: Vec<i64> = slots.iter().map(|i| page[*i].node_id).collect();
            let found = self.svc.series_covers(
                StructScope::Group(group_id),
                &tree.plugin_id,
                &tree.provider_id,
                &tree.params,
                &nodes,
            )?;
            for (slot, cover) in slots.into_iter().zip(found) {
                covers[slot] = cover;
            }
        }
        let items = page
            .iter()
            .zip(covers)
            .map(|(e, cover)| {
                let tree = &list.trees[e.tree];
                StructSeriesItem {
                    plugin_id: tree.plugin_id.clone(),
                    provider_id: tree.provider_id.clone(),
                    node_id: e.node_id,
                    title: e.title.clone(),
                    count: e.count,
                    cover_asset_id: cover,
                    enrichments: tree.enrichments.clone(),
                }
            })
            .collect();
        Ok(StructSeriesPage {
            items,
            next_cursor: (end < total).then(|| format!("{CURSOR_PREFIX}{end}")),
            total: i64::try_from(total).unwrap_or(i64::MAX),
        })
    }

    /// 그룹 시리즈 목록의 첫 글자 구간 — `search_index` 의 이름 정렬과 같은 구간 키. 빈 구간은 없고 Σcount = total
    pub fn group_series_index(&self, group_id: i64) -> Result<SearchIndex, StructFail> {
        Self::scope(Some(group_id))?;
        let list = self.series_list(group_id)?;
        Ok(SearchIndex {
            total: i64::try_from(list.entries.len()).unwrap_or(i64::MAX),
            generation: list.generation,
            kind: IndexKind::Initial,
            sections: list
                .sections
                .iter()
                .map(|(key, count)| IndexSection {
                    key: key.clone(),
                    label: None,
                    count: *count,
                })
                .collect(),
        })
    }
}

#[cfg(test)]
#[path = "struct_series_tests.rs"]
mod tests;
