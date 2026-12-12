//! `jobs_retry_failed` 라우팅 — 종류별 **도메인 재시도**로 보낸다 (명세 §2.1).
//!
//! 처리 실패는 `jobs` 가 아니라 `asset_derivatives`·`media_assets.hash_state` 에 남아(작업은 `Done` 으로 끝난다) `jobs` 행만 되돌리면
//! 아무 일도 일어나지 않는다. 그래서 종류마다 그 도메인의 재시도 함수를 부른다. 라우팅은 [`RetryOps`] 뒤에 두어 순서·오류 중단을
//! 가짜로 시험하고, 실제 구현([`LiveRetry`])은 서비스 핸들만 쥔다.

use std::collections::BTreeMap;
use std::sync::Arc;

use mam_core::ingest::{Ingest, JobSummary};
use mam_core::jobs::JobKind;
use mam_core::jobs::dismiss::{DismissError, check_asset_ids, check_failure_kind};
use mam_core::processing::RetryReport;
use mam_core::scan::IngestError;
use mam_plugin_runtime::PluginJobs;
use mam_plugin_runtime::jobs::PluginJobsError;
use serde::Serialize;

use crate::ai::AiService;
use crate::error::{CommandError, ErrorCode};
use crate::plugin_job_commands::retry_error;
use crate::search_service::SearchService;

/// 계약 `RetryFailedResult`
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RetryFailedResult {
    /// 종류별 되돌린 건수 (요청한 종류는 0 이어도 키로 싣는다 — `scan` 은 없다)
    pub reset: BTreeMap<JobKind, u64>,
    /// 자산 지정 재시도(`assetIds`)에서 건너뛴 수 — 실패가 아니거나 오프라인·없는 자산. 종류 전체 재시도에서는 싣지 않는다
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped: Option<u64>,
    /// 재시도 직후 요약 — UI 가 `qk.jobs` 에 바로 넣는다 (`pause_jobs` 와 같은 관례)
    pub summary: JobSummary,
}

/// 계약 `ProcessingRetryResult` — 되돌렸는가
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessingRetryResult {
    pub meta: bool,
    pub thumb: bool,
    pub hash: bool,
}

impl From<RetryReport> for ProcessingRetryResult {
    fn from(r: RetryReport) -> Self {
        Self {
            meta: r.meta > 0,
            thumb: r.thumb > 0,
            hash: r.hash > 0,
        }
    }
}

/// `kind = null` 일 때의 실행 순서 (가벼운·사용자 체감이 큰 것 먼저). `scan` 은 없다 — 스캔 오류는 폴더 재스캔이라 전용 목록·버튼이 따로 있다.
pub const ORDER: [JobKind; 7] = [
    JobKind::Meta,
    JobKind::Thumb,
    JobKind::Hash,
    JobKind::Index,
    JobKind::Ai,
    JobKind::Scene,
    JobKind::Plugin,
];

/// 종류별 도메인 재시도 (되돌린 건수를 돌려준다).
pub trait RetryOps {
    /// meta·thumb·hash — 실패 파생물·해시 상태 + 해당 `jobs` 실패 행, 되돌린 자산만 작업 등록
    fn processing(&self, kind: JobKind) -> Result<u64, CommandError>;
    /// 검색 색인 — `search_outbox` failed → pending + 워커 깨움
    fn index(&self) -> Result<u64, CommandError>;
    /// AI 분석·자막·임베딩 — 실패 단계 재대기 + 남은 `jobs` ai 실패 행 (얼굴 등)
    fn ai(&self) -> Result<u64, CommandError>;
    /// 장면 검출 — `jobs` 실패 행만 (영상별 `asset_scene_cuts` 실패는 자산별 재요청이 담당)
    fn scene(&self) -> Result<u64, CommandError>;
    /// 플러그인 — 설치된 플러그인의 `plugin_tasks` 실패 + `jobs` 실패 행
    fn plugin(&self) -> Result<u64, CommandError>;
    /// 자산 지정 — meta·thumb·hash: (되돌린 자산 수, 건너뛴 수). 오프라인·없는 자산은 건너뛴다
    fn processing_assets(&self, kind: JobKind, ids: &[i64]) -> Result<(u64, u64), CommandError>;
    /// 자산 지정 — AI: (되돌린 수, 건너뛴 수)
    fn ai_assets(&self, ids: &[i64]) -> Result<(u64, u64), CommandError>;
    /// 되돌린 뒤 요약 (대기열을 깨워 상태 번호를 올린 다음 만든다)
    fn summary(&self) -> Result<JobSummary, CommandError>;
}

