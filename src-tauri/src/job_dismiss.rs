//! 5단계 command 3개의 라우팅 — `jobs_cancel_pending`(대기 삭제), `jobs_failed_list`(실패 목록), `jobs_dismiss_failed`(실패 정리).
//! 도메인 로직은 `mam_core::jobs::dismiss` 에 있고, 여기서는 인자 검증·호출 순서·결과 조립만 한다. 라우팅은 [`DismissOps`] 뒤에 두어
//! 호출 순서·오류 중단을 가짜로 시험한다 (`job_retry::RetryOps` 와 같은 방식). 쓰기 뒤에는 요약을 실어 UI 가 `qk.jobs` 를 즉시 갱신한다.
//! 계약: 프론트 `ipc-contract.ts`, 공유 fixture `job_dismiss_ipc_fixture.json`.

use std::sync::Arc;

use mam_core::ingest::{Ingest, JobSummary};
use mam_core::jobs::JobKind;
use mam_core::jobs::dismiss::{
    DismissError, FailedListPage, MAX_LIMIT, check_asset_ids, check_failure_kind,
};
use mam_core::scan::IngestError;
use serde::Serialize;

use crate::error::CommandError;

/// 계약 `CancelPendingResult`
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelPendingResult {
    /// 지운 대기 작업 수 (팝오버 대기 숫자와 같은 기준)
    pub removed: u64,
    pub summary: JobSummary,
}

/// 계약 `DismissFailedResult`
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DismissFailedResult {
    pub dismissed: u64,
    /// 자산 지정 요청 중 실패가 아니라 건너뛴 수 (이미 정리했거나 정상)
    pub skipped: u64,
    pub summary: JobSummary,
}

/// 종류별 도메인 호출 (시험은 가짜를 꽂는다).
pub trait DismissOps {
    fn cancel(&self, kind: JobKind) -> Result<u64, CommandError>;
    fn list(
        &self,
        kind: JobKind,
        cursor: Option<i64>,
        limit: u32,
    ) -> Result<FailedListPage, CommandError>;
    /// (정리한 수, 건너뛴 수)
    fn dismiss(&self, kind: JobKind, ids: Option<&[i64]>) -> Result<(u64, u64), CommandError>;
    /// 쓰기 뒤 요약 (집계 캐시를 비우고 대기열을 깨워 상태 번호를 올린 다음 만든다)
    fn summary(&self) -> Result<JobSummary, CommandError>;
}

fn invalid(e: DismissError) -> CommandError {
    CommandError::from(IngestError::from(e))
}

/// `scan`·`index` 는 `invalid_input`. 없는 대기는 `removed: 0`.
pub fn cancel_pending(
    ops: &dyn DismissOps,
    kind: JobKind,
) -> Result<CancelPendingResult, CommandError> {
    if matches!(kind, JobKind::Scan | JobKind::Index) {
        return Err(invalid(DismissError::InvalidInput("kind")));
    }
    let removed = ops.cancel(kind)?;
    Ok(CancelPendingResult {
        removed,
        summary: ops.summary()?,
    })
}

/// kind 는 meta·thumb·hash·ai, `limit` 1~500, `cursor` 는 양수 (모두 아니면 `invalid_input`).
pub fn failed_list(
    ops: &dyn DismissOps,
    kind: JobKind,
    cursor: Option<i64>,
    limit: u32,
) -> Result<FailedListPage, CommandError> {
    check_failure_kind(kind).map_err(invalid)?;
    if !(1..=MAX_LIMIT).contains(&limit) || cursor.is_some_and(|c| c <= 0) {
        return Err(invalid(DismissError::InvalidInput("page")));
    }
    ops.list(kind, cursor, limit)
}

/// `asset_ids = None` 은 종류 전체. kind 4종 외·`[]`·0 이하 id·10,000 개 초과는 `invalid_input`, 없는 id 는 `not_found`(변경 없음).
pub fn dismiss_failed(
    ops: &dyn DismissOps,
    kind: JobKind,
    asset_ids: Option<&[i64]>,
) -> Result<DismissFailedResult, CommandError> {
    check_failure_kind(kind).map_err(invalid)?;
    let ids = asset_ids
        .map(|ids| check_asset_ids(ids).map_err(invalid))
        .transpose()?;
    let (dismissed, skipped) = ops.dismiss(kind, ids.as_deref())?;
    Ok(DismissFailedResult {
        dismissed,
        skipped,
        summary: ops.summary()?,
    })
}

/// 실제 서비스에 연결한 구현.
pub struct LiveDismiss {
    pub ingest: Arc<Ingest>,
}

impl DismissOps for LiveDismiss {
    fn cancel(&self, kind: JobKind) -> Result<u64, CommandError> {
        Ok(self.ingest.cancel_pending(kind)?)
    }

    fn list(
        &self,
        kind: JobKind,
        cursor: Option<i64>,
        limit: u32,
    ) -> Result<FailedListPage, CommandError> {
        Ok(self.ingest.failed_list(kind, cursor, limit)?)
    }

    fn dismiss(&self, kind: JobKind, ids: Option<&[i64]>) -> Result<(u64, u64), CommandError> {
        let r = self.ingest.dismiss_failed(kind, ids)?;
        Ok((r.dismissed, r.skipped))
    }

    fn summary(&self) -> Result<JobSummary, CommandError> {
        self.ingest.invalidate_failure_counts();
        self.ingest.jobs().notify();
        Ok(self.ingest.summary()?)
    }
}

#[cfg(test)]
#[path = "job_dismiss_tests.rs"]
mod tests;
