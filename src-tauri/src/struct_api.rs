//! 플러그인 구성 보기 command 의 본문 (명세 §7.2) — Tauri 상태·`spawn_blocking` 과 분리해 시험할 수 있게 한 서비스.
//!
//! 모든 구성 command 는 플러그인이 **설치·활성·상태 Ok** 이고 그 id 의 구성 provider 가 있을 때만 받는다(`ProviderInvoker::provider`).
//! 꺼졌거나 깨졌으면 `plugin_disabled`(트리가 보이지 않는 상태), 없는 플러그인·구성이면 `not_found`. 인자 상한은 여기서 검사한다.
//! 오류 변환은 [`struct_error`] 한 곳이다. 편집이 성공하면 `plugin://struct-changed` 를 바로 보낸다(피드의 스로틀 경로와 별개).

use std::sync::Arc;

use mam_core::library_groups::LibraryGroups;
use mam_core::plugin_struct::nav::{NodeInfo, PathEntry, path_entries};
use mam_core::plugin_struct::{
    AssetStructInfo, Census, ChildrenPage, NodeMatch, NodePath, StructParams, StructScope,
    StructService,
};
use mam_core::scan::IngestError;
use mam_plugin_runtime::{
    PluginRuntime, PluginStatus, ProviderInvoker, ProviderKind, RunError, STRUCT_CHANGED_EVENT,
    StructChanged,
};

use crate::ai::EventSink;
pub(crate) use crate::struct_dto::{
    StructExcludedBy, StructFail, StructMergeInfo, StructTreeInfo, StructUpdated,
};
use crate::struct_dto::{check_assets, check_id, check_node, params_from, params_of_spec};
use crate::struct_enrich::enrichments_of;

const MAX_QUERY_CHARS: usize = 100;
const MAX_FIND_LIMIT: i64 = 50;
const MAX_CHILDREN_LIMIT: i64 = 500;
const MAX_INFO_ASSETS: usize = 200;
const MAX_EDIT_ASSETS: usize = 5_000;

pub struct StructApi {
    pub(crate) runtime: Arc<PluginRuntime>,
    pub(crate) svc: Arc<StructService>,
    pub(crate) groups: Arc<LibraryGroups>,
    sink: Arc<dyn EventSink>,
    /// 그룹별 시리즈 목록 캐시 (`struct_series.rs`)
    pub(crate) series: crate::struct_series::SeriesCache,
}

impl StructApi {
    pub fn new(
        runtime: Arc<PluginRuntime>,
        svc: Arc<StructService>,
        groups: Arc<LibraryGroups>,
        sink: Arc<dyn EventSink>,
    ) -> Self {
        Self {
            runtime,
            svc,
            groups,
            sink,
            series: Default::default(),
        }
    }

    /// 활성·Ok 플러그인의 구성 provider 값 — `plugin_disabled`/`not_found` 게이트
    pub(crate) fn params(&self, plugin: &str, provider: &str) -> Result<StructParams, StructFail> {
        check_id(plugin)?;
        check_id(provider)?;
        let spec = self.runtime.provider(plugin, provider)?;
        let view = self.runtime.struct_view_spec(plugin, provider, "en")?;
        params_of_spec(&spec, &view).ok_or(StructFail::Run(RunError::UnknownTarget))
    }

    fn changed(&self, plugin: &str, provider: &str) {
        let payload = StructChanged {
            plugin_id: plugin.to_owned(),
            provider_id: provider.to_owned(),
        };
        match serde_json::to_value(payload) {
            Ok(v) => self.sink.emit(STRUCT_CHANGED_EVENT, v),
            Err(e) => tracing::debug!(%e, "cannot serialize struct event"),
        }
    }

    /// 전역 구성 트리 머리 ([`Self::trees_in`] 의 `group = None`)
    #[cfg(test)]
    pub fn trees(&self, locale: &str) -> Result<Vec<StructTreeInfo>, StructFail> {
        self.trees_in(locale, None)
    }

