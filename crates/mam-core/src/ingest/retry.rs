//! 실패 작업 수동 재시도 파사드 — command 가 이 메서드만 부른다. 되돌린 뒤 대기열을 깨워 요약 번호(generation)를 올린다.

use super::Ingest;
use crate::jobs::JobKind;
use crate::processing::{self, ProcError, RetryReport};
use crate::scan::IngestError;

impl From<ProcError> for IngestError {
    fn from(e: ProcError) -> Self {
        match e {
            ProcError::Pool(e) => Self::Pool(e),
            ProcError::Sql(e) => Self::Sql(e),
            ProcError::Core(e) => Self::Core(e),
            ProcError::NotFound => Self::NotFound,
            ProcError::Offline => Self::Offline,
        }
    }
}

impl Ingest {
    /// 실패한 처리(메타·썸네일·해시)를 되돌린다. `kind = None` 은 셋 다, `asset` 은 한 자산만
    /// (없음·비활성·파일 없음 `NotFound`, 볼륨 오프라인 `Offline`). 되돌린 자산 수를 돌려준다.
    pub fn retry_processing(
        &self,
        kind: Option<JobKind>,
        asset: Option<i64>,
    ) -> Result<RetryReport, IngestError> {
        let clock = std::sync::Arc::clone(&self.env.clock);
        let report = processing::retry_failed(&self.env.pool, move || clock.now_ms(), kind, asset)?;
        self.invalidate_failure_counts();
        self.jobs.notify();
        Ok(report)
    }
}
