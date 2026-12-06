//! ③④ 조회 — 기한이 된 `queued` 요청 1건을 임대해 처리한다. 순서: 일시정지·오프라인·전역 정지 확인 → 토큰 → 임대 →
//! **게이트 재확인 → 그룹 판정 재확인(둘 다 HTTP 호출 전)** → 요청 → 결과 쓰기 직전 동의 재확인(철회와 같은 쓰기 스레드에서 직렬) → 캐시·요청 삭제.
//! 포스터(kind `poster`)는 이미지 파이프라인(`PluginImageStore::fetch_and_store`)을 거친다.

use mam_db::tmdb::requests::{
    DeferReason, LastError, RequestRow, claim_due, due_requests, request_defer, request_delete,
    request_retry,
};
use std::time::Duration;

use super::WorkerCore;
use super::execute::Failure;
use crate::plugin_files::images::ImageError;
use crate::tmdb::auth::Auth;
use crate::tmdb::error::{ConfigKind, TmdbError, UnavailableKind};
use crate::tmdb::reqspec;

const WRITE_WAIT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchOutcome {
    /// 처리할 요청 없음
    Idle,
    /// 일시정지 중
    Paused,
    /// 오프라인 대기·전역 정지(429)·속도 제한 — 이만큼 뒤에 다시
    Throttled(Duration),
    /// 요청 1건을 처리했다 (`http` = TMDB 또는 이미지 서버를 실제로 불렀는가)
    Handled { http: bool },
}

fn ms(v: i64) -> Duration {
    Duration::from_millis(u64::try_from(v.max(0)).unwrap_or(0))
}

impl WorkerCore {
    pub fn fetch_one(&self) -> FetchOutcome {
        if self.is_paused() {
            return FetchOutcome::Paused;
        }
        let now = self.now();
        let until = self.st().offline_until;
        if until > now {
            return FetchOutcome::Throttled(ms(until - now));
        }
        if let Some(until) = self.s.limiter.paused_until() {
            return FetchOutcome::Throttled(ms(until - now));
        }
        // 일이 없을 때 쓰기 스레드를 두드리지 않는다 — 읽기 연결로 먼저 확인한다
        let any_due = self
            .s
            .pool
            .read(|c| Ok(!due_requests(c, now, 1)?.is_empty()))
            .unwrap_or(false);
        if !any_due {
            return FetchOutcome::Idle;
        }
        if let Err(wait) = self.s.limiter.try_acquire() {
            return FetchOutcome::Throttled(wait);
        }
        let lease = self.t.lease_ms;
        let claimed = self.write_low(WRITE_WAIT, move |conn| Ok(claim_due(conn, now, 1, lease)?));
        let Some(row) = claimed.ok().and_then(|mut v| v.pop()) else {
            self.s.limiter.refund();
            return FetchOutcome::Idle;
        };
        let http = self.process(&row);
        if !http {
            self.s.limiter.refund();
        }
        FetchOutcome::Handled { http }
    }

    /// 요청 하나 — HTTP 를 불렀으면 `true`
    fn process(&self, row: &RequestRow) -> bool {
        let Some(plugin_id) = self.plugin_names().remove(&row.plugin_ref) else {
            self.delete_request(row);
            return false;
        };
        let Some(params) = reqspec::parse(&row.params) else {
            self.delete_request(row); // 해석할 수 없는 요청 — 다시 시도해도 같다
            return false;
        };
        let auth = match self.s.gate.state(&plugin_id, &*self.s.grants).into_block() {
            Err(auth) => auth,
            Ok(_) => {
                self.defer(row, DeferReason::Gate, self.t.gate_retry_ms);
                return false;
            }
        };
        if !self.eligible(&plugin_id, row.plugin_ref, &row.request_key, &params) {
            self.defer(row, DeferReason::Scope, self.t.scope_retry_ms);
            return false;
        }
        match self.execute(&plugin_id, row, &params, &auth) {
            Ok(Some(p)) => {
                self.st().offline_streak = 0;
                self.commit(&plugin_id, row, &params, p);
            }
            Ok(None) => self.delete_request(row),
            Err(f) => self.fail(row, &auth, &plugin_id, f),
        }
        true
    }

    fn delete_request(&self, row: &RequestRow) {
        let (pr, key) = (row.plugin_ref, row.request_key.clone());
        let _ = self.write_low(WRITE_WAIT, move |conn| Ok(request_delete(conn, pr, &key)?));
    }

    fn defer(&self, row: &RequestRow, reason: DeferReason, after_ms: i64) {
        let (pr, key, now) = (row.plugin_ref, row.request_key.clone(), self.now());
        let _ = self.write_low(WRITE_WAIT, move |conn| {
            Ok(request_defer(conn, pr, &key, reason, now + after_ms, now)?)
        });
    }

    /// 실패 처리 표 (명세 §5.6) — 오프라인·429·설정 오류는 시도 횟수를 올리지 않고, 일시 오류는 올리며 5회째 `failed`
    fn fail(&self, row: &RequestRow, auth: &Auth, plugin_id: &str, f: Failure) {
        let now = self.now();
        let (next_at, err, count) = match f {
            Failure::Tmdb(TmdbError::Config(kind)) => {
                if kind == ConfigKind::Rejected {
                    self.s.gate.mark_rejected(plugin_id, auth);
                }
                self.defer(row, DeferReason::Gate, self.t.gate_retry_ms);
                return;
            }
            Failure::Image(ImageError::NotInstalled | ImageError::UnsafePath) => {
                self.defer(row, DeferReason::Gate, self.t.gate_retry_ms);
                return;
            }
            Failure::Tmdb(TmdbError::Unavailable(UnavailableKind::Offline))
            | Failure::Image(ImageError::Offline) => {
                let delay = {
                    let mut st = self.st();
                    st.offline_streak = st.offline_streak.saturating_add(1);
                    let shift = st.offline_streak.saturating_sub(1).min(16);
                    let d = (self.t.offline_base_ms << shift).min(self.t.offline_max_ms);
                    st.offline_until = now + d;
                    d
                };
                (now + delay, LastError::Offline, false)
            }
            Failure::Tmdb(TmdbError::Unavailable(UnavailableKind::RateLimited { retry_after })) => {
                let until = now + i64::try_from(retry_after.as_millis()).unwrap_or(i64::MAX / 2);
                self.s.limiter.pause_until(until);
                (until, LastError::RateLimited, false)
            }
            Failure::Tmdb(e) => {
                let last = match e {
                    TmdbError::Unavailable(UnavailableKind::Timeout) => LastError::Timeout,
                    TmdbError::Unavailable(UnavailableKind::Server(_)) => LastError::Server,
                    _ => LastError::InvalidResponse,
                };
                (self.backoff(row, now), last, true)
            }
            Failure::Image(_) => (self.backoff(row, now), LastError::Image, true),
        };
        let (pr, key) = (row.plugin_ref, row.request_key.clone());
        let _ = self.write_low(WRITE_WAIT, move |conn| {
            Ok(request_retry(conn, pr, &key, next_at, err, count, now)?)
        });
    }

    /// 다음 시도 = now + min(30초 × 2^(새 시도 횟수), 1시간)
    fn backoff(&self, row: &RequestRow, now: i64) -> i64 {
        let attempts = u32::try_from(row.attempts + 1).unwrap_or(30).min(30);
        now + (self.t.retry_base_ms << attempts).min(self.t.retry_max_ms)
    }
}
