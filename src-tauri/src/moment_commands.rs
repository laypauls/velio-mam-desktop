//! 장면 검색 command - 자막 구간 검색·범위 통계·자막 내보내기. 로직은 `search_moments`(질의)·`subtitle_export`(쓰기)에 있고
//! 여기서는 `spawn_blocking`·오류 변환만 한다. 계약 정본: 설계 `docs/requests/2026-11/20261129-131343-architect-moment-search-design.md` §3,
//! TS `src/lib/ipc-contract-moments.ts`.

use std::sync::Arc;

use mam_core::query::{
    MomentCoverage, MomentCoverageRequest, MomentPage, MomentSearchRequest, SubtitleExportFormat,
    SubtitleExportResult,
};
use tauri::State;

use crate::error::CommandError;
use crate::plugin_job_commands::plugin_protected_source;
use crate::search_service::SearchService;
use crate::storage_commands::Storage;

async fn blocking<T, F>(f: F) -> Result<T, CommandError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, CommandError> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| {
        tracing::error!(%e, "blocking task failed");
        CommandError::internal()
    })?
}

/// 자막 구간 검색 한 페이지 (파일 묶음 단위).
#[tauri::command]
pub async fn search_moments(
    search: State<'_, Arc<SearchService>>,
    req: MomentSearchRequest,
) -> Result<MomentPage, CommandError> {
    let search = Arc::clone(&search);
    blocking(move || search.search_moments(&req).map_err(CommandError::from)).await
}

/// 같은 범위·필터에서 자막이 있는 자산 수와 전체 자산 수.
#[tauri::command]
pub async fn moment_coverage(
    search: State<'_, Arc<SearchService>>,
    req: MomentCoverageRequest,
) -> Result<MomentCoverage, CommandError> {
    let search = Arc::clone(&search);
    blocking(move || search.moment_coverage(&req).map_err(CommandError::from)).await
}

/// 자산의 전사를 SRT/VTT 파일로 내보낸다 (경로는 저장 대화상자 결과).
#[tauri::command]
pub async fn export_subtitle(
    storage: State<'_, Arc<Storage>>,
    asset_id: i64,
    format: SubtitleExportFormat,
    path: String,
) -> Result<SubtitleExportResult, CommandError> {
    let storage = Arc::clone(&storage);
    blocking(move || {
        // MAMData 와 **현재 설정의** 백업 폴더 - 호출마다 다시 읽는다
        let protected =
            plugin_protected_source(Arc::clone(&storage), storage.paths.root().to_path_buf())();
        crate::subtitle_export::export_subtitle(&storage.pool, &protected, asset_id, format, &path)
    })
    .await
}
