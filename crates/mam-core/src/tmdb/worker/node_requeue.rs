//! 노드 대기자 재대기 (`NodeRequeue`) — 캐시가 도착한 요청 키를 기다리던 보강 노드 작업(`plugin_enrich_tasks`)을 다시 대기시킨다.
//! 자산 대기자의 [`AssetRequeue`](super::AssetRequeue) 의 노드판. 제품 구현 [`DbNodeRequeue`] 는 작업 id 로 touch 만 한다
//! (런타임 레지스트리가 필요 없다 — 디스패처는 5초마다 대기 작업을 가져간다).

use std::sync::Arc;

use mam_db::enrich_tasks::{priority, touch_tasks};
use mam_db::{DbPool, Priority};

use super::RequeueError;
use crate::SharedClock;

pub trait NodeRequeue: Send + Sync {
    /// 작업을 다시 대기시킨다 (우선순위 `CACHE_ARRIVED`). 성공하면 호출자가 대기자를 지운다. 갱신한 작업 수
    fn requeue_tasks(&self, task_ids: &[i64]) -> Result<usize, RequeueError>;
}

/// 배선 없음 — 아무것도 하지 않는다 (노드 대기자를 만드는 쪽이 없는 구성에서만 쓴다. 대기자는 성공으로 보고 지운다)
#[derive(Debug, Default, Clone, Copy)]
pub struct NoNodeRequeue;

impl NodeRequeue for NoNodeRequeue {
    fn requeue_tasks(&self, _task_ids: &[i64]) -> Result<usize, RequeueError> {
        Ok(0)
    }
}

/// `plugin_enrich_tasks` 를 DB 쓰기 스레드에서 touch 한다
pub struct DbNodeRequeue {
    pool: Arc<DbPool>,
    clock: SharedClock,
}

impl DbNodeRequeue {
    pub fn new(pool: Arc<DbPool>, clock: SharedClock) -> Self {
        Self { pool, clock }
    }
}

impl NodeRequeue for DbNodeRequeue {
    fn requeue_tasks(&self, task_ids: &[i64]) -> Result<usize, RequeueError> {
        let (ids, now) = (task_ids.to_vec(), self.clock.now_ms());
        self.pool
            .write(Priority::Low, move |conn| {
                let tx = conn.transaction()?;
                let n = touch_tasks(&tx, &ids, priority::CACHE_ARRIVED, now)?;
                tx.commit()?;
                Ok(n)
            })
            .map_err(|e| {
                tracing::debug!(error = %e, "tmdb node requeue failed");
                RequeueError::Failed
            })
    }
}
