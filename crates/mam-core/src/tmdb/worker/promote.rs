//! ② 승격 — deferred 요청을 게이트·그룹 판정으로 `queued` 에 올린다 (10초마다 최대 500행).
//! 게이트 닫힘 → reason `gate`(+60초) / 그룹 판정 실패 → reason `scope`(+10분) / 통과 → `queued`.
//! 30일 지난 deferred 행과 그 대기 자산·대기 노드 작업은 삭제한다 (다음 재처리 때 다시 생긴다). 그룹 집계(census)는 부르지 않는다.

use std::collections::HashMap;
use std::time::Duration;

use mam_db::tmdb::requests::{
    DeferReason, RequestRow, deferred_batch, request_defer, request_queue, requests_expire_deferred,
};
use mam_db::tmdb::node_waiters::{node_waiters_delete_key, node_waiters_sample_nodes};
use mam_db::tmdb::waiters::{waiters_delete_key, waiters_of};
use rusqlite::{OptionalExtension, params};

use super::WorkerCore;
use crate::tmdb::reqspec::{self, Params};

const PROMOTE_DEADLINE: Duration = Duration::from_secs(5);
/// 대기 노드 작업의 노드 소유자 id·구성 provider 이름 (`?1` plugin_ref, `?2` provider_ref) — 그룹 판정은 이름으로 한다
const NODE_NAMES_SQL: &str = "SELECT p.plugin_id, v.name FROM plugin_providers v
       JOIN plugins p ON p.plugin_ref = v.plugin_ref
       WHERE v.plugin_ref = ?1 AND v.provider_ref = ?2";

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PromoteReport {
    pub queued: usize,
    pub gate: usize,
    pub scope: usize,
    pub expired: usize,
}

enum Decision {
    Queue,
    Scope,
    Gate,
}

impl WorkerCore {
    /// 요청이 지금 그룹 표시 판정을 통과하는가 — 사용자 IPC 기원은 판정 없음, 노드 기원은 노드 소속 자산(노드 소유자는 `NodeRef.g`,
    /// 없으면 요청 소유자), 검색 미스 기원은 대기 자산(최대 N 표본) **또는 대기 노드 작업이 가리키는 노드(최대 N 표본) 중 하나라도** 적격이면 통과
    pub(crate) fn eligible(
        &self,
        plugin_id: &str,
        plugin_ref: i64,
        key: &str,
        params: &Params,
    ) -> bool {
        if params.is_user() {
            return true;
        }
        if let Some(n) = &params.n {
            return self
                .scope
                .node_eligible(n.owner_or(plugin_id), &n.p, &n.k);
        }
        let (key, sample) = (key.to_owned(), self.t.waiter_sample);
        let k2 = key.clone();
        let waiters = self
            .s
            .pool
            .read(|c| Ok(waiters_of(c, plugin_ref, &key, sample)?))
            .unwrap_or_default();
        if waiters
            .iter()
            .any(|w| self.scope.asset_eligible(plugin_id, w.asset_id))
        {
            return true;
        }
        let nodes = self
            .s
            .pool
            .read(|c| {
                let mut out = Vec::new();
                for w in node_waiters_sample_nodes(c, plugin_ref, &k2, sample)? {
                    if let Some((owner, provider)) = c
                        .prepare_cached(NODE_NAMES_SQL)?
                        .query_row(params![w.node_plugin_ref, w.node_provider_ref], |r| {
                            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                        })
                        .optional()?
                    {
                        out.push((owner, provider, w.key_path));
                    }
                }
                Ok(out)
            })
            .unwrap_or_default();
        nodes
            .iter()
            .any(|(owner, provider, k)| self.scope.node_eligible(owner, provider, k))
    }

    pub fn promote(&self) -> PromoteReport {
        let now = self.now();
        let mut report = PromoteReport {
            expired: self.expire_old_deferred(now),
            ..PromoteReport::default()
        };
        let batch = self
            .s
            .pool
            .read(|c| Ok(deferred_batch(c, now, self.t.promote_batch)?))
            .unwrap_or_default();
        if batch.is_empty() {
            return report;
        }
        let names = self.plugin_names();
        let mut gate_open: HashMap<i64, bool> = HashMap::new();
        let mut decisions: Vec<(&RequestRow, Decision)> = Vec::new();
        self.scope.begin_pass();
        for row in &batch {
            let Some(plugin_id) = names.get(&row.plugin_ref) else {
                continue;
            };
            let open = *gate_open
                .entry(row.plugin_ref)
                .or_insert_with(|| self.s.gate.state(plugin_id, &*self.s.grants).is_open());
            let decision = if !open {
                Decision::Gate
            } else {
                match reqspec::parse(&row.params) {
                    Some(p) if self.eligible(plugin_id, row.plugin_ref, &row.request_key, &p) => {
                        Decision::Queue
                    }
                    _ => Decision::Scope,
                }
            };
            decisions.push((row, decision));
        }
        self.scope.end_pass();
        let (gate_ms, scope_ms) = (self.t.gate_retry_ms, self.t.scope_retry_ms);
        let items: Vec<(i64, String, u8)> = decisions
            .iter()
            .map(|(r, d)| {
                let code = match d {
                    Decision::Queue => 0,
                    Decision::Scope => 1,
                    Decision::Gate => 2,
                };
                (r.plugin_ref, r.request_key.clone(), code)
            })
            .collect();
        let res = self.write_low(PROMOTE_DEADLINE, move |conn| {
            let tx = conn.transaction()?;
            let mut out = PromoteReport::default();
            for (pr, key, code) in &items {
                match code {
                    0 => out.queued += request_queue(&tx, *pr, key, now, now)?,
                    1 => {
                        out.scope +=
                            request_defer(&tx, *pr, key, DeferReason::Scope, now + scope_ms, now)?;
                    }
                    _ => {
                        out.gate +=
                            request_defer(&tx, *pr, key, DeferReason::Gate, now + gate_ms, now)?;
                    }
                }
            }
            tx.commit()?;
            Ok(out)
        });
        match res {
            Ok(o) => {
                report.queued = o.queued;
                report.scope = o.scope;
                report.gate = o.gate;
            }
            Err(_) => tracing::warn!("tmdb promote write failed"),
        }
        report
    }

    /// 30일 지난 deferred 요청과 그 대기 자산을 지운다 (배치 500, 한 패스에 한 배치)
    fn expire_old_deferred(&self, now: i64) -> usize {
        let before = now - self.t.deferred_max_age_ms;
        let res = self.write_low(PROMOTE_DEADLINE, move |conn| {
            let tx = conn.transaction()?;
            let keys = requests_expire_deferred(&tx, before, mam_db::tmdb::BATCH)?;
            for k in &keys {
                waiters_delete_key(&tx, k.plugin_ref, &k.request_key)?;
                node_waiters_delete_key(&tx, k.plugin_ref, &k.request_key)?;
            }
            tx.commit()?;
            Ok(keys.len())
        });
        res.unwrap_or(0)
    }
}
