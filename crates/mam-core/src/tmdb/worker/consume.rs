//! ⑤ 대기 자산 소비 — 결과가 들어온 키의 대기 자산을 정착 지연(20초) 뒤 재대기시킨다 (`AssetRequeue`).
//! 보강 노드 작업(`tmdb_node_waiters`)도 같은 정착 지연 뒤 `NodeRequeue` 로 재대기시킨다.
//! `Backpressure` 면 30초 뒤 다시, 더 어린 대기 자산은 그 시각에 다시 본다. 일시정지 중에는 하지 않는다.

use std::time::Duration;

use mam_db::tmdb::node_waiters::{node_waiters_delete, node_waiters_of, node_waiters_ready_boot};
use mam_db::tmdb::waiters::{waiters_delete, waiters_of, waiters_ready_boot};

use super::{RequeueError, WorkerCore};

const READ_LIMIT: usize = 1_000;
const WRITE_WAIT: Duration = Duration::from_secs(5);

impl WorkerCore {
    /// 시작 시 한 번 — 캐시가 이미 채워졌는데 남아 있는 대기 자산(재시작으로 예약이 사라진 것)을 소비 대상으로 올린다
    pub fn sweep_boot(&self) -> usize {
        let now = self.now();
        let before = now - self.t.waiter_settle_ms;
        let ready = self
            .s
            .pool
            .read(|c| Ok(waiters_ready_boot(c, before, READ_LIMIT * 10)?))
            .unwrap_or_default();
        let nodes = self
            .s
            .pool
            .read(|c| Ok(node_waiters_ready_boot(c, before, READ_LIMIT * 10)?))
            .unwrap_or_default();
        let mut st = self.st();
        for w in &ready {
            st.consume
                .entry((w.plugin_ref, w.request_key.clone()))
                .or_insert(now);
        }
        for (pr, key) in &nodes {
            st.consume.entry((*pr, key.clone())).or_insert(now);
        }
        ready.len()
    }

    /// 소비 시각이 된 키마다 재대기. 재대기한 자산 수
    pub fn consume_waiters(&self) -> usize {
        if self.is_paused() {
            return 0;
        }
        let now = self.now();
        let due: Vec<(i64, String)> = {
            let st = self.st();
            st.consume
                .iter()
                .filter(|(_, at)| **at <= now)
                .map(|(k, _)| k.clone())
                .collect()
        };
        if due.is_empty() {
            return 0;
        }
        let names = self.plugin_names();
        let mut total = 0;
        for (pr, key) in due {
            let next = self.consume_key(&names, pr, &key, now, &mut total);
            let mut st = self.st();
            match next {
                Some(at) => {
                    st.consume.insert((pr, key), at);
                }
                None => {
                    st.consume.remove(&(pr, key));
                }
            }
        }
        total
    }

    /// 키 하나 — 대기 자산과 대기 노드 작업을 각각 소비하고, 다음에 다시 볼 시각 중 이른 쪽 (`None` = 둘 다 끝)
    fn consume_key(
        &self,
        names: &std::collections::HashMap<i64, String>,
        pr: i64,
        key: &str,
        now: i64,
        total: &mut usize,
    ) -> Option<i64> {
        let plugin_id = names.get(&pr)?;
        let assets = self.consume_assets(plugin_id, pr, key, now, total);
        let nodes = self.consume_nodes(pr, key, now, total);
        match (assets, nodes) {
            (Some(a), Some(n)) => Some(a.min(n)),
            (a, n) => a.or(n),
        }
    }

    /// 대기 노드 작업 — 정착 지연(20초)이 지난 작업을 `NodeRequeue` 로 다시 대기시킨 뒤 지운다 (자산과 같은 규칙).
    /// 재대기에 실패하면 대기자를 남기고 `waiter_backpressure_ms` 뒤 다시 본다
    fn consume_nodes(&self, pr: i64, key: &str, now: i64, total: &mut usize) -> Option<i64> {
        let k = key.to_owned();
        let waiters = self
            .s
            .pool
            .read(|c| Ok(node_waiters_of(c, pr, &k, READ_LIMIT)?))
            .ok()?;
        if waiters.is_empty() {
            return None;
        }
        let cutoff = now - self.t.waiter_settle_ms;
        let ready: Vec<i64> = waiters
            .iter()
            .filter(|w| w.created_at <= cutoff)
            .map(|w| w.task_id)
            .collect();
        let youngest_wait = waiters
            .iter()
            .filter(|w| w.created_at > cutoff)
            .map(|w| w.created_at + self.t.waiter_settle_ms)
            .min();
        if ready.is_empty() {
            return youngest_wait;
        }
        match self.node_requeue.requeue_tasks(&ready) {
            Ok(_) => {
                *total += ready.len();
                let (k2, ids) = (key.to_owned(), ready.clone());
                let _ = self.write_low(WRITE_WAIT, move |conn| {
                    Ok(node_waiters_delete(conn, pr, &k2, &ids)?)
                });
                if waiters.len() >= READ_LIMIT {
                    Some(now)
                } else {
                    youngest_wait
                }
            }
            Err(RequeueError::Backpressure | RequeueError::Failed) => {
                Some(now + self.t.waiter_backpressure_ms)
            }
        }
    }

    /// 대기 자산 (원래 `consume_key` 본문)
    fn consume_assets(
        &self,
        plugin_id: &str,
        pr: i64,
        key: &str,
        now: i64,
        total: &mut usize,
    ) -> Option<i64> {
        let k = key.to_owned();
        let waiters = self
            .s
            .pool
            .read(|c| Ok(waiters_of(c, pr, &k, READ_LIMIT)?))
            .ok()?;
        if waiters.is_empty() {
            return None;
        }
        let cutoff = now - self.t.waiter_settle_ms;
        let ready: Vec<i64> = waiters
            .iter()
            .filter(|w| w.created_at <= cutoff)
            .map(|w| w.asset_id)
            .collect();
        let youngest_wait = waiters
            .iter()
            .filter(|w| w.created_at > cutoff)
            .map(|w| w.created_at + self.t.waiter_settle_ms)
            .min();
        if ready.is_empty() {
            return youngest_wait;
        }
        match self.requeue.requeue(plugin_id, &ready) {
            Ok(_) => {
                *total += ready.len();
                let (k2, ids) = (key.to_owned(), ready.clone());
                let _ = self.write_low(WRITE_WAIT, move |conn| {
                    Ok(waiters_delete(conn, pr, &k2, &ids)?)
                });
                if waiters.len() >= READ_LIMIT {
                    Some(now) // 남은 대기 자산이 더 있을 수 있다
                } else {
                    youngest_wait
                }
            }
            Err(RequeueError::Backpressure | RequeueError::Failed) => {
                Some(now + self.t.waiter_backpressure_ms)
            }
        }
    }
}
