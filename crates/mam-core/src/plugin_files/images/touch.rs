//! 사용 시각(`last_used_at`) 기록 버퍼 — 표시할 때마다 DB 를 쓰지 않는다.
//!
//! `record` 는 맵에 넣기만 하고, 항목이 [`FLUSH_AT`] 개 이상이거나 마지막 flush 뒤 [`FLUSH_EVERY`] 가 지나면 그 호출 스레드에서
//! 한 트랜잭션으로 모아 쓴다. SQL 이 1시간 단위(`TOUCH_GRANULARITY_MS`)로만 갱신해 반복 표시가 행을 다시 쓰지 않는다.
//! 실패하면 항목을 유지한다(상한 [`MAX_PENDING`] — 넘는 새 항목은 버림). 종료 시 최대 60초분 유실은 LRU 정밀도에만 영향.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use mam_db::{DbPool, Priority};

use super::ImageId;

const FLUSH_AT: usize = 512;
const FLUSH_EVERY: Duration = Duration::from_secs(60);
/// 실패 뒤 재시도 간격 (항목이 많이 쌓여 있어도 매 호출이 쓰기를 시도하지 않게)
const RETRY_AFTER_FAILURE: Duration = Duration::from_secs(1);
const MAX_PENDING: usize = 4096;
const WRITE_WAIT: Duration = Duration::from_millis(500);

struct TouchState {
    pending: HashMap<(String, ImageId), i64>,
    last_flush: Instant,
    flushing: bool,
    failed_at: Option<Instant>,
}

pub struct TouchBuffer {
    inner: Mutex<TouchState>,
}

impl Default for TouchBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl TouchBuffer {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(TouchState {
                pending: HashMap::new(),
                last_flush: Instant::now(),
                flushing: false,
                failed_at: None,
            }),
        }
    }

    /// 사용 기록 — 임계에 닿으면 이 스레드에서 flush (프로토콜 핸들러는 이미 `spawn_blocking` 안)
    pub fn record(&self, pool: &DbPool, plugin_id: &str, image_id: &ImageId, now_ms: i64) {
        let due = {
            let mut s = self.lock();
            let key = (plugin_id.to_owned(), image_id.clone());
            if s.pending.len() < MAX_PENDING || s.pending.contains_key(&key) {
                let slot = s.pending.entry(key).or_insert(now_ms);
                *slot = (*slot).max(now_ms);
            }
            let backoff_over = s
                .failed_at
                .is_none_or(|t| t.elapsed() >= RETRY_AFTER_FAILURE);
            !s.flushing
                && backoff_over
                && (s.pending.len() >= FLUSH_AT || s.last_flush.elapsed() >= FLUSH_EVERY)
        };
        if due {
            self.flush(pool);
        }
    }

    /// 모아 둔 항목을 한 번에 쓴다 (시험·종료용). 갱신한 행 수. 실패하면 항목을 유지하고 0
    pub fn flush(&self, pool: &DbPool) -> usize {
        let batch: Vec<((String, ImageId), i64)> = {
            let mut s = self.lock();
            if s.flushing || s.pending.is_empty() {
                s.last_flush = Instant::now();
                return 0;
            }
            s.flushing = true;
            s.pending.drain().collect()
        };
        let to_write = batch.clone();
        let result = pool.write_until(Priority::Low, Instant::now() + WRITE_WAIT, move |conn| {
            let tx = conn.transaction()?;
            let mut updated = 0;
            for ((plugin_id, image_id), at) in &to_write {
                updated +=
                    mam_db::plugin_images::touch_batch(&tx, plugin_id, image_id.as_str(), *at)?;
            }
            tx.commit()?;
            Ok(updated)
        });
        let mut s = self.lock();
        s.flushing = false;
        s.last_flush = Instant::now();
        match result {
            Ok(n) => {
                s.failed_at = None;
                n
            }
            Err(_) => {
                s.failed_at = Some(Instant::now());
                for (key, at) in batch {
                    if s.pending.len() < MAX_PENDING || s.pending.contains_key(&key) {
                        let slot = s.pending.entry(key).or_insert(at);
                        *slot = (*slot).max(at);
                    }
                }
                0
            }
        }
    }

    /// 아직 쓰지 않은 항목 수 (진단·시험용)
    pub fn pending(&self) -> usize {
        self.lock().pending.len()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, TouchState> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }
}
