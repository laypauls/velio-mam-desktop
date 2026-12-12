//! Outbox 유지보수 — 실패 이벤트 부활과 `done` 행 정리 (SQL + 실행 주기 판정만, 스레드는 호출자).
//!
//! - [`revive_failed`]: 색인 워커가 배치 단위로 실패를 기록해(문서 1건의 일시 오류가 배치 전체의 `attempts` 를 올린다)
//!   디스크·잠금 같은 일시 오류 한 번에 수백 건이 `failed` 로 굳는다. 시작 시·주기·수동으로 `pending` 으로 되돌린다.
//!   워커는 이벤트 payload 가 아니라 **읽는 시점의 SQLite 자산 상태**를 색인하고 `index_progress` 는 `MAX` 로만 오르므로
//!   되살려도 revision 이 역전하지 않는다 — "이미 반영된 revision 은 done 으로 접는다" 는 중복 작업을 줄일 뿐 안전 조건이 아니다.
//! - [`purge_window`]: 처리된 `done` 행이 영구 누적하지 않게 지운다. 다만 **플러그인 변경 피드가 이 표를 `event_id` 구간으로 읽는다**
//!   (커서 = `plugin_feed_cursor:<id>`, 비활성 플러그인 커서는 멈춘 채 남는다) 그리고 `MAX(event_id)` 를 변경 세대 상수로 쓰는 곳이 있다.
//!   그래서 모든 피드 커서의 최솟값 이하만, 최대 `event_id` 행은 남기고 지운다.

use mam_db::plugin_settings::{FeedFloor, min_feed_cursor};
use rusqlite::{Connection, OptionalExtension, params};

use super::{FULLTEXT_INDEX, Result};

/// 실패 이벤트 부활 주기 (고정 — 설정화하지 않는다)
pub const REVIVE_EVERY_MS: i64 = 3_600_000;
/// 정리 실행 주기 (유휴일 때만, 고정)
pub const PURGE_EVERY_MS: i64 = 24 * 3_600_000;
/// `done` 행 보관 기간 (고정). `search_outbox` 에는 처리 완료 시각 열이 없어 생성 시각 기준이다 (done 은 이미 반영됐다)
pub const DONE_KEEP_MS: i64 = 7 * 24 * 3_600_000;
/// 한 번의 쓰기(창)에서 훑는 `event_id` 폭 — 창마다 별도 쓰기라 사용자 편집(`High`)이 사이에 끼어든다
pub const PURGE_WINDOW: i64 = 5_000;

/// 실패 이벤트가 있는가 (부분 탐침 — 없으면 UPDATE 를 생략한다). `idx_search_outbox_pending (status=?)`
pub const HAS_FAILED_SQL: &str =
    "SELECT EXISTS (SELECT 1 FROM search_outbox WHERE status = 'failed')";
/// ① 이미 반영된 revision 은 done 으로 접는다
pub const FOLD_APPLIED_SQL: &str = "UPDATE search_outbox SET status = 'done'
     WHERE status = 'failed'
       AND revision <= COALESCE((SELECT applied_revision FROM index_progress
                                  WHERE index_name = ?1 AND asset_id = search_outbox.asset_id), 0)";
/// ② 나머지는 대기로 (`last_error` 는 진단용으로 남긴다 — 다음 실패 때 덮어쓴다)
pub const REVIVE_SQL: &str =
    "UPDATE search_outbox SET status = 'pending', attempts = 0 WHERE status = 'failed'";
/// 정리 창. `NOT INDEXED` 로 `INTEGER PRIMARY KEY` 범위 탐색을 고정한다 — 창마다 O(창 크기), 표 크기와 무관
pub const PURGE_SQL: &str = "DELETE FROM search_outbox NOT INDEXED
     WHERE event_id > ?1 AND event_id <= ?2 AND status = 'done' AND created_at < ?3";

/// 부활 결과 — `folded` 는 이미 반영돼 done 으로 접힌 행, `revived` 는 대기로 바뀐 행
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReviveReport {
    pub folded: u64,
    pub revived: u64,
}

impl ReviveReport {
    /// 실패 행 수가 달라졌는가 (둘 중 하나라도 있으면 `retryable.index` 가 바뀐다)
    pub fn changed(&self) -> bool {
        self.folded + self.revived > 0
    }
}

/// `failed` 이벤트를 `pending` 으로 되살린다. 반환: 대기로 바뀐 행 수(= 워커가 다시 처리할 이벤트). 멱등 — 두 번째 호출은 0.
pub fn revive_failed(conn: &Connection) -> Result<u64> {
    Ok(revive_failed_report(conn)?.revived)
}

