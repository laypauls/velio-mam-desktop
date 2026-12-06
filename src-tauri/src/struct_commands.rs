//! 플러그인 구성 보기 command 12개 (명세 §7.2). 본문은 `struct_api::StructApi` 에 있고 여기서는 `spawn_blocking`·언어 읽기·
//! 오류 변환(`struct_error`)만 한다. 계약 정본: 프론트 `ipc-contract-plugin.ts` 의 `StructApi`, 래퍼 `ipc-plugin.ts`.

use std::sync::Arc;

use mam_core::plugin_struct::{AssetStructInfo, ChildrenPage, NodeMatch, NodePath};
use mam_core::query::SearchIndex;
use tauri::State;

use crate::error::CommandError;
use crate::plugin_commands::language;
use crate::storage_commands::Storage;
use crate::struct_api::StructApi;
use crate::struct_dto::{
    StructFail, StructMergeInfo, StructSeriesPage, StructTreeInfo, StructUpdated, struct_error,
};

type Api<'a> = State<'a, Arc<StructApi>>;

async fn run<T, F>(api: &Api<'_>, f: F) -> Result<T, CommandError>
where
    T: Send + 'static,
    F: FnOnce(&StructApi) -> Result<T, StructFail> + Send + 'static,
{
    let api = Arc::clone(api);
    tauri::async_runtime::spawn_blocking(move || f(&api))
        .await
        .map_err(|e| {
            tracing::error!(%e, "blocking task failed");
            CommandError::internal()
        })?
        .map_err(struct_error)
}

/// 활성·Ok 플러그인의 구성 트리 머리와 건수 (구성이 없으면 `[]`). `group_id` 가 있으면 그 라이브러리 그룹 범위의 건수
#[tauri::command]
pub async fn struct_trees(
    api: Api<'_>,
    storage: State<'_, Arc<Storage>>,
    group_id: Option<i64>,
) -> Result<Vec<StructTreeInfo>, CommandError> {
    let locale = language(&storage);
    run(&api, move |a| a.trees_in(&locale, group_id)).await
}

/// 자식 노드(표시 노드만) — `node_id = null` 은 1단. `limit` 1..=500. `group_id` 가 있으면 그룹 건수 > 0 인 노드만
#[tauri::command]
pub async fn struct_children(
    api: Api<'_>,
    plugin_id: String,
    provider_id: String,
    node_id: Option<i64>,
    cursor: Option<String>,
    limit: i64,
    group_id: Option<i64>,
) -> Result<ChildrenPage, CommandError> {
    run(&api, move |a| {
        a.children_in(
            &plugin_id,
            &provider_id,
            node_id,
            cursor.as_deref(),
            limit,
            group_id,
        )
    })
    .await
}

/// 표시 노드의 경로·건수. `group_id` 가 있으면 그룹에서 안 보이는 노드는 `not_found`, 건수는 그룹 건수
#[tauri::command]
pub async fn struct_node_path(
    api: Api<'_>,
    plugin_id: String,
    provider_id: String,
    node_id: i64,
    group_id: Option<i64>,
) -> Result<NodePath, CommandError> {
    run(&api, move |a| {
        a.node_path_in(&plugin_id, &provider_id, node_id, group_id)
    })
    .await
}

/// 이동·합치기 Dialog 의 노드 검색 — 빈 질의는 표시 노드 전체(제목 순). query ≤ 100자, limit 1..=50
#[tauri::command]
pub async fn struct_find_nodes(
    api: Api<'_>,
    plugin_id: String,
    provider_id: String,
    query: String,
    limit: i64,
) -> Result<Vec<NodeMatch>, CommandError> {
    run(&api, move |a| {
        a.find_nodes(&plugin_id, &provider_id, &query, limit)
    })
    .await
}

/// 카드 보조 표시용 자산별 정보 — 자산 ≤ 200, 소속 없는 자산은 생략
#[tauri::command]
pub async fn struct_asset_info(
    api: Api<'_>,
    plugin_id: String,
    provider_id: String,
    asset_ids: Vec<i64>,
) -> Result<Vec<AssetStructInfo>, CommandError> {
    run(&api, move |a| {
        a.asset_info(&plugin_id, &provider_id, asset_ids)
    })
    .await
}

/// 자산 옮기기(`node_id = null` 은 구성에서 제외). `reset = true` 면 수정을 지워 원래 분류로 되돌린다(`node_id` 무시). 자산 1..=5000
#[tauri::command]
pub async fn struct_move_asset(
    api: Api<'_>,
    plugin_id: String,
    provider_id: String,
    asset_ids: Vec<i64>,
    node_id: Option<i64>,
    reset: Option<bool>,
) -> Result<StructUpdated, CommandError> {
    run(&api, move |a| {
        a.move_assets(
            &plugin_id,
            &provider_id,
            asset_ids,
            node_id,
            reset.unwrap_or(false),
        )
    })
    .await
}

/// 확인 필요 자산의 제안 수락 — 확인 필요가 아닌 자산은 건너뛴다
#[tauri::command]
pub async fn struct_accept_suggestion(
    api: Api<'_>,
    plugin_id: String,
    provider_id: String,
    asset_ids: Vec<i64>,
) -> Result<StructUpdated, CommandError> {
    run(&api, move |a| {
        a.accept_suggestions(&plugin_id, &provider_id, asset_ids)
    })
    .await
}

#[tauri::command]
pub async fn struct_merge_node(
    api: Api<'_>,
    plugin_id: String,
    provider_id: String,
    from_node_id: i64,
    to_node_id: i64,
) -> Result<NodePath, CommandError> {
    run(&api, move |a| {
        a.merge_node(&plugin_id, &provider_id, from_node_id, to_node_id)
    })
    .await
}

#[tauri::command]
pub async fn struct_unmerge_node(
    api: Api<'_>,
    plugin_id: String,
    provider_id: String,
    from_node_id: i64,
) -> Result<(), CommandError> {
    run(&api, move |a| {
        a.unmerge_node(&plugin_id, &provider_id, from_node_id)
    })
    .await
}

#[tauri::command]
pub async fn struct_node_merges(
    api: Api<'_>,
    plugin_id: String,
    provider_id: String,
    node_id: i64,
) -> Result<Vec<StructMergeInfo>, CommandError> {
    run(&api, move |a| {
        a.node_merges(&plugin_id, &provider_id, node_id)
    })
    .await
}

/// 그룹 시리즈 카드 한 페이지 — 그룹의 모든 구성 트리의 1단 표시 노드를 제목 순으로 합친 목록. `limit` 1..=200, 커서는 목록 위치
#[tauri::command]
pub async fn struct_group_series(
    api: Api<'_>,
    group_id: i64,
    cursor: Option<String>,
    limit: i64,
) -> Result<StructSeriesPage, CommandError> {
    run(&api, move |a| {
        a.group_series(group_id, cursor.as_deref(), limit)
    })
    .await
}

/// 그룹 시리즈 목록의 첫 글자 구간 (`kind = "initial"`) — 레일용
#[tauri::command]
pub async fn struct_group_series_index(
    api: Api<'_>,
    group_id: i64,
) -> Result<SearchIndex, CommandError> {
    run(&api, move |a| a.group_series_index(group_id)).await
}
