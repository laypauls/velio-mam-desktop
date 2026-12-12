//! 5단계 command 3개: `jobs_cancel_pending`·`jobs_failed_list`·`jobs_dismiss_failed`. 라우팅·검증은 `job_dismiss` — 여기서는
//! `spawn_blocking`·서비스 연결만 한다. 원본 미디어는 건드리지 않는다 (DB 상태만 변경).

use std::sync::Arc;

use mam_core::ingest::Ingest;
use mam_core::jobs::JobKind;
use mam_core::jobs::dismiss::FailedListPage;
use tauri::State;

use crate::error::CommandError;
use crate::job_dismiss::{
    CancelPendingResult, DismissFailedResult, LiveDismiss, cancel_pending, dismiss_failed,
    failed_list,
};
use crate::job_retry_commands::blocking;

/// 종류의 대기 작업을 지운다 (실행 중인 작업은 그대로). `scan`·`index` 는 `invalid_input`.
#[tauri::command]
pub async fn jobs_cancel_pending(
    ingest: State<'_, Arc<Ingest>>,
    kind: JobKind,
) -> Result<CancelPendingResult, CommandError> {
    let live = LiveDismiss {
        ingest: Arc::clone(&ingest),
    };
    blocking(move || cancel_pending(&live, kind)).await
}

/// 실패 자산 목록 한 페이지 (`assetId` 오름차순 keyset). kind 는 meta·thumb·hash·ai.
#[tauri::command]
pub async fn jobs_failed_list(
    ingest: State<'_, Arc<Ingest>>,
    kind: JobKind,
    cursor: Option<i64>,
    limit: u32,
) -> Result<FailedListPage, CommandError> {
    let live = LiveDismiss {
        ingest: Arc::clone(&ingest),
    };
    blocking(move || failed_list(&live, kind, cursor, limit)).await
}

/// 실패 정보를 정리한다 (`assetIds = null` 은 종류 전체). 실패 원문 행은 유지하고 집계·목록·일괄 재시도에서만 뺀다.
#[tauri::command]
pub async fn jobs_dismiss_failed(
    ingest: State<'_, Arc<Ingest>>,
    kind: JobKind,
    asset_ids: Option<Vec<i64>>,
) -> Result<DismissFailedResult, CommandError> {
    let live = LiveDismiss {
        ingest: Arc::clone(&ingest),
    };
    blocking(move || dismiss_failed(&live, kind, asset_ids.as_deref())).await
}