/// [`revive_failed`] 이되 접힌 행 수도 돌려준다. 한 트랜잭션이어야 하므로 호출자는 단일 쓰기 스레드(`pool.write`)에서 부른다.
pub fn revive_failed_report(conn: &Connection) -> Result<ReviveReport> {
    let has: i64 = conn.query_row(HAS_FAILED_SQL, [], |r| r.get(0))?;
    if has == 0 {
        return Ok(ReviveReport::default());
    }
    let tx = conn.unchecked_transaction()?;
    let folded = tx.execute(FOLD_APPLIED_SQL, params![FULLTEXT_INDEX])? as u64;
    let revived = tx.execute(REVIVE_SQL, [])? as u64;
    tx.commit()?;
    Ok(ReviveReport { folded, revived })
}

/// 정리 진행 위치 (창 사이에 호출자가 보관한다)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PurgeState {
    /// 마지막으로 훑은 `event_id` — `None` 이면 아직 시작하지 않았다 (`MIN(event_id) - 1` 에서 시작)
    after: Option<i64>,
}

/// 창 1개의 결과
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PurgeStep {
    pub deleted: u64,
    /// 더 지울 구간이 없다 (경계에 닿았거나 젊은 구간에 도달했다)
    pub done: bool,
}

const FINISHED: PurgeStep = PurgeStep {
    deleted: 0,
    done: true,
};

/// 정리 창 1개. 매 창마다 피드 커서·최대 `event_id` 를 다시 읽는다 (창 사이에 피드가 커서를 올려도 안전 쪽으로만 움직인다).
///
/// 지우는 조건(모두): `status = 'done'` · `created_at < now - 보관 기간` · `event_id <=` 모든 플러그인 피드 커서의 최솟값 ·
/// `event_id <` 최대 `event_id`. 커서가 숫자가 아니면 아무것도 지우지 않는다.
pub fn purge_window(conn: &Connection, now_ms: i64, state: &mut PurgeState) -> Result<PurgeStep> {
    let max_id: Option<i64> =
        conn.query_row("SELECT MAX(event_id) FROM search_outbox", [], |r| r.get(0))?;
    let Some(max_id) = max_id else {
        return Ok(FINISHED);
    };
    let mut bound = max_id - 1;
    match min_feed_cursor(conn)? {
        FeedFloor::Corrupt => return Ok(FINISHED),
        FeedFloor::At(c) => bound = bound.min(c),
        FeedFloor::NoCursor => {}
    }
    let after = match state.after {
        Some(a) => a,
        None => {
            let min_id: i64 =
                conn.query_row("SELECT MIN(event_id) FROM search_outbox", [], |r| r.get(0))?;
            min_id - 1
        }
    };
    if after >= bound {
        return Ok(FINISHED);
    }
    let hi = after.saturating_add(PURGE_WINDOW).min(bound);
    let cutoff = now_ms.saturating_sub(DONE_KEEP_MS);
    let deleted = conn.execute(PURGE_SQL, params![after, hi, cutoff])? as u64;
    state.after = Some(hi);
    // 창 직후 첫 행이 젊으면 그 뒤도 젊다 (생성 순서) — 더 훑지 않는다
    let next_created: Option<i64> = conn
        .query_row(
            "SELECT created_at FROM search_outbox WHERE event_id > ?1 ORDER BY event_id LIMIT 1",
            [hi],
            |r| r.get(0),
        )
        .optional()?;
    let done = hi >= bound || next_created.is_none_or(|c| c >= cutoff);
    Ok(PurgeStep { deleted, done })
}

/// 모든 창을 한 연결에서 끝까지 돈다 (시험·일회성 용도 — 앱 워커는 창마다 쓰기를 따로 보낸다). 지운 행 수.
pub fn purge_done(conn: &Connection, now_ms: i64) -> Result<u64> {
    let mut state = PurgeState::default();
    let mut total = 0;
    loop {
        let step = purge_window(conn, now_ms, &mut state)?;
        total += step.deleted;
        if step.done {
            return Ok(total);
        }
    }
}

/// 유지보수 실행 시각 판정 — 시계는 호출자가 넘긴다 (시험에서 고정 시계). 처음에는 둘 다 "지금 실행해야 함".
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Schedule {
    next_revive_at: i64,
    next_purge_at: i64,
}

impl Schedule {
    pub fn revive_due(&self, now_ms: i64) -> bool {
        now_ms >= self.next_revive_at
    }

    pub fn revived(&mut self, now_ms: i64) {
        self.next_revive_at = now_ms.saturating_add(REVIVE_EVERY_MS);
    }

    pub fn purge_due(&self, now_ms: i64) -> bool {
        now_ms >= self.next_purge_at
    }

    pub fn purged(&mut self, now_ms: i64) {
        self.next_purge_at = now_ms.saturating_add(PURGE_EVERY_MS);
    }
}
