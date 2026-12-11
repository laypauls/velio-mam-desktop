//! 자산 단위 재대기 — TMDB 가 결과를 받았거나 사용자가 연결 고정을 풀었을 때, 그 자산의 **끝난** 구성 작업을 다시 대기시킨다.
//!
//! 형제 재처리와 같은 SQL(`requeue_done`)을 쓴다: 플러그인의 모든 provider 에서 `done`(오류 없음) 작업만 `pending` 으로 되돌리고
//! (작업 행이 없는 자산은 만들지 않는다), 그 자산의 `jobs` 행을 올린다. 200개씩 나눠 한 쓰기 트랜잭션이며, 대기 작업이
//! `pending_cap` 이상이면 아무것도 쓰지 않고 `Backpressure` 를 돌려준다(호출자가 나중에 다시 시도).

use mam_db::plugin_registry;
use mam_db::plugin_struct::requeue::requeue_done;
use mam_db::plugin_tasks::{enqueue_jobs_tx, pending_count};
use mam_db::{DbError, PoolError};

use super::PluginJobs;

/// 한 트랜잭션에 싣는 자산 수
const CHUNK: usize = 200;

#[derive(Debug, thiserror::Error)]
pub enum RequeueError {
    /// 대기 작업이 상한 이상 — 아무것도 바꾸지 않았다
    #[error("too many pending plugin tasks")]
    Backpressure,
    #[error("plugin not installed")]
    NotInstalled,
    #[error(transparent)]
    Db(#[from] PoolError),
}

impl PluginJobs {
    /// 플러그인의 모든 provider 에서 `assets` 의 `done` 작업을 다시 대기시키고 `jobs` 에 `priority` 로 올린다.
    /// 반환 = 실제로 `pending` 이 된 자산 수 (provider 가 여럿이어도 자산은 한 번만 센다)
    pub fn requeue_assets(
        &self,
        plugin: &str,
        assets: &[i64],
        priority: i64,
    ) -> Result<usize, RequeueError> {
        if assets.is_empty() {
            return Ok(0);
        }
        let cap = self.core.tuning().pending_cap;
        if self.core.read(|c| Ok(pending_count(c, plugin)?))? >= cap {
            return Err(RequeueError::Backpressure);
        }
        let mut total = 0;
        for chunk in assets.chunks(CHUNK) {
            let (id, ids) = (plugin.to_owned(), chunk.to_vec());
            let done = self.core.write_installed(plugin, move |tx, now| {
                let Some(pr) = plugin_registry::lookup(tx, &id)? else {
                    return Ok(0);
                };
                let mut pending: Vec<i64> = Vec::new();
                for (vr, _) in plugin_registry::providers(tx, pr)? {
                    pending.extend(requeue_done(tx, pr, vr, &ids, now)?);
                }
                pending.sort_unstable();
                pending.dedup();
                enqueue_jobs_tx(tx, &pending, priority, now).map_err(DbError::from)?;
                Ok(pending.len())
            })?;
            total += done.ok_or(RequeueError::NotInstalled)?;
        }
        if total > 0 {
            self.core.queue.notify();
        }
        Ok(total)
    }
}
