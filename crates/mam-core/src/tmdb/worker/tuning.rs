//! 워커 한도·주기 — 기본값은 명세 값이고, 시험이 줄여서 경계를 확인한다.

/// 한도·주기 (기본값 = 명세 값 — 시험이 줄여서 경계를 확인한다)
#[derive(Debug, Clone)]
pub struct WorkerTuning {
    pub flush_every_ms: i64,
    pub flush_max: usize,
    pub promote_every_ms: i64,
    pub promote_batch: usize,
    pub gate_retry_ms: i64,
    pub scope_retry_ms: i64,
    pub deferred_cap: i64,
    pub deferred_max_age_ms: i64,
    pub lease_ms: i64,
    pub waiter_settle_ms: i64,
    pub waiter_sample: usize,
    pub waiter_backpressure_ms: i64,
    pub cleanup_every_ms: i64,
    pub cleanup_batch: usize,
    pub repair_every_ms: i64,
    pub repair_batch: usize,
    pub offline_base_ms: i64,
    pub offline_max_ms: i64,
    pub retry_base_ms: i64,
    pub retry_max_ms: i64,
}

impl Default for WorkerTuning {
    fn default() -> Self {
        const SEC: i64 = 1000;
        const DAY: i64 = 86_400_000;
        Self {
            flush_every_ms: SEC,
            flush_max: 256,
            promote_every_ms: 10 * SEC,
            promote_batch: 500,
            gate_retry_ms: 60 * SEC,
            scope_retry_ms: 600 * SEC,
            deferred_cap: 50_000,
            deferred_max_age_ms: 30 * DAY,
            lease_ms: 60 * SEC,
            waiter_settle_ms: 20 * SEC,
            waiter_sample: 50,
            waiter_backpressure_ms: 30 * SEC,
            cleanup_every_ms: 6 * 3600 * SEC,
            cleanup_batch: 500,
            repair_every_ms: 600 * SEC,
            repair_batch: 200,
            offline_base_ms: 30 * SEC,
            offline_max_ms: 300 * SEC,
            retry_base_ms: 30 * SEC,
            retry_max_ms: 3600 * SEC,
        }
    }
}
