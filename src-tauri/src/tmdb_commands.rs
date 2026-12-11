//! TMDB 메타데이터 command 11개 (명세 §8.1·§17.3) — 본문은 `tmdb_api::TmdbApi` 에 있고 여기서는 `spawn_blocking` 만 한다.
//! 계약 정본: 프론트 `ipc-contract-tmdb.ts`, 래퍼 `ipc-tmdb.ts`, 공유 픽스처 `plugin_ipc_fixture.json`. 프론트는 URL·경로·키를 줄 수 없다.

use std::sync::Arc;

use tauri::State;

use crate::error::CommandError;
use crate::tmdb_api::TmdbApi;
use crate::tmdb_dto::{
    NodeDetail, NodeMeta, TmdbClearResult, TmdbKeyCheck, TmdbLinkTarget, TmdbRetryResult,
    TmdbSearchResult, TmdbStatus,
};

type Api<'a> = State<'a, Arc<TmdbApi>>;

async fn run<T, F>(api: &Api<'_>, f: F) -> Result<T, CommandError>
where
    T: Send + 'static,
    F: FnOnce(&TmdbApi) -> Result<T, CommandError> + Send + 'static,
{
    let api = Arc::clone(api);
    tauri::async_runtime::spawn_blocking(move || f(&api))
        .await
        .map_err(|e| {
            tracing::error!(%e, "blocking task failed");
            CommandError::internal()
        })?
}

/// 동의·키·네트워크·집계·캐시 상태
#[tauri::command]
pub async fn tmdb_status(api: Api<'_>, plugin_id: String) -> Result<TmdbStatus, CommandError> {
    run(&api, move |a| a.status(&plugin_id)).await
}

/// 전송 동의 저장·철회. 철회는 캐시·포스터·요청·자동 연결을 지운다(고정 연결은 유지)
#[tauri::command]
pub async fn tmdb_set_consent(
    api: Api<'_>,
    plugin_id: String,
    given: bool,
) -> Result<TmdbStatus, CommandError> {
    run(&api, move |a| a.set_consent(&plugin_id, given)).await
}

/// 키 확인(`/3/configuration` 1건) — 동의 뒤에만 가능
#[tauri::command]
pub async fn tmdb_check_key(api: Api<'_>, plugin_id: String) -> Result<TmdbKeyCheck, CommandError> {
    run(&api, move |a| a.check_key(&plugin_id)).await
}

/// 노드 연결 메타 (요청 순서, 1..=500개, 중복 제거)
#[tauri::command]
pub async fn tmdb_node_meta(
    api: Api<'_>,
    plugin_id: String,
    provider_id: String,
    node_ids: Vec<i64>,
) -> Result<Vec<NodeMeta>, CommandError> {
    run(&api, move |a| {
        a.node_meta(&plugin_id, &provider_id, node_ids)
    })
    .await
}

#[tauri::command]
pub async fn tmdb_node_detail(
    api: Api<'_>,
    plugin_id: String,
    provider_id: String,
    node_id: i64,
) -> Result<NodeDetail, CommandError> {
    run(&api, move |a| {
        a.node_detail(&plugin_id, &provider_id, node_id)
    })
    .await
}

/// 연결 변경 Dialog 검색 — `/3/search/multi`, 결과 항목마다 `mediaType`
#[tauri::command]
pub async fn tmdb_search(
    api: Api<'_>,
    plugin_id: String,
    query: String,
) -> Result<TmdbSearchResult, CommandError> {
    run(&api, move |a| a.search(&plugin_id, &query)).await
}

/// 사용자 고정 연결(`target`) 또는 "연결 없음"(`null`) — 1단 노드만
#[tauri::command]
pub async fn tmdb_set_link(
    api: Api<'_>,
    plugin_id: String,
    provider_id: String,
    node_id: i64,
    target: Option<TmdbLinkTarget>,
) -> Result<NodeMeta, CommandError> {
    run(&api, move |a| {
        a.set_link(&plugin_id, &provider_id, node_id, target)
    })
    .await
}

/// 고정을 지우고 소속 자산을 다시 대기시킨다
#[tauri::command]
pub async fn tmdb_reset_link(
    api: Api<'_>,
    plugin_id: String,
    provider_id: String,
    node_id: i64,
) -> Result<NodeMeta, CommandError> {
    run(&api, move |a| {
        a.reset_link(&plugin_id, &provider_id, node_id)
    })
    .await
}

#[tauri::command]
pub async fn tmdb_clear_cache(
    api: Api<'_>,
    plugin_id: String,
) -> Result<TmdbClearResult, CommandError> {
    run(&api, move |a| a.clear_cache(&plugin_id)).await
}

#[tauri::command]
pub async fn tmdb_retry_failed(
    api: Api<'_>,
    plugin_id: String,
) -> Result<TmdbRetryResult, CommandError> {
    run(&api, move |a| a.retry_failed(&plugin_id)).await
}

/// TMDB 페이지를 기본 브라우저로 연다 (URL 은 호스트가 조립)
#[tauri::command]
pub async fn tmdb_open_page(
    api: Api<'_>,
    plugin_id: String,
    provider_id: String,
    node_id: i64,
) -> Result<(), CommandError> {
    run(&api, move |a| {
        a.open_page(&plugin_id, &provider_id, node_id)
    })
    .await
}
