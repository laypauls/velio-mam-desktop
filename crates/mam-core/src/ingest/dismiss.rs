//! 대기 삭제·실패 목록·실패 정리 파사드 — command 가 이 메서드만 부른다. 쓰기 뒤에는 실패 집계 캐시를 비우고 대기열을 깨워
//! 요약 번호(generation)를 올린다 (UI 가 `jobs://progress` 와 반환된 요약으로 즉시 갱신).

use super::Ingest;
use crate::jobs::JobKind;
use crate::jobs::dismiss::{self, DismissError, DismissOutcome, FailedListPage};
use crate::scan::IngestError;

impl From<DismissError> for IngestError {
    fn from(e: DismissError) -> Self {
        match e {
            DismissError::InvalidInput(f) => Self::InvalidInput(f),
            DismissError::NotFound => Self::NotFound,
            DismissError::Pool(e) => Self::Pool(e),
            DismissError::Sql(e) => Self::Sql(e),
        }
    }
}

impl Ingest {
    /// 종류의 대기 작업을 지운다 (`scan`·`index` `InvalidInput`). 지운 대기 행 수를 돌려준다.
    pub fn cancel_pending(&self, kind: JobKind) -> Result<u64, IngestError> {
        let result = dismiss::cancel_pending(&self.env.pool, self.env.clock.now_ms(), kind);
        // 일부 청크만 지우고 실패했어도 화면이 실제 상태를 읽게 한다
        self.invalidate_failure_counts();
        self.jobs.notify();
        Ok(result?)
    }

    /// 실패 목록 한 페이지 (읽기 전용 — 집계 캐시와 무관하다).
    pub fn failed_list(
        &self,
        kind: JobKind,
        cursor: Option<i64>,
        limit: u32,
    ) -> Result<FailedListPage, IngestError> {
        Ok(dismiss::failed_list(&self.env.pool, kind, cursor, limit)?)
    }

    /// 실패를 정리한다 (`asset_ids = None` 은 종류 전체).
    pub fn dismiss_failed(
        &self,
        kind: JobKind,
        asset_ids: Option<&[i64]>,
    ) -> Result<DismissOutcome, IngestError> {
        let result =
            dismiss::dismiss_failed(&self.env.pool, self.env.clock.now_ms(), kind, asset_ids);
        self.invalidate_failure_counts();
        self.jobs.notify();
        Ok(result?)
    }

    /// 지정 자산의 `jobs` 실패 행(AI 의 얼굴 등)을 대기로 되돌린다. 되돌린 행 수.
    pub fn retry_failed_job_rows(&self, kind: JobKind, ids: &[i64]) -> Result<usize, IngestError> {
        let n = self.jobs.retry_failed_assets(kind, ids)?;
        self.invalidate_failure_counts();
        Ok(n)
    }
}
