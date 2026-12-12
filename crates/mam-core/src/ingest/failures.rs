//! 작업 요약의 실패 집계 — `scanErrors`(상태 표시줄)와 `retryable`(팝오버 실패 열·재시도 버튼).
//!
//! `retryable[kind]` = `jobs_retry_failed(kind)` 가 되돌릴 자산 수. 처리(메타·썸네일·해시) 실패는 작업이 아니라 도메인 상태
//! (`asset_derivatives`·`media_assets.hash_state`)에 남기 때문에 `jobs` 의 failed 만으로는 보이지 않는다.
//! 모든 질의는 실패 행만 담은 부분 인덱스로 실패 수에 비례해 읽는다. 진행률 이벤트가 4Hz 로 나가도 묶음은 TTL 로 캐시한다.

use super::{Ingest, lock};
use crate::ai_jobs::FAILED_SQL;
use crate::scan::{IngestError, OPEN_COUNT_SQL};

/// 집계 캐시 수명 (자산 수 집계와 같다)
const TTL_MS: i64 = 2_000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct FailureCounts {
    pub scan_errors: i64,
    pub meta: u64,
    pub thumb: u64,
    pub hash: u64,
    pub ai: u64,
    pub index: u64,
}

/// 파생물 한 종류의 실패 자산 수 (파생물 실패 ∪ `jobs` 실패, 자산 중복 제거). `kind` 는 정적 문자열이다.
fn deriv_sql(kind: &str) -> String {
    format!(
        "SELECT COUNT(*) FROM (
           SELECT asset_id FROM asset_derivatives WHERE kind = '{kind}' AND state = 'failed'
           UNION SELECT asset_id FROM jobs WHERE kind = '{kind}' AND status = 'failed')"
    )
}

const HASH_SQL: &str = "SELECT COUNT(*) FROM (
       SELECT asset_id FROM media_assets WHERE hash_state = 'failed'
       UNION SELECT asset_id FROM jobs WHERE kind = 'hash' AND status = 'failed')";

fn ai_sql() -> String {
    format!(
        "SELECT COUNT(*) FROM (
           {FAILED_SQL}
           UNION SELECT asset_id FROM jobs WHERE kind = 'ai' AND status = 'failed' AND asset_id IS NOT NULL)"
    )
}

const INDEX_SQL: &str =
    "SELECT COUNT(DISTINCT asset_id) FROM search_outbox WHERE status = 'failed'";

/// 집계 질의 전체 (이름, SQL) — `EXPLAIN QUERY PLAN` 시험이 같은 문장을 쓴다.
pub fn failure_queries() -> Vec<(&'static str, String)> {
    vec![
        ("scanErrors", OPEN_COUNT_SQL.to_string()),
        ("meta", deriv_sql("meta")),
        ("thumb", deriv_sql("thumb")),
        ("hash", HASH_SQL.to_string()),
        ("ai", ai_sql()),
        ("index", INDEX_SQL.to_string()),
    ]
}

impl Ingest {
    /// 다음 요약이 실패 집계를 다시 읽게 한다 (수동 재시도·색인 부활·색인 배치 실패 뒤).
    pub fn invalidate_failure_counts(&self) {
        *lock(&self.failures) = None;
    }

    /// 실패 집계 — **2 초 TTL 만으로** 갱신한다 (작업 완료마다 오르는 상태 번호로는 무효화하지 않는다: 처리 중 4Hz 로 6개 질의가 돌지 않게,
    /// 최대 0.5Hz). 재시도·색인 실패 수 변경은 [`Self::invalidate_failure_counts`] 로 다음 읽기를 즉시 갱신한다. 시계는 주입 시계다.
    pub(super) fn failure_counts(&self) -> Result<FailureCounts, IngestError> {
        let mut cache = lock(&self.failures);
        let now = self.env.clock.now_ms();
        if let Some((at, f)) = *cache
            && (0..TTL_MS).contains(&(now - at))
        {
            return Ok(f);
        }
        let f = self.env.pool.read(|c| {
            let n = |sql: &str| -> rusqlite::Result<u64> {
                c.query_row(sql, [], |r| r.get::<_, i64>(0))
                    .map(|v| u64::try_from(v).unwrap_or(0))
            };
            Ok((|| -> rusqlite::Result<FailureCounts> {
                Ok(FailureCounts {
                    scan_errors: c.query_row(OPEN_COUNT_SQL, [], |r| r.get(0))?,
                    meta: n(&deriv_sql("meta"))?,
                    thumb: n(&deriv_sql("thumb"))?,
                    hash: n(HASH_SQL)?,
                    ai: n(&ai_sql())?,
                    index: n(INDEX_SQL)?,
                })
            })())
        })??;
        *cache = Some((now, f));
        Ok(f)
    }
}
