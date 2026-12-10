//! ① flush — `MissBuffer` 를 한 `Low` 트랜잭션(마감 3초)으로 요청·대기 자산에 기록한다.
//! 대기자는 자산(`tmdb_waiters`)과 보강 노드 작업(`tmdb_node_waiters`) 두 종류다.
//! 새 요청은 `deferred`(reason `settle`, 20초 뒤)로 들어가 승격 패스가 게이트·그룹 판정을 거쳐 `queued` 로 올린다.

use std::collections::HashMap;
use std::time::Duration;

use mam_db::plugin_registry;
use mam_db::tmdb::node_waiters::node_waiter_add;
use mam_db::tmdb::requests::{
    DeferReason, NewRequest, ReqKind, ReqState, request_counts, request_insert,
};
use mam_db::tmdb::waiters::waiter_insert;

use super::WorkerCore;
use crate::tmdb::miss::MissEntry;
use crate::tmdb::store;

const FLUSH_DEADLINE: Duration = Duration::from_secs(3);

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FlushReport {
    /// 새로 들어간 요청 행
    pub requests: usize,
    /// 기록한 대기 자산(새 행)
    pub waiters: usize,
    /// 기록한 대기 노드 작업(새 행)
    pub node_waiters: usize,
    /// deferred 상한 때문에 버린 새 요청
    pub dropped_cap: usize,
}

impl WorkerCore {
    pub fn flush(&self) -> FlushReport {
        let entries = self.s.miss.drain();
        if entries.is_empty() {
            return FlushReport::default();
        }
        let now = self.now();
        let cap = self.t.deferred_cap;
        let settle = crate::tmdb::reqspec::SETTLE_MS;
        let backup = entries.clone();
        let res = self.write_low(FLUSH_DEADLINE, move |conn| {
            let tx = conn.transaction()?;
            let mut report = FlushReport::default();
            let mut counts: HashMap<i64, i64> = HashMap::new();
            let mut ready: Vec<(i64, String)> = Vec::new();
            for e in &entries {
                let Ok(pr) = plugin_registry::ensure(&tx, &e.plugin_id) else {
                    continue;
                };
                record(
                    &tx,
                    pr,
                    e,
                    now,
                    settle,
                    cap,
                    &mut counts,
                    &mut report,
                    &mut ready,
                )?;
            }
            tx.commit()?;
            Ok((report, ready))
        });
        match res {
            Ok((report, ready)) => {
                if !ready.is_empty() {
                    let mut st = self.st();
                    for k in ready {
                        st.consume.entry(k).or_insert(now);
                    }
                }
                report
            }
            Err(_) => {
                tracing::warn!("tmdb flush failed; entries kept for the next pass");
                self.s.miss.restore(backup);
                FlushReport::default()
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn record(
    tx: &rusqlite::Connection,
    pr: i64,
    e: &MissEntry,
    now: i64,
    settle: i64,
    cap: i64,
    counts: &mut HashMap<i64, i64>,
    report: &mut FlushReport,
    ready: &mut Vec<(i64, String)>,
) -> rusqlite::Result<()> {
    // 이미 신선한 캐시가 있으면 요청은 필요 없다 (대기 자산은 소비 대상)
    let fresh =
        e.kind != ReqKind::Poster && store::read(tx, pr, &e.key, now)?.is_some_and(|h| !h.stale);
    if fresh {
        ready.push((pr, e.key.clone()));
    } else {
        let deferred = match counts.get(&pr) {
            Some(n) => *n,
            None => request_counts(tx, pr)?.deferred,
        };
        if deferred >= cap {
            report.dropped_cap += 1;
            return Ok(());
        }
        let inserted = request_insert(
            tx,
            pr,
            &NewRequest {
                request_key: &e.key,
                kind: e.kind,
                params: &e.params,
                state: ReqState::Deferred,
                reason: Some(DeferReason::Settle),
                priority: e.priority,
                next_at: now + settle,
            },
            now,
        )?;
        counts.insert(pr, deferred + inserted as i64);
        report.requests += inserted;
    }
    for a in &e.assets {
        // 자산이 그 사이 지워졌다면(FK) 그 한 행만 건너뛴다 — 문장 단위로 되돌려지므로 트랜잭션은 계속된다
        report.waiters += waiter_insert(tx, pr, &e.key, *a, now).unwrap_or(0);
    }
    for t in &e.tasks {
        // 노드 작업이 그 사이 지워졌다면(FK) 마찬가지로 그 한 행만 건너뛴다
        report.node_waiters += node_waiter_add(tx, pr, &e.key, *t, now).unwrap_or(0);
    }
    Ok(())
}
