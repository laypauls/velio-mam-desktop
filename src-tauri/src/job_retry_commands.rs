//! 실패 작업 수동 재시도 command 2개: `jobs_retry_failed`(팝오버 행·"실패 모두 재시도"), `processing_retry_asset`(상세 패널 "다시 시도").
//! 라우팅은 `job_retry`, 도메인 로직은 `mam_core::processing::retry_failed` 등에 있다 — 여기서는 인자 검증·`spawn_blocking`·오류 변환만.
//! 계약: 프론트 `ipc-contract.ts` (`RetryKind`·`RetryFailedResult`·`ProcessingRetryResult`), 공유 fixture `job_retry_ipc_fixture.json`.

use std::sync::Arc;

use mam_core::ingest::Ingest;
use mam_core::jobs::JobKind;
use mam_plugin_runtime::PluginJobs;
use tauri::State;

use crate::ai::AiService;
use crate::error::{CommandError, ErrorCode};
use crate::job_retry::{LiveRetry, ProcessingRetryResult, RetryFailedResult, retry_failed};
use crate::search_service::SearchService;

pub(crate) async fn blocking<T, F>(f: F) -> Result<T, CommandError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, CommandError> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| {
        tracing::error!(%e, "blocking task failed");
        CommandError::internal()
    })?
}

/// `kind = null` 은 재시도 대상 종류 전부, `scan` 은 `invalid_input` (스캔 오류는 `retry_scan_errors`).
/// `assetIds` 가 있으면 그 자산만 (meta·thumb·hash·ai, 1~10,000 개) — 결과의 `skipped` 에 건너뛴 수.
#[tauri::command]
pub async fn jobs_retry_failed(
    ingest: State<'_, Arc<Ingest>>,
    ai: State<'_, Arc<AiService>>,
    plugins: State<'_, Arc<PluginJobs>>,
    search: State<'_, Arc<SearchService>>,
    kind: Option<JobKind>,
    asset_ids: Option<Vec<i64>>,
) -> Result<RetryFailedResult, CommandError> {
    let live = LiveRetry {
        ingest: Arc::clone(&ingest),
        ai: Arc::clone(&ai),
        plugins: Arc::clone(&plugins),
        search: Arc::clone(&search),
    };
    blocking(move || retry_failed(&live, kind, asset_ids.as_deref())).await
}

/// 한 자산의 처리 실패(메타·썸네일·해시)를 모두 되돌린다. 실패가 없으면 전부 `false` (오류 아님 — 더블클릭 멱등).
/// `assetId <= 0` `invalid_input`, 없음·비활성·파일 없음 `not_found`, 볼륨 오프라인 `offline`.
#[tauri::command]
pub async fn processing_retry_asset(
    ingest: State<'_, Arc<Ingest>>,
    asset_id: i64,
) -> Result<ProcessingRetryResult, CommandError> {
    let id = check_asset_id(asset_id)?;
    let ingest = Arc::clone(&ingest);
    blocking(move || Ok(ingest.retry_processing(None, Some(id))?.into())).await
}

fn check_asset_id(asset_id: i64) -> Result<i64, CommandError> {
    if asset_id <= 0 {
        return Err(CommandError::new(
            ErrorCode::InvalidInput,
            "invalid input: assetId",
        ));
    }
    Ok(asset_id)
}

#[cfg(test)]
mod tests {
    // Categories: Validation
    use super::*;

    #[test]
    fn t_jobretry_21b_non_positive_asset_ids_are_invalid_input() {
        for bad in [0, -1, i64::MIN] {
            // Act
            let e = check_asset_id(bad).unwrap_err();

            // Assert
            assert_eq!(e.code(), ErrorCode::InvalidInput);
        }
        assert_eq!(check_asset_id(1).unwrap(), 1);
    }
}
