//! 요청 속도 제한 — 토큰 버킷(초당 20, 순간 20) + 전역 정지 시각(429 `Retry-After`). 시각은 주입 시계가 정한다.

use std::sync::Mutex;
use std::time::Duration;

use crate::SharedClock;

/// 초당 허용 요청 수 (TMDB 의 약 40/s 보다 낮게)
pub const RATE_PER_SEC: f64 = 20.0;
const BURST: f64 = 20.0;

struct State {
    tokens: f64,
    last_ms: i64,
    paused_until_ms: i64,
}

/// 워커·직접 검색(IPC)이 공유한다
pub struct Limiter {
    clock: SharedClock,
    state: Mutex<State>,
}

impl Limiter {
    pub fn new(clock: SharedClock) -> Self {
        let now = clock.now_ms();
        Self {
            clock,
            state: Mutex::new(State {
                tokens: BURST,
                last_ms: now,
                paused_until_ms: 0,
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn refill(s: &mut State, now: i64) {
        if now > s.last_ms {
            s.tokens = (s.tokens + (now - s.last_ms) as f64 / 1000.0 * RATE_PER_SEC).min(BURST);
        }
        s.last_ms = now.max(s.last_ms);
    }

    /// 토큰 1개를 쓴다. 못 쓰면 기다려야 할 시간 (전역 정지가 길면 그만큼)
    pub fn try_acquire(&self) -> Result<(), Duration> {
        let now = self.clock.now_ms();
        let mut s = self.lock();
        if s.paused_until_ms > now {
            return Err(ms((s.paused_until_ms - now) as u64));
        }
        Self::refill(&mut s, now);
        if s.tokens >= 1.0 {
            s.tokens -= 1.0;
            Ok(())
        } else {
            let need = ((1.0 - s.tokens) / RATE_PER_SEC * 1000.0).ceil() as u64;
            Err(ms(need.max(1)))
        }
    }

    /// HTTP 를 부르지 않아 쓰지 않은 토큰을 돌려준다
    pub fn refund(&self) {
        let mut s = self.lock();
        s.tokens = (s.tokens + 1.0).min(BURST);
    }

    /// 429 — `until_ms` 까지 모든 요청을 멈춘다 (더 늦은 값만 받아들인다)
    pub fn pause_until(&self, until_ms: i64) {
        let mut s = self.lock();
        s.paused_until_ms = s.paused_until_ms.max(until_ms);
    }

    /// 전역 정지가 끝나는 시각 (정지 중이 아니면 `None`)
    pub fn paused_until(&self) -> Option<i64> {
        let until = self.lock().paused_until_ms;
        (until > self.clock.now_ms()).then_some(until)
    }
}

fn ms(v: u64) -> Duration {
    Duration::from_millis(v)
}
