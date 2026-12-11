//! `jobs.kind='ai'` 실행기를 감싸 AI 단계 뒤에 얼굴 단계를 처리한다 — 새 작업 종류(= `jobs`/`ai_task_state` CHECK 재생성)를 만들지 않으려는 선택.

use std::sync::Arc;

use super::run::{FaceStep, StepOutcome};
use crate::jobs::{Job, JobContext, JobError, JobExecutor, JobOutcome};

pub struct FaceJobExecutor {
    inner: Arc<dyn JobExecutor>,
    step: Arc<FaceStep>,
}

impl FaceJobExecutor {
    /// `inner` = 기존 AI 실행기. AI 단계의 결과(성공·재시도·실패)는 그대로 돌려주고, 얼굴 단계는 그 뒤에 끼운다.
    pub fn new(inner: Arc<dyn JobExecutor>, step: Arc<FaceStep>) -> Self {
        Self { inner, step }
    }
}

impl JobExecutor for FaceJobExecutor {
    fn execute(&self, job: &Job, ctx: &JobContext<'_>) -> Result<JobOutcome, JobError> {
        let ai = self.inner.execute(job, ctx);
        // AI 단계가 양보했거나 멈춤 요청이 있으면 얼굴 단계는 다음 기회에 한다
        if matches!(ai, Ok(JobOutcome::Yielded)) || ctx.should_stop() {
            return ai;
        }
        match self.step.run(job, &|| ctx.should_stop()) {
            Ok(StepOutcome::Idle | StepOutcome::Done) => ai,
            Ok(StepOutcome::Yield) => ai.and(Ok(JobOutcome::Yielded)),
            Ok(StepOutcome::Retry(code)) => {
                ai.and(Err(JobError::retryable(format!("face step retry: {code}"))))
            }
            // DB·파일 오류는 일시적일 수 있다 — 메시지에 이름·경로가 없다
            Err(e) => ai.and(Err(JobError::retryable(format!("face step failed: {e}")))),
        }
    }
}
