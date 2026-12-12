//! 색인 워커의 Outbox 유지보수 연결 — 실패 이벤트 부활(시작 시·1시간마다·수동)과 `done` 행 정리(유휴 시 24시간마다).
//! SQL·주기 판정은 `mam_search::sync` 에 있고 여기서는 쓰기 스레드(`pool.write(Low)`)로 보내고 로그·알림만 한다.
//! 정리는 창(5,000 event_id)마다 쓰기를 따로 보내 사용자 편집(`High`)이 사이에 끼어들게 한다.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use mam_core::SharedClock;
use mam_db::{DbPool, PoolError, Priority};
use mam_search::sync::{PurgeState, Schedule, purge_window, revive_failed, revive_failed_report};

use crate::error::{CommandError, ErrorCode};

/// 색인 실패 수가 바뀌었을 때(배치 실패·부활) 작업 요약을 다시 만들게 하는 알림 — lib.rs 가 `JobQueue::notify` 를 꽂는다
pub type OutboxHook = Arc<dyn Fn() + Send + Sync>;

/// 워커가 계속 돌아도 되는가 (`false` = DB 쓰기 스레드가 사라졌다 — 종료 중)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Flow {
    Continue,
    Stop,
}

/// 실패 이벤트를 즉시 부활시킨다 (수동 재시도). 대기로 바뀐 이벤트 수.
pub(crate) fn revive_now(pool: &DbPool) -> Result<u64, CommandError> {
    match pool.write(Priority::Low, |c| Ok(revive_failed(c))) {
        Ok(Ok(n)) => Ok(n),
        Ok(Err(e)) => Err(CommandError::logged(
            ErrorCode::Internal,
            "search index maintenance failed",
            &e,
        )),
        Err(e) => Err(e.into()),
    }
}

/// 워커 스레드가 쥐는 유지보수 상태.
#[derive(Default)]
pub(crate) struct Maintenance {
    schedule: Schedule,
}

impl Maintenance {
    /// 부활 시각이면 부활시킨다 (시작 직후 1회, 이후 1시간마다). 실패해도 다음 주기로 미룬다 — 바쁜 루프를 만들지 않는다.
    pub(crate) fn revive_if_due(
        &mut self,
        pool: &DbPool,
        clock: &SharedClock,
        hook: &OutboxHook,
    ) -> Flow {
        let now = clock.now_ms();
        if !self.schedule.revive_due(now) {
            return Flow::Continue;
        }
        self.schedule.revived(now);
        match pool.write(Priority::Low, |c| Ok(revive_failed_report(c))) {
            // 이미 반영돼 done 으로 접힌 행도 실패 수를 바꾼다 — 대기로 바뀐 행이 0 이어도 알린다
            Ok(Ok(r)) if r.changed() => {
                tracing::info!(
                    revived = r.revived,
                    folded = r.folded,
                    "revived failed search index events"
                );
                hook();
            }
            Ok(Ok(_)) => {}
            Ok(Err(e)) => tracing::warn!(%e, "cannot revive failed search index events"),
            Err(PoolError::WriterGone) => return Flow::Stop,
            Err(e) => tracing::warn!(%e, "cannot revive failed search index events"),
        }
        Flow::Continue
    }

    /// 정리 시각이면 `done` 행을 창 단위로 지운다 (워커가 유휴일 때만 부른다 — 시작 후 첫 유휴 1회, 이후 24시간마다).
    pub(crate) fn purge_if_due(
        &mut self,
        pool: &DbPool,
        clock: &SharedClock,
        stop: &AtomicBool,
    ) -> Flow {
        let now = clock.now_ms();
        if !self.schedule.purge_due(now) {
            return Flow::Continue;
        }
        self.schedule.purged(now);
        let mut state = PurgeState::default();
        let mut total = 0u64;
        while !stop.load(Ordering::Relaxed) {
            let st = state;
            match pool.write(Priority::Low, move |c| {
                let mut st = st;
                let step = purge_window(c, now, &mut st);
                Ok(step.map(|s| (s, st)))
            }) {
                Ok(Ok((step, next))) => {
                    total += step.deleted;
                    state = next;
                    if step.done {
                        break;
                    }
                }
                Ok(Err(e)) => {
                    tracing::warn!(%e, "cannot purge processed search outbox rows");
                    break;
                }
                Err(PoolError::WriterGone) => return Flow::Stop,
                Err(e) => {
                    tracing::warn!(%e, "cannot purge processed search outbox rows");
                    break;
                }
            }
        }
        if total > 0 {
            tracing::info!(rows = total, "purged processed search outbox rows");
        }
        Flow::Continue
    }
}

#[cfg(test)]
#[path = "search_maintenance_tests.rs"]
mod tests;
