//! 작업 id 로 touch (`touch_tasks`) — 캐시가 도착한 요청 키를 기다리던 노드 작업을 다시 대기시킨다 (명세 §3.2 "캐시 도착").

use rusqlite::{Connection, params};

use super::sql::TOUCH_TASK_SQL;

/// `task_ids` 의 작업을 touch 한다 (`target_revision += 1`·`pending`, 우선순위는 대기 중이면 더 급한 쪽). 실제로 갱신한 행 수.
/// 이미 지워진 작업 id 는 건너뛴다(노드 소멸·제거). 같은 id 를 다시 불러도 안전하다 — revision 만 한 번 더 오르고 디스패처는 멱등이다.
/// 호출자가 트랜잭션을 쥐고 있으면 `&Transaction` 을 그대로 넘긴다(`Deref`)
pub fn touch_tasks(
    conn: &Connection,
    task_ids: &[i64],
    priority: i64,
    now: i64,
) -> rusqlite::Result<usize> {
    let mut stmt = conn.prepare_cached(TOUCH_TASK_SQL)?;
    let mut touched = 0;
    for id in task_ids {
        touched += stmt.execute(params![id, priority, now])?;
    }
    Ok(touched)
}
