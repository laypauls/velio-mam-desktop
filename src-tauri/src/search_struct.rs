//! 구성 노드 갤러리 검색 분기 (`filters.structNode` 가 있을 때) — Tantivy 를 거치지 않고 `mam_core::plugin_struct::StructService` 로
//! SQLite 에서 직접 읽는다 (명세 §7.3). 구성 소속은 수정·재매핑·`minMembers`·숨김 때문에 **조회 시점**에만 위치가 정해져 파생 인덱스에
//! 둘 수 없다(V8(a)).
//!
//! 허용 요청(O1): 질의 없음 + 정렬 필드 `structOrder`(asc/desc) + 반영 필터는 `mediaTypes`(manifest 종류와 교집합)·`includeOffline`·
//! `includeMissing` 뿐(+ 라이브러리 그룹 `groupId` — 그룹 ∩ 노드). 그 밖의 필터가 기본값이 아니거나 질의가 있으면 `invalid_input("structNode")`. 플러그인이 활성·Ok·구성 provider 가
//! 아니면(resolver 가 `None`) `not_found`. 커서는 `st1:` 형식(mam-core)이며 아니면 `invalid_input`.
//!
//! 내림차순은 같은 질의의 반대 방향이다: 커서 요청은 방향을 뒤집고, 첫 페이지·`at` 은 끝에서부터 읽은 뒤 순서를 뒤집는다.

use std::sync::{Arc, OnceLock};
use std::time::Instant;

use mam_core::plugin_struct::{NodeSel, PageRequest, StructParams, StructScope, StructService};
use mam_core::query::{
    IndexKind, IndexSection, MediaKind, PageDirection, SearchFilters, SearchIndex,
    SearchIndexRequest, SearchPage, SearchRequest, SortDirection, SortField, SortSpec,
    StructNodeFilter, StructNodeSel, StructVirtualNode,
};
use mam_core::scan::IngestError;
use mam_search::coordinator::MAX_PAGE_LIMIT;

use crate::search_service::{SearchFailure, SearchService};

/// `(pluginId, providerId)` -> manifest 값. 플러그인이 활성·Ok·해당 구성 provider 가 아니면 `None`
pub type StructResolver = Arc<dyn Fn(&str, &str) -> Option<StructParams> + Send + Sync>;

/// `lib.rs` 가 `SearchService::set_struct_view` 로 한 번 연결한다 (연결 전 구성 요청은 `not_found`)
pub(crate) struct StructView {
    service: Arc<StructService>,
    resolver: StructResolver,
}

pub(crate) type StructSlot = OnceLock<StructView>;

fn invalid(what: &'static str) -> SearchFailure {
    SearchFailure::Ingest(IngestError::InvalidInput(what))
}

/// 구성 보기가 반영하지 않는 필터가 기본값이 아니거나 질의·다른 정렬이 있으면 거부한다 (O1)
fn check_shape(query: &str, filters: &SearchFilters, sort: SortSpec) -> Result<(), SearchFailure> {
    let mut rest = filters.clone();
    rest.media_types = Vec::new();
    rest.include_offline = true;
    rest.include_missing = false;
    rest.struct_node = None;
    rest.group_id = None; // 그룹 ∩ 노드 — `group_scope` 가 검증한다
    if !query.trim().is_empty() || sort.field != SortField::StructOrder || !rest.is_default() {
        return Err(invalid("structNode"));
    }
    Ok(())
}

/// `filters.groupId` -> 집계 범위. `< 1` 은 `invalid_input("groupId")`, 없는 그룹은 집계 단계에서 `not_found`
fn group_scope(filters: &SearchFilters) -> Result<StructScope, SearchFailure> {
    match filters.group_id {
        None => Ok(StructScope::All),
        Some(g) if g < 1 => Err(invalid("groupId")),
        Some(g) => Ok(StructScope::Group(g)),
    }
}

fn node_sel(sel: StructNodeSel) -> NodeSel {
    match sel {
        StructNodeSel::Node(n) => NodeSel::Node(n),
        StructNodeSel::Virtual(StructVirtualNode::Unclassified) => NodeSel::Unclassified,
        StructNodeSel::Virtual(StructVirtualNode::Review) => NodeSel::Review,
    }
}

fn kind_name(k: MediaKind) -> &'static str {
    match k {
        MediaKind::Image => "image",
        MediaKind::Video => "video",
        MediaKind::Audio => "audio",
    }
}

impl SearchService {
    /// 구성 보기 연결 — `service` 는 구성 command 와 같은 인스턴스(집계 캐시 공유), `resolver` 는 manifest 값을 준다
    pub fn set_struct_view(&self, service: Arc<StructService>, resolver: StructResolver) {
        let _ = self.struct_view.set(StructView { service, resolver });
    }