    /// `group` 인자 -> 집계 범위. 생략 = 전역, `< 1` = `invalid_input("groupId")`. 그룹 존재는 호출하는 쪽이 범위 질의에서 확인한다
    pub(crate) fn scope(group: Option<i64>) -> Result<StructScope, StructFail> {
        match group {
            None => Ok(StructScope::All),
            Some(g) if g < 1 => Err(StructFail::Invalid("groupId")),
            Some(g) => Ok(StructScope::Group(g)),
        }
    }

    /// 활성·Ok 플러그인의 구성 트리 머리 (제목 순). 아직 처리된 자산이 없어 레지스트리 행이 없으면 건수는 0.
    /// `group` 이 있으면 건수는 그 그룹 폴더 범위 안의 값이다 — 없는 그룹은 `not_found`(구성이 하나도 없어도)
    pub fn trees_in(
        &self,
        locale: &str,
        group: Option<i64>,
    ) -> Result<Vec<StructTreeInfo>, StructFail> {
        let scope = Self::scope(group)?;
        if let StructScope::Group(g) = scope
            && self.groups.ranges(g)?.is_none()
        {
            return Err(IngestError::NotFound.into());
        }
        let mut out = Vec::new();
        for info in self.runtime.list(locale) {
            if !(info.enabled && info.status == PluginStatus::Ok) {
                continue;
            }
            for p in info
                .providers
                .iter()
                .filter(|p| p.kind == ProviderKind::Structure)
            {
                let Some(opts) = p.structure else { continue };
                // 선택 중 플러그인이 꺼지는 경쟁 — 그 구성은 이번 목록에서 뺀다
                let Ok(view) = self.runtime.struct_view_spec(&info.id, &p.id, locale) else {
                    continue;
                };
                let params = params_from(&p.asset_kinds, opts, &view);
                let census = match self.svc.census_in(scope, &info.id, &p.id, &params) {
                    Ok(c) => Some(c),
                    Err(IngestError::NotFound) => None,
                    Err(e) => return Err(e.into()),
                };
                // 아직 한 번도 기록되지 않은 구성(레지스트리 행 없음) — 범위 안 대상 자산 전부가 "처리 전"이다 (읽기 전용 계산)
                let unregistered = if census.is_none() {
                    self.svc
                        .unprocessed_unregistered(scope, &info.id, &params)?
                } else {
                    0
                };
                let n = |f: fn(&Census) -> i64| census.as_deref().map_or(0, f);
                out.push(StructTreeInfo {
                    plugin_id: info.id.clone(),
                    provider_id: p.id.clone(),
                    title: p.title.clone(),
                    plugin_name: info.display_name.clone(),
                    max_depth: opts.max_depth,
                    classified: n(|c| c.classified),
                    unclassified: n(|c| c.unclassified),
                    review: n(|c| c.review),
                    unprocessed: if census.is_some() {
                        n(|c| c.unprocessed)
                    } else {
                        unregistered
                    },
                    root_count: n(|c| {
                        i64::try_from(c.children.get(&None).map_or(0, Vec::len)).unwrap_or(i64::MAX)
                    }),
                    excluded_by: view
                        .exclude
                        .iter()
                        .map(|x| StructExcludedBy {
                            provider_id: x.provider_id.clone(),
                            title: x.title.clone(),
                        })
                        .collect(),
                    // 켜짐 ∧ Ok ∧ shape 일치 ∧ 원천 허용인 보강 + 레거시 자기 보강 — 동의 전에는 빈 TMDB 헤더·링크 버튼을 노출하지 않는다
                    enrichments: enrichments_of(&self.runtime, &info.id, &p.id),
                });
            }
        }
        out.sort_by(|a, b| {
            (a.title.to_lowercase(), &a.plugin_id, &a.provider_id).cmp(&(
                b.title.to_lowercase(),
                &b.plugin_id,
                &b.provider_id,
            ))
        });
        Ok(out)
    }

