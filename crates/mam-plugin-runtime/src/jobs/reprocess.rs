//! 패키지 변경 뒤 재처리 — 설치 트랜잭션이 쓴 `plugin_reprocess:<id>` 표지를 피드 틱마다 한 배치씩 진행한다.
//!
//! 한 배치 = 한 `Low` 쓰기 트랜잭션: 끝난 작업(`done`·`failed`)을 `pending` 으로 되돌리고(`mam_db::plugin_reprocess::step`),
//! 그 자산의 `jobs` 행을 [`REPROCESS_PRIORITY`](형제 재처리와 같은 80 — 피드·전체 실행의 70 보다 뒤)로 올리고, 진행 위치를
//! 표지에 갱신한다. 앱이 어디서 멈춰도 표지가 DB 에 남아 다음 시작의 피드가 이어 간다.
//!
//! 꺼진 플러그인은 `auto_providers` 에 없어 이 경로에 오지 않는다(켜면 다시 이어진다). 대기 작업이 `pending_cap` 이상이거나
//! 스캔 계열이 바쁘거나 플러그인 작업이 일시정지면 피드 틱과 같은 이유로 쉰다(백프레셔).

use mam_db::plugin_reprocess::step;
use mam_db::plugin_settings::{REPROCESS, get};
use mam_db::plugin_struct::SIBLING_PRIORITY;
use mam_db::plugin_tasks::{enqueue_jobs_tx, pending_count};

use super::core::{Core, JobsTuning};

/// 재처리로 올리는 `jobs` 행의 우선순위 — 새 변경(피드 70)보다 뒤. 값은 형제 재처리와 같다
pub const REPROCESS_PRIORITY: i64 = SIBLING_PRIORITY;

/// 플러그인 하나의 재처리를 한 배치 진행한다. 배치가 더 남았으면 `true`
pub(super) fn run(core: &Core, t: &JobsTuning, plugin: &str) -> bool {
    let view = core.read(|c| {
        Ok((
            get(c, REPROCESS, plugin)?.is_some(),
            pending_count(c, plugin)?,
        ))
    });
    match view {
        Ok((true, pending)) if pending < t.pending_cap => {}
        Ok(_) => return false,
        Err(e) => return warn(plugin, &e),
    }
    let (id, limit) = (plugin.to_owned(), t.reprocess_batch);
    let done = core.write_installed(plugin, move |tx, now| {
        let Some(s) = step(tx, &id, limit, now)? else {
            return Ok(None);
        };
        enqueue_jobs_tx(tx, &s.assets, REPROCESS_PRIORITY, now)?;
        Ok(Some((s.assets.len(), s.done)))
    });
    match done {
        Ok(Some(Some((queued, finished)))) => {
            if queued > 0 {
                core.queue.notify();
            }
            if finished {
                tracing::info!(plugin, "plugin reprocess finished");
            }
            !finished
        }
        Ok(_) => false,
        Err(e) => warn(plugin, &e),
    }
}

fn warn(plugin: &str, e: &dyn std::fmt::Display) -> bool {
    tracing::warn!(plugin, error = %e, "plugin reprocess step failed");
    false
}
