//! 얼굴 단계 실행 — 자산 1개: 설정·모델·원본 확인 -> 분석(원본 읽기 전용) -> 저장.
//!
//! 실패는 `face_task_state` 에만 기록한다 (경로·이름 없는 고정 코드). 오프라인·모델 없음은 `skipped` 로 두고 [`FaceScheduler`] 가 돌아오면 다시 대기시킨다.

use std::sync::Arc;

use mam_db::Priority;
use mam_media::MediaKind;
use rusqlite::{OptionalExtension, params};

use super::analyzer::{FaceAnalyzer, FaceFailure, FaceMedia, FaceRequest, FailureKind};
use super::hub::FaceHub;
use super::settings::is_enabled;
use super::types::Result;
use crate::jobs::{Job, MAX_ATTEMPTS};
use crate::processing::{Source, file_is_current, load_source};

/// 단계 결과 — 실행기가 작업 결과로 바꾼다
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepOutcome {
    /// 할 일이 없었다 (행 없음·꺼짐·비활성·건너뜀)
    Idle,
    /// 분석·저장을 마쳤다
    Done,
    /// 일시정지·종료로 중단 — 상태는 대기 그대로
    Yield,
    /// 일시 실패 — 대기열 백오프로 다시 시도 (상태는 대기, 한도에 닿으면 `failed`)
    Retry(&'static str),
}

pub struct FaceStep {
    hub: Arc<FaceHub>,
    analyzer: Arc<dyn FaceAnalyzer>,
}

impl FaceStep {
    pub fn new(hub: Arc<FaceHub>, analyzer: Arc<dyn FaceAnalyzer>) -> Self {
        Self { hub, analyzer }
    }

    pub fn hub(&self) -> &Arc<FaceHub> {
        &self.hub
    }

    /// 상태 행을 바꾼다. 행이 이미 사라졌으면(끔·모두 삭제) 아무것도 하지 않는다.
    fn set_state(
        &self,
        asset_id: i64,
        state: &'static str,
        code: Option<&'static str>,
        attempts: Option<i64>,
    ) -> Result<()> {
        let now = self.hub.clock.now_ms();
        self.hub.write(Priority::Low, move |c| {
            c.execute(
                "UPDATE face_task_state SET state = ?2, error_code = ?3, attempts = COALESCE(?4, attempts),
                   updated_at = ?5 WHERE asset_id = ?1 AND state IN ('queued', 'running')",
                params![asset_id, state, code, attempts, now],
            )?;
            Ok(())
        })
    }

    fn drop_waiting(&self, asset_id: i64) -> Result<()> {
        self.hub.write(Priority::Low, move |c| {
            c.execute(
                "DELETE FROM face_task_state WHERE asset_id = ?1 AND state IN ('queued', 'running')",
                [asset_id],
            )?;
            Ok(())
        })
    }

    /// 자산 1개 처리. `stop()` 이 true 면 가능한 빨리 양보한다.
    pub fn run(&self, job: &Job, stop: &dyn Fn() -> bool) -> Result<StepOutcome> {
        let Some(asset_id) = job.asset_id else {
            return Ok(StepOutcome::Idle);
        };
        let state: Option<(String, bool)> = self.hub.read(|c| {
            Ok(c.query_row(
                "SELECT state, ?2 FROM face_task_state WHERE asset_id = ?1",
                params![asset_id, is_enabled(c)?],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
        })?;
        let Some((state, enabled)) = state else {
            return Ok(StepOutcome::Idle);
        };
        if !matches!(state.as_str(), "queued" | "running") {
            return Ok(StepOutcome::Idle);
        }
        if !enabled {
            self.drop_waiting(asset_id)?; // 꺼진 뒤 남은 대기분 — 실행하지 않고 지운다
            return Ok(StepOutcome::Idle);
        }
        if !self.analyzer.ready() {
            self.set_state(asset_id, "skipped", Some("model_missing"), None)?;
            return Ok(StepOutcome::Idle);
        }
        let source = self.hub.read(|c| Ok(load_source(c, asset_id)?))?;
        let (snap, path) = match source {
            Source::Inactive => {
                self.set_state(asset_id, "skipped", Some("asset_inactive"), None)?;
                return Ok(StepOutcome::Idle);
            }
            // 오프라인·파일 없음은 삭제가 아니다 — 볼륨이 돌아오면 다시 대기시킨다
            Source::Unavailable => {
                self.set_state(asset_id, "skipped", Some("source_unavailable"), None)?;
                return Ok(StepOutcome::Idle);
            }
            Source::Ready(snap, path) => (snap, path),
        };
        // DB 의 크기·수정 시각이 디스크와 다르면(스캔이 아직 반영 못 한 변경) 낡은 정보로 분석하지 않는다 — 다른 AI 단계·장면 검출과 같은 규칙.
        // 건너뜀으로 두고 재대기 루프가 다시 확인한다 (스캔이 새 자산으로 바꾸면 비활성이 된다)
        if !file_is_current(&path, &snap) {
            self.set_state(asset_id, "skipped", Some("source_changed"), None)?;
            return Ok(StepOutcome::Idle);
        }
        let media = match snap.kind {
            MediaKind::Image => FaceMedia::Image,
            // 영상·음성은 대상이 아니다 — 대기열에 남은 행도 여기서 건너뜀으로 정리된다
            MediaKind::Video | MediaKind::Audio => {
                self.set_state(asset_id, "skipped", Some("unsupported"), None)?;
                return Ok(StepOutcome::Idle);
            }
        };
        if stop() {
            return Ok(StepOutcome::Yield);
        }
        self.set_state(asset_id, "running", None, None)?;
        let req = FaceRequest {
            asset_id,
            media,
            path,
        };
        match self.analyzer.analyze(&req, stop) {
            Ok(found) => {
                let model = self.analyzer.model();
                // 저장할 때마다 현재 설정을 읽는다 — 값을 바꾸면 다음 얼굴부터 반영된다
                let threshold = self.hub.group_threshold()?;
                match self.hub.persist(asset_id, &model, found, threshold) {
                    Ok(_) => Ok(StepOutcome::Done),
                    // 저장 실패가 한도까지 반복되면 `failed` + 고정 코드로 끝낸다 (대기 행이 영원히 다시 등록되지 않게)
                    Err(e) if job.attempts + 1 >= MAX_ATTEMPTS => {
                        tracing::warn!(asset_id, code = "store_failed", error = %e, "face result could not be stored; giving up");
                        self.set_state(
                            asset_id,
                            "failed",
                            Some("store_failed"),
                            Some(job.attempts + 1),
                        )?;
                        Ok(StepOutcome::Idle)
                    }
                    Err(e) => Err(e),
                }
            }
            Err(f) => {
                // 코드·종류·자산 번호만 남긴다 (경로·이름·얼굴 내용 없음) — 상태 행의 error_code 와 같은 값
                tracing::warn!(asset_id, code = f.code, kind = ?f.kind, attempts = job.attempts, "face analysis did not complete");
                self.after_failure(job, asset_id, f)
            }
        }
    }

    fn after_failure(&self, job: &Job, asset_id: i64, f: FaceFailure) -> Result<StepOutcome> {
        match f.kind {
            FailureKind::Cancelled => {
                self.set_state(asset_id, "queued", None, None)?;
                Ok(StepOutcome::Yield)
            }
            FailureKind::Skip => {
                self.set_state(asset_id, "skipped", Some(f.code), None)?;
                Ok(StepOutcome::Idle)
            }
            FailureKind::Permanent => {
                self.set_state(asset_id, "failed", Some(f.code), Some(job.attempts + 1))?;
                Ok(StepOutcome::Idle)
            }
            FailureKind::Retry if job.attempts + 1 >= MAX_ATTEMPTS => {
                self.set_state(asset_id, "failed", Some(f.code), Some(job.attempts + 1))?;
                Ok(StepOutcome::Idle)
            }
            FailureKind::Retry => {
                self.set_state(asset_id, "queued", Some(f.code), Some(job.attempts + 1))?;
                Ok(StepOutcome::Retry(f.code))
            }
        }
    }
}