    #[cfg(test)]
    pub fn children(
        &self,
        plugin: &str,
        provider: &str,
        node: Option<i64>,
        cursor: Option<&str>,
        limit: i64,
    ) -> Result<ChildrenPage, StructFail> {
        self.children_in(plugin, provider, node, cursor, limit, None)
    }

    /// 자식 노드 — 게이트 순서: `params()`(`plugin_disabled`/`not_found`) -> 인자 검사(`groupId`·`limit`·`nodeId`) -> 그룹 범위(`not_found`).
    /// 그룹이면 그룹 건수 > 0 인 노드만 보인다
    pub fn children_in(
        &self,
        plugin: &str,
        provider: &str,
        node: Option<i64>,
        cursor: Option<&str>,
        limit: i64,
        group: Option<i64>,
    ) -> Result<ChildrenPage, StructFail> {
        let params = self.params(plugin, provider)?;
        let scope = Self::scope(group)?;
        if !(1..=MAX_CHILDREN_LIMIT).contains(&limit) {
            return Err(StructFail::Invalid("limit"));
        }
        let node = node.map(check_node).transpose()?;
        let limit = usize::try_from(limit).map_err(|_| StructFail::Invalid("limit"))?;
        Ok(self
            .svc
            .children_in(scope, plugin, provider, &params, node, cursor, limit)?)
    }

    /// 표시 노드의 경로·건수 — 합쳐 사라졌거나 숨겨진 노드는 `not_found`
    #[cfg(test)]
    pub fn node_path(
        &self,
        plugin: &str,
        provider: &str,
        node: i64,
    ) -> Result<NodePath, StructFail> {
        self.node_path_in(plugin, provider, node, None)
    }

    /// [`Self::node_path`] 의 그룹 판 — 그룹에서 안 보이는 노드는 `not_found`, `count` 는 그룹 건수
    pub fn node_path_in(
        &self,
        plugin: &str,
        provider: &str,
        node: i64,
        group: Option<i64>,
    ) -> Result<NodePath, StructFail> {
        let params = self.params(plugin, provider)?;
        let scope = Self::scope(group)?;
        let node = check_node(node)?;
        Ok(self
            .svc
            .node_path_in(scope, plugin, provider, &params, node)?)
    }

    /// 제목 부분 일치. **빈 질의는 표시 노드 전체를 제목 순으로** 돌려준다(이동·합치기 Dialog 가 열릴 때의 후보)
    pub fn find_nodes(
        &self,
        plugin: &str,
        provider: &str,
        query: &str,
        limit: i64,
    ) -> Result<Vec<NodeMatch>, StructFail> {
        let params = self.params(plugin, provider)?;
        if query.chars().count() > MAX_QUERY_CHARS {
            return Err(StructFail::Invalid("query"));
        }
        if !(1..=MAX_FIND_LIMIT).contains(&limit) {
            return Err(StructFail::Invalid("limit"));
        }
        let limit = usize::try_from(limit).map_err(|_| StructFail::Invalid("limit"))?;
        if query.trim().is_empty() {
            let census = self.svc.census(plugin, provider, &params)?;
            return Ok(all_visible(&census, limit));
        }
        Ok(self
            .svc
            .find_nodes(plugin, provider, &params, query, limit)?)
    }

    pub fn asset_info(
        &self,
        plugin: &str,
        provider: &str,
        asset_ids: Vec<i64>,
    ) -> Result<Vec<AssetStructInfo>, StructFail> {
        let params = self.params(plugin, provider)?;
        let ids = check_assets(asset_ids, MAX_INFO_ASSETS, true)?;
        Ok(self.svc.asset_infos(plugin, provider, &params, &ids)?)
    }

