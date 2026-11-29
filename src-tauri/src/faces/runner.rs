//! 얼굴 인식 예약 루프 — 새 자산 감시·작업 등록·재대기·미분류 묶기·통계 정리·진행 이벤트. 꺼져 있으면 아무 일도 하지 않는다.

use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use mam_core::faces::FaceAnalyzer;
use mam_core::faces::{FaceCounts, is_enabled};
use mam_db::DbError;

use super::service::FaceService;
use super::types::{FacesProgress, PROGRESS_EVENT};
use crate::ai::StopSignal;

/// 틱 주기 (AI 신규 자산 확인과 같다)
pub const TICK: Duration = Duration::from_secs(5);
/// 건너뛴 자산을 다시 대기시키는 주기 (틱 12회 = 1분)
const REQUEUE_EVERY: u32 = 12;
/// 미분류 묶기 후보 점검 주기 (틱 6회 = 30초)
const GROUP_EVERY: u32 = 6;
/// `faces://progress` 최소 간격 (틱이 더 짧아져도 이보다 자주 보내지 않는다)
pub(super) const MIN_PROGRESS_INTERVAL: Duration = Duration::from_secs(1);
/// 인물 통계 정리 주기 (틱 120회 = 10분)
const RECONCILE_EVERY: u32 = 120;

pub struct FaceRunner {
    stop: Arc<StopSignal>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

/// 틱 사이에 이어지는 상태
#[derive(Default)]
pub(super) struct TickState {
    pub(super) n: u32,
    /// 시작 후 벡터 파일 정합성 점검을 마쳤는가 (복원된 DB 가 파일 밖을 가리키는 얼굴을 지운다)
    verified: bool,
    last_progress: Option<FaceCounts>,
    /// 마지막으로 진행 이벤트를 보낸 시각 (최소 간격 [`MIN_PROGRESS_INTERVAL`])
    last_emit: Option<std::time::Instant>,
    /// 마지막으로 묶기를 끝까지 본 시점의 최대 face_id (그 뒤 새 얼굴이 생겼는지 판단)
    grouped_upto: i64,
}

impl FaceRunner {
    pub fn start(service: Arc<FaceService>) -> Arc<Self> {
        let stop = Arc::new(StopSignal::default());
        let thread = {
            let stop = Arc::clone(&stop);
            std::thread::Builder::new()
                .name("mam-faces-tick".into())
                .spawn(move || {
                    let mut st = TickState::default();
                    loop {
                        if let Err(e) = tick(&service, &mut st) {
                            tracing::warn!(code = ?e.code(), "face recognition tick failed");
                        }
                        st.n = st.n.wrapping_add(1);
                        if stop.wait(TICK) {
                            break;
                        }
                    }
                })
                .map_err(|e| tracing::error!(%e, "cannot start the face recognition thread"))
                .ok()
        };
        Arc::new(Self {
            stop,
            thread: Mutex::new(thread),
        })
    }

    pub fn request_stop(&self) {
        self.stop.set();
    }

    /// 스레드를 멈추고 `grace` 안에서만 기다린다. 넘긴 스레드는 떼어 둔다. 떼어 낸 수를 돌려준다.
    pub fn stop_within(&self, grace: Duration) -> usize {
        self.stop.set();
        let handles: Vec<_> = self
            .thread
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .into_iter()
            .collect();
        let abandoned = mam_core::join::join_within(handles, grace);
        if abandoned > 0 {
            tracing::warn!(abandoned, "face recognition thread still busy at shutdown");
        }
        abandoned
    }
}

pub(super) fn tick(
    svc: &Arc<FaceService>,
    st: &mut TickState,
) -> Result<(), crate::error::CommandError> {
    let pool = svc.hub.pool();
    if !st.verified {
        // 꺼져 있어도 한다 — 가리킬 벡터가 없는 얼굴 행을 남겨 두지 않는다 (켜져 있으면 다시 대기시킨다)
        let report = svc.hub.verify_vectors()?;
        if report.faces > 0 {
            tracing::warn!(
                faces = report.faces,
                assets = report.assets,
                "face rows without matching vectors were removed"
            );
            svc.changed("auto");
        }
        st.verified = true;
    }
    if !pool.read(|c| Ok::<_, DbError>(is_enabled(c)?))? {
        st.last_progress = None;
        return Ok(());
    }
    let ready = svc.analyzer.ready();
    // 새 자산 등록은 모델이 없어도 한다(상태 행만 늘린다). 작업은 모델이 준비된 뒤에만 만든다 — 없는 모델로 돌려 건너뛰게 하지 않는다
    svc.sched.enqueue_new_since_watermark()?;
    if ready {
        svc.sched.dispatch()?;
    }
    if st.n.is_multiple_of(REQUEUE_EVERY) {
        svc.sched.requeue_waiting(ready)?;
    }
    if st.n.is_multiple_of(GROUP_EVERY) && ready {
        group(svc, st)?;
    }
    if st.n.is_multiple_of(RECONCILE_EVERY) {
        let n = svc.hub.reconcile(200)?;
        if n > 0 {
            svc.changed("auto");
        }
    }
    progress(svc, st)
}

/// 새 얼굴이 생겼거나 한 바퀴를 아직 다 돌지 않았으면 미분류를 묶는다
fn group(svc: &Arc<FaceService>, st: &mut TickState) -> Result<(), crate::error::CommandError> {
    let top = svc.hub.max_face_id()?;
    if top == st.grouped_upto && !svc.hub.group_in_progress()? {
        return Ok(());
    }
    let report = svc.hub.group_unassigned_configured()?;
    if report.joined + report.new_persons > 0 {
        svc.changed("auto");
    }
    if !svc.hub.group_in_progress()? {
        st.grouped_upto = top; // 한 바퀴를 끝까지 봤다
    }
    Ok(())
}

/// 처리 중이거나 값이 바뀌었을 때만 `faces://progress` 를 보낸다 (큰 라이브러리에서 전체 계수를 몰아 하지 않는다)
/// 마지막 발행 뒤 최소 간격이 안 지났으면 true
pub(super) fn progress_throttled(
    last: Option<std::time::Instant>,
    now: std::time::Instant,
) -> bool {
    last.is_some_and(|t| now.saturating_duration_since(t) < MIN_PROGRESS_INTERVAL)
}

fn progress(svc: &Arc<FaceService>, st: &mut TickState) -> Result<(), crate::error::CommandError> {
    if progress_throttled(st.last_emit, std::time::Instant::now()) {
        return Ok(());
    }
    let queued = svc.hub.queued_count()?;
    if queued == 0 && st.last_progress.is_some_and(|p| p.queued == 0) {
        return Ok(());
    }
    let counts = svc.hub.counts()?;
    if st.last_progress != Some(counts) {
        svc.emit(
            PROGRESS_EVENT,
            &FacesProgress {
                counts,
                paused: svc.paused(),
            },
        );
        st.last_progress = Some(counts);
        st.last_emit = Some(std::time::Instant::now());
    }
    Ok(())
}
