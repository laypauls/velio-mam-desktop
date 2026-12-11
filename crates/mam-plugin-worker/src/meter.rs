//! CPU 시간 계량 — interrupt handler 가 읽는다. 호출 시작 이후 **이 스레드가 실제로 쓴 CPU 시간**(Windows `GetThreadTimes`
//! user+kernel)이 한도를 넘으면 중단한다. 벽시계가 아니므로 PC 가 바빠 스레드가 선점당해도(부하) 값이 늘지 않고,
//! 호스트 함수 응답을 기다리는 시간(블로킹)도 쓰지 않는다. 벽시계 안전 상한은 호스트의 호출 타임아웃이 맡는다.
//! 스레드 시간의 해상도는 OS 틱(≈15.6 ms)이라 한도(수백 ms~초)에는 충분하다.
//! Windows 가 아니면 호출 시작부터의 경과 시간에서 호스트 대기 시간을 뺀 값으로 대체한다(이 앱은 Windows 전용 — 개발 편의용).

use std::cell::Cell;
use std::time::{Duration, Instant};

/// 스레드 CPU 시간을 읽는 최소 간격(벽시계). interrupt handler 는 자주 불리므로 시스템 호출을 이 간격으로 줄인다
const SAMPLE_EVERY: Duration = Duration::from_millis(5);

pub struct Meter {
    limit: Duration,
    cpu_start: Cell<Duration>,
    last_sample: Cell<Instant>,
    #[cfg(not(windows))]
    wall_start: Cell<Instant>,
    #[cfg(not(windows))]
    blocked: Cell<Duration>,
    tripped: Cell<bool>,
}

/// 현재 스레드가 지금까지 쓴 CPU 시간(user+kernel)
#[cfg(windows)]
fn thread_cpu() -> Duration {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut c, mut e, mut k, mut u) = (zero, zero, zero, zero);
    // SAFETY: 모든 포인터는 이 스택 프레임의 유효한 FILETIME 이고, GetCurrentThread 는 항상 유효한 의사 핸들이다
    let ok = unsafe { GetThreadTimes(GetCurrentThread(), &mut c, &mut e, &mut k, &mut u) };
    if ok == 0 {
        return Duration::ZERO;
    }
    let ticks = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
    // FILETIME = 100 ns 단위
    Duration::from_nanos((ticks(k) + ticks(u)).saturating_mul(100))
}

#[cfg(not(windows))]
fn thread_cpu() -> Duration {
    Duration::ZERO
}

impl Meter {
    /// `cpu_ms == 0` 이면 제한 없음
    pub fn new(cpu_ms: u64) -> Self {
        Self {
            limit: Duration::from_millis(cpu_ms),
            cpu_start: Cell::new(thread_cpu()),
            last_sample: Cell::new(Instant::now()),
            #[cfg(not(windows))]
            wall_start: Cell::new(Instant::now()),
            #[cfg(not(windows))]
            blocked: Cell::new(Duration::ZERO),
            tripped: Cell::new(false),
        }
    }

    pub fn begin(&self) {
        self.cpu_start.set(thread_cpu());
        self.last_sample.set(Instant::now());
        #[cfg(not(windows))]
        {
            self.wall_start.set(Instant::now());
            self.blocked.set(Duration::ZERO);
        }
        self.tripped.set(false);
    }

    /// 호스트 함수 응답을 기다린 시간. Windows 에서는 스레드 CPU 시간이 대기를 세지 않으므로 필요 없다
    pub fn add_blocked(&self, _d: Duration) {
        #[cfg(not(windows))]
        self.blocked.set(self.blocked.get() + _d);
    }

    fn used(&self) -> Duration {
        #[cfg(windows)]
        {
            thread_cpu().saturating_sub(self.cpu_start.get())
        }
        #[cfg(not(windows))]
        {
            self.wall_start
                .get()
                .elapsed()
                .saturating_sub(self.blocked.get())
        }
    }

    /// interrupt handler 용 — 한도를 넘었으면 true 를 돌려주고 기록한다
    pub fn check(&self) -> bool {
        if self.limit.is_zero() || self.tripped.get() {
            return self.tripped.get();
        }
        let now = Instant::now();
        if now.duration_since(self.last_sample.get()) < SAMPLE_EVERY {
            return false;
        }
        self.last_sample.set(now);
        if self.used() > self.limit {
            self.tripped.set(true);
        }
        self.tripped.get()
    }

    pub fn tripped(&self) -> bool {
        self.tripped.get()
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// T-pwrk-meter-01 (Boundary): CPU 를 태우는 루프는 한도를 넘으면 trip 한다
    #[test]
    fn t_pwrk_meter_01_busy_loop_trips() {
        // Arrange
        let m = Meter::new(100);
        m.begin();
        // Act
        let t0 = Instant::now();
        let mut x = 0u64;
        while !m.check() {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1);
            assert!(t0.elapsed() < Duration::from_secs(30), "never tripped");
        }
        // Assert
        assert!(m.tripped());
        assert!(x != 1);
    }

    /// T-pwrk-meter-02 (Boundary): 벽시계가 한도를 훨씬 넘어도 CPU 를 쓰지 않으면(대기·선점) trip 하지 않는다
    #[test]
    fn t_pwrk_meter_02_sleeping_does_not_trip() {
        // Arrange
        let m = Meter::new(100);
        m.begin();
        // Act
        for _ in 0..8 {
            std::thread::sleep(Duration::from_millis(50));
            assert!(!m.check());
        }
        // Assert
        assert!(!m.tripped());
    }

    /// T-pwrk-meter-03: 한도 0 은 무제한, begin 이 trip 을 해제한다
    #[test]
    fn t_pwrk_meter_03_zero_unlimited_and_begin_resets() {
        let unlimited = Meter::new(0);
        std::thread::sleep(Duration::from_millis(10));
        assert!(!unlimited.check());

        let m = Meter::new(1);
        m.begin();
        let t0 = Instant::now();
        while !m.check() {
            assert!(t0.elapsed() < Duration::from_secs(30), "never tripped");
        }
        m.begin();
        assert!(!m.tripped());
    }
}