    /// 자산 옮기기 — `reset` 이면 수정을 지워 원래 분류로 되돌린다(`node` 무시), 아니면 `node` 로 옮긴다(`None` = 구성에서 제외)
    pub fn move_assets(
        &self,
        plugin: &str,
        provider: &str,
        asset_ids: Vec<i64>,
        node: Option<i64>,
        reset: bool,
    ) -> Result<StructUpdated, StructFail> {
        self.params(plugin, provider)?;
        let ids = check_assets(asset_ids, MAX_EDIT_ASSETS, false)?;
        let updated = if reset {
            self.svc.reset_assets(plugin, provider, ids)?
        } else {
            let node = node.map(check_node).transpose()?;
            self.svc.move_assets(plugin, provider, ids, node)?
        };
        self.changed(plugin, provider);
        Ok(StructUpdated { updated })
    }

    pub fn accept_suggestions(
        &self,
        plugin: &str,
        provider: &str,
        asset_ids: Vec<i64>,
    ) -> Result<StructUpdated, StructFail> {
        let params = self.params(plugin, provider)?;
        let ids = check_assets(asset_ids, MAX_EDIT_ASSETS, false)?;
        let updated = self
            .svc
            .accept_suggestions(plugin, provider, &params, ids)?;
        self.changed(plugin, provider);
        Ok(StructUpdated { updated })
    }

    /// `from`(과 하위)를 `to` 로 합친다 — 최종 대상 노드의 경로
    pub fn merge_node(
        &self,
        plugin: &str,
        provider: &str,
        from: i64,
        to: i64,
    ) -> Result<NodePath, StructFail> {
        let params = self.params(plugin, provider)?;
        let (from, to) = (check_node(from)?, check_node(to)?);
        let target = self.svc.merge_node(plugin, provider, from, to)?;
        self.changed(plugin, provider);
        // 합친 직후 대상은 표시 노드지만, 표시 규칙에 걸려도 성공을 `not_found` 로 바꾸지 않는다
        let census = self.svc.census(plugin, provider, &params)?;
        Ok(NodePath {
            path: path_entries(&census, target),
            count: census.nodes.get(&target).map_or(0, |n| n.total),
        })
    }

    pub fn unmerge_node(&self, plugin: &str, provider: &str, from: i64) -> Result<(), StructFail> {
        self.params(plugin, provider)?;
        self.svc.unmerge_node(plugin, provider, check_node(from)?)?;
        self.changed(plugin, provider);
        Ok(())
    }

    /// 이 노드로 합쳐진 원래 노드
    pub fn node_merges(
        &self,
        plugin: &str,
        provider: &str,
        node: i64,
    ) -> Result<Vec<StructMergeInfo>, StructFail> {
        self.params(plugin, provider)?;
        Ok(self
            .svc
            .merged_origins(plugin, provider, check_node(node)?)?
            .into_iter()
            .map(|(node_id, title)| StructMergeInfo { node_id, title })
            .collect())
    }
}

/// 표시 노드 전체 — 제목(소문자) -> 깊이 -> id 순, 최대 `limit`
fn all_visible(census: &Census, limit: usize) -> Vec<NodeMatch> {
    let mut ids: Vec<(String, i64, i64)> = census
        .nodes
        .iter()
        .filter(|(_, n)| n.visible)
        .map(|(id, n)| (n.title.to_lowercase(), n.depth, *id))
        .collect();
    ids.sort();
    ids.into_iter()
        .take(limit)
        .filter_map(|(_, _, id)| {
            let n = census.nodes.get(&id)?;
            let path: Vec<PathEntry> = path_entries(census, id);
            Some(NodeMatch {
                info: NodeInfo {
                    node_id: id,
                    title: n.title.clone(),
                    depth: n.depth,
                    count: n.total,
                    has_children: census
                        .children
                        .get(&Some(id))
                        .is_some_and(|k| !k.is_empty()),
                    merged: !n.merged_from.is_empty(),
                },
                path,
            })
        })
        .collect()
}

#[cfg(test)]
#[path = "struct_api_tests.rs"]
mod tests;