/// 라우팅 — `kind = None` 은 [`ORDER`] 전부. **첫 오류에서 중단**하고 그 오류를 돌려준다 (이미 되돌린 종류는 그대로 — 모든 경로가
/// 멱등이라 다시 누르면 수렴한다). `scan` 은 `invalid_input`.
/// `asset_ids` 가 있으면 그 자산만 되돌린다 — 종류가 meta·thumb·hash·ai 중 하나여야 하고(없으면 `invalid_input`),
/// id 는 1~10,000 개·양수. 정리한 실패도 되돌린다 (일괄 재시도와 달리, D10).
pub fn retry_failed(
    ops: &dyn RetryOps,
    kind: Option<JobKind>,
    asset_ids: Option<&[i64]>,
) -> Result<RetryFailedResult, CommandError> {
    if let Some(ids) = asset_ids {
        return retry_assets(ops, kind, ids);
    }
    let kinds: Vec<JobKind> = match kind {
        Some(JobKind::Scan) => {
            return Err(CommandError::new(
                ErrorCode::InvalidInput,
                "invalid input: kind",
            ));
        }
        Some(k) => vec![k],
        None => ORDER.to_vec(),
    };
    let mut reset = BTreeMap::new();
    for k in kinds {
        let n = match k {
            JobKind::Meta | JobKind::Thumb | JobKind::Hash => ops.processing(k)?,
            JobKind::Index => ops.index()?,
            JobKind::Ai => ops.ai()?,
            JobKind::Scene => ops.scene()?,
            JobKind::Plugin => ops.plugin()?,
            JobKind::Scan => continue,
        };
        reset.insert(k, n);
    }
    Ok(RetryFailedResult {
        reset,
        skipped: None,
        summary: ops.summary()?,
    })
}

fn retry_assets(
    ops: &dyn RetryOps,
    kind: Option<JobKind>,
    ids: &[i64],
) -> Result<RetryFailedResult, CommandError> {
    let invalid = |e: DismissError| CommandError::from(IngestError::from(e));
    let Some(kind) = kind else {
        return Err(invalid(DismissError::InvalidInput("kind")));
    };
    check_failure_kind(kind).map_err(invalid)?;
    let ids = check_asset_ids(ids).map_err(invalid)?;
    let (reset, skipped) = match kind {
        JobKind::Ai => ops.ai_assets(&ids)?,
        _ => ops.processing_assets(kind, &ids)?,
    };
    Ok(RetryFailedResult {
        reset: BTreeMap::from([(kind, reset)]),
        skipped: Some(skipped),
        summary: ops.summary()?,
    })
}

/// 실제 서비스에 연결한 구현.
pub struct LiveRetry {
    pub ingest: Arc<Ingest>,
    pub ai: Arc<AiService>,
    pub plugins: Arc<PluginJobs>,
    pub search: Arc<SearchService>,
}

impl LiveRetry {
    /// `jobs` 표의 실패 행 (처리 재시도가 이미 같은 일을 하는 meta·thumb·hash 는 쓰지 않는다)
    fn job_rows(&self, kind: JobKind) -> Result<u64, CommandError> {
        let n = self
            .ingest
            .jobs()
            .retry_failed(Some(kind))
            .map_err(mam_core::scan::IngestError::from)?;
        Ok(n as u64)
    }
}

impl RetryOps for LiveRetry {
    fn processing(&self, kind: JobKind) -> Result<u64, CommandError> {
        let r = self.ingest.retry_processing(Some(kind), None)?;
        Ok(match kind {
            JobKind::Meta => r.meta,
            JobKind::Thumb => r.thumb,
            _ => r.hash,
        } as u64)
    }

    fn index(&self) -> Result<u64, CommandError> {
        self.search.revive_failed()
    }

    fn ai(&self) -> Result<u64, CommandError> {
        let queued = self.ai.retry_failed(None)?.queued;
        Ok(queued + self.job_rows(JobKind::Ai)?)
    }

    fn scene(&self) -> Result<u64, CommandError> {
        self.job_rows(JobKind::Scene)
    }

    fn plugin(&self) -> Result<u64, CommandError> {
        let mut n = 0;
        for c in self.plugins.task_counts()? {
            if c.failed == 0 {
                continue;
            }
            match self.plugins.retry_failed(&c.plugin_id) {
                Ok(done) => n += done,
                // 세는 사이에 제거된 플러그인 — 건너뛴다
                Err(PluginJobsError::NotInstalled) => {}
                Err(e) => return Err(retry_error(e)),
            }
        }
        Ok(n + self.job_rows(JobKind::Plugin)?)
    }

    fn processing_assets(&self, kind: JobKind, ids: &[i64]) -> Result<(u64, u64), CommandError> {
        let (mut reset, mut skipped) = (0, 0);
        for id in ids {
            match self.ingest.retry_processing(Some(kind), Some(*id)) {
                Ok(r) => {
                    let n = match kind {
                        JobKind::Meta => r.meta,
                        JobKind::Thumb => r.thumb,
                        _ => r.hash,
                    };
                    if n > 0 {
                        reset += 1;
                    } else {
                        skipped += 1;
                    }
                }
                // 오프라인·없는 자산은 건너뛴다 (되돌려도 처리되지 않는다)
                Err(IngestError::NotFound | IngestError::Offline) => skipped += 1,
                Err(e) => return Err(e.into()),
            }
        }
        Ok((reset, skipped))
    }

    fn ai_assets(&self, ids: &[i64]) -> Result<(u64, u64), CommandError> {
        let queued = self.ai.retry_failed(Some(ids))?.queued;
        let rows = self
            .ingest
            .retry_failed_job_rows(JobKind::Ai, ids)
            .map_err(CommandError::from)? as u64;
        let reset = queued + rows;
        Ok((reset, (ids.len() as u64).saturating_sub(reset)))
    }

    fn summary(&self) -> Result<JobSummary, CommandError> {
        // 어느 경로(처리·색인·ai·scene·plugin)든 되돌린 직후의 수를 보여야 한다 — 집계 TTL 을 건너뛴다
        self.ingest.invalidate_failure_counts();
        self.ingest.jobs().notify();
        Ok(self.ingest.summary()?)
    }
}

#[cfg(test)]
#[path = "job_retry_tests.rs"]
mod tests;