    fn struct_params(
        &self,
        f: &StructNodeFilter,
    ) -> Result<(&StructService, StructParams), SearchFailure> {
        let view = self
            .struct_view
            .get()
            .ok_or(SearchFailure::Ingest(IngestError::NotFound))?;
        let params = (view.resolver)(&f.plugin_id, &f.provider_id)
            .ok_or(SearchFailure::Ingest(IngestError::NotFound))?;
        Ok((&view.service, params))
    }

    /// 구성 보기가 반영하는 세 필터(`mediaTypes`·`includeOffline`·`includeMissing`)를 담은 요청 — 페이지·건수 질의가 공유한다
    fn filter_request(
        &self,
        sel: NodeSel,
        filters: &SearchFilters,
    ) -> Result<PageRequest, SearchFailure> {
        let online_volumes = if filters.include_offline {
            None
        } else {
            Some(
                self.query
                    .online_volume_ids()?
                    .into_iter()
                    .filter_map(|v| i64::try_from(v).ok())
                    .collect(),
            )
        };
        Ok(PageRequest {
            sel,
            limit: 1,
            cursor: None,
            backward: false,
            at: None,
            include_missing: filters.include_missing,
            online_volumes,
            media_types: filters
                .media_types
                .iter()
                .map(|k| kind_name(*k).to_owned())
                .collect(),
        })
    }

    /// `search_assets` 의 구성 분기 (blocking)
    pub(crate) fn struct_search(
        &self,
        f: &StructNodeFilter,
        req: &SearchRequest,
    ) -> Result<SearchPage, SearchFailure> {
        let started = Instant::now();
        check_shape(&req.query, &req.filters, req.sort)?;
        let limit = usize::try_from(req.limit)
            .ok()
            .filter(|l| (1..=MAX_PAGE_LIMIT).contains(l))
            .ok_or_else(|| invalid("limit"))?;
        let at = match req.at {
            Some(a) if a < 0 => return Err(invalid("at")),
            other => other,
        };
        let backward = req.direction == Some(PageDirection::Backward);
        if backward && req.cursor.is_none() {
            return Err(invalid("direction"));
        }
        let (svc, params) = self.struct_params(f)?;
        let scope = group_scope(&req.filters)?;
        let sel = node_sel(f.node);
        let mut page_req = self.filter_request(sel, &req.filters)?;
        page_req.limit = limit;
        page_req.cursor = req.cursor.clone();
        page_req.backward = backward;
        page_req.at = at;
        let desc = req.sort.direction == SortDirection::Desc;
        let mut want_at = 0;
        if desc {
            // 내림차순 = 오름차순의 반대 방향. 커서가 없으면 끝에서 `limit` 개를 읽는다
            if page_req.cursor.is_some() {
                page_req.backward = !backward;
            } else {
                // 필터를 반영한 건수 — 페이지 `total` 과 같은 값이어야 끝 위치가 맞는다
                let total =
                    svc.total_in(scope, &f.plugin_id, &f.provider_id, &params, &page_req)?;
                want_at = at.unwrap_or(0);
                let take = i64::try_from(limit)
                    .unwrap_or(i64::MAX)
                    .min((total - want_at).max(0));
                if take == 0 {
                    page_req.at = Some(total);
                    page_req.limit = 1;
                } else {
                    page_req.at = Some(total - want_at - take);
                    page_req.limit = usize::try_from(take).unwrap_or(limit);
                }
            }
        }
        let mut page = svc.page_in(scope, &f.plugin_id, &f.provider_id, &params, &page_req)?;
        if desc {
            page.ids.reverse();
            std::mem::swap(&mut page.next_cursor, &mut page.prev_cursor);
            page.start_offset = if page.ids.is_empty() {
                want_at
            } else {
                (page.total - page.start_offset - page.ids.len() as i64).max(0)
            };
        }
        Ok(SearchPage {
            items: self.query.hydrate(&page.ids)?,
            total: page.total,
            next_cursor: page.next_cursor,
            prev_cursor: page.prev_cursor,
            start_offset: page.start_offset,
            generation: page.generation,
            total_is_estimate: false,
            took_ms: i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX),
            degraded: None,
        })
    }

    /// `search_index` 의 구성 분기 — 구간 없는 한 덩어리 (blocking)
    pub(crate) fn struct_index(
        &self,
        f: &StructNodeFilter,
        req: &SearchIndexRequest,
    ) -> Result<SearchIndex, SearchFailure> {
        check_shape(&req.query, &req.filters, req.sort)?;
        let (svc, params) = self.struct_params(f)?;
        let scope = group_scope(&req.filters)?;
        let census = svc.census_in(scope, &f.plugin_id, &f.provider_id, &params)?;
        let page_req = self.filter_request(node_sel(f.node), &req.filters)?;
        let total = svc.total_in(scope, &f.plugin_id, &f.provider_id, &params, &page_req)?;
        Ok(SearchIndex {
            total,
            generation: census.generation(),
            kind: IndexKind::None,
            sections: vec![IndexSection {
                key: "all".to_owned(),
                label: None,
                count: total,
            }],
        })
    }
}

#[cfg(test)]
#[path = "search_struct_tests.rs"]
mod tests;
