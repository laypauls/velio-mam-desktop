//! `plugin_enrich_tasks` 질의 문장 — 질의 형태가 계약이다 (`tests/enrich_eqp.rs` 가 EXPLAIN QUERY PLAN 으로 확인). 함수는 `super`(mod.rs).

/// touch — 없으면 `pending` 으로 넣고, 있으면 `target_revision += 1`·`pending`. 새 `target_revision` 을 돌려준다.
/// 우선순위: 대기 중이면 더 높은(작은) 쪽, 끝난(`done`·`failed`) 행은 이번 값(끝난 뒤에는 이전 급한 사유가 남지 않게).
/// `failed` 행도 되살린다(시도 횟수·오류 초기화) — 새 revision 이 왔기 때문이다.
pub const TOUCH_SQL: &str = concat!(
    "INSERT INTO plugin_enrich_tasks
       (plugin_ref, provider_ref, node_plugin_ref, node_provider_ref, key_path, priority, updated_at)
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) ",
    "ON CONFLICT (node_plugin_ref, node_provider_ref, key_path, plugin_ref, provider_ref) DO UPDATE SET
       target_revision = target_revision + 1,
       status = 'pending',
       priority = CASE WHEN status = 'pending' THEN MIN(priority, excluded.priority) ELSE excluded.priority END,
       attempts = 0, last_error = NULL, updated_at = excluded.updated_at
     RETURNING target_revision"
);

/// 작업 id 로 touch — `touch` 와 같은 갱신 규칙이되 행이 없으면 아무것도 하지 않는다 (캐시 도착 → 대기 작업 재대기)
pub const TOUCH_TASK_SQL: &str = "UPDATE plugin_enrich_tasks SET
       target_revision = target_revision + 1,
       status = 'pending',
       priority = CASE WHEN status = 'pending' THEN MIN(priority, ?2) ELSE ?2 END,
       attempts = 0, last_error = NULL, updated_at = ?3
     WHERE task_id = ?1";

/// 전체 touch 한 배치의 범위 — `task_id` 키셋 (`+plugin_ref` 로 `task_id` 범위 탐색을 고정해 정렬 단계를 없앤다)
pub const TOUCH_ALL_PAGE_SQL: &str = "SELECT task_id FROM plugin_enrich_tasks
       WHERE +plugin_ref = ?1 AND task_id > ?2 ORDER BY task_id LIMIT ?3";
/// 전체 touch 한 배치 (`?2`..`?3` = 범위, `?6` = 1 이면 `failed` 도 되살린다)
pub const TOUCH_ALL_SQL: &str = "UPDATE plugin_enrich_tasks SET
       target_revision = target_revision + 1,
       status = 'pending',
       priority = CASE WHEN status = 'pending' THEN MIN(priority, ?4) ELSE ?4 END,
       attempts = 0, last_error = NULL, updated_at = ?5
     WHERE +plugin_ref = ?1 AND task_id > ?2 AND task_id <= ?3 AND (?6 = 1 OR status <> 'failed')";

/// 시드 — 대상 구성의 1단 노드 key 를 `key_path` 키셋으로 읽는다 (depth 2 행은 걸러진다)
pub const SEED_KEYS_SQL: &str = "SELECT key_path FROM plugin_struct_nodes
       WHERE plugin_ref = ?1 AND provider_ref = ?2 AND key_path > ?3 AND depth = 1
       ORDER BY key_path LIMIT ?4";
/// 1단 노드 한 개 — 보강 호출 입력(제목)과 존재 확인. `?1` plugin_ref, `?2` provider_ref, `?3` key_path (`uq_pstruct_nodes_path` 점 조회)
pub const NODE_SQL: &str = "SELECT node_id, title FROM plugin_struct_nodes
       WHERE plugin_ref = ?1 AND provider_ref = ?2 AND key_path = ?3 AND depth = 1";
/// 시드 — 없는 행만 넣는다 (있는 행은 revision·상태 그대로)
pub const SEED_INSERT_SQL: &str = concat!(
    "INSERT INTO plugin_enrich_tasks
       (plugin_ref, provider_ref, node_plugin_ref, node_provider_ref, key_path, priority, updated_at)
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) ",
    "ON CONFLICT (node_plugin_ref, node_provider_ref, key_path, plugin_ref, provider_ref) DO NOTHING"
);

/// 대기 작업 가져오기 (E 한 플러그인)
pub const FETCH_PENDING_SQL: &str =
    "SELECT task_id, provider_ref, node_plugin_ref, node_provider_ref, key_path,
       target_revision, attempts, seasons
     FROM plugin_enrich_tasks WHERE plugin_ref = ?1 AND status = 'pending'
     ORDER BY priority, task_id LIMIT ?2";

/// 대기 작업 가져오기 (E 의 provider 하나 — 디스패치할 수 없는 provider 의 작업이 앞을 막지 않게). 정렬은 부분 인덱스가 맡는다
pub const FETCH_PENDING_PROVIDER_SQL: &str =
    "SELECT task_id, provider_ref, node_plugin_ref, node_provider_ref, key_path,
       target_revision, attempts, seasons
     FROM plugin_enrich_tasks WHERE plugin_ref = ?1 AND status = 'pending' AND provider_ref = ?2
     ORDER BY priority, task_id LIMIT ?3";

/// 완료 — `plugin_tasks::COMPLETE_SQL` 과 같은 의미: `done_revision = MAX(현재, processed)`, `target_revision` 이 더 크면 `pending` 유지
pub const COMPLETE_SQL: &str = "UPDATE plugin_enrich_tasks SET
       done_revision = MAX(done_revision, ?2),
       status = CASE WHEN target_revision > MAX(done_revision, ?2) THEN 'pending' ELSE 'done' END,
       seasons = ?3, attempts = 0, last_error = NULL, updated_at = ?4
     WHERE task_id = ?1";
/// 일 없이 닫기 (`node_gone` 등) — 완료와 같은 역전 방지, 닫힌 경우에만 사유를 남긴다
pub const CLOSE_DONE_SQL: &str = "UPDATE plugin_enrich_tasks SET
       done_revision = MAX(done_revision, ?2),
       status = CASE WHEN target_revision > MAX(done_revision, ?2) THEN 'pending' ELSE 'done' END,
       last_error = CASE WHEN target_revision > MAX(done_revision, ?2) THEN NULL ELSE ?3 END,
       updated_at = ?4
     WHERE task_id = ?1";
pub const RETRY_LATER_SQL: &str = "UPDATE plugin_enrich_tasks SET attempts = attempts + 1, updated_at = ?2 WHERE task_id = ?1 RETURNING attempts";
pub const FAIL_SQL: &str = "UPDATE plugin_enrich_tasks SET status = 'failed', last_error = ?2, updated_at = ?3 WHERE task_id = ?1";

/// 제거 삭제 배치 (`?1` = plugin_ref, `?2` = 배치 크기) — 보강 플러그인(E) 기준 / 대상 구성 플러그인 기준.
/// 노드 대기자(`tmdb_node_waiters`)는 FK CASCADE 로 함께 지워진다
pub const DELETE_BY_PLUGIN_SQL: &str = "DELETE FROM plugin_enrich_tasks WHERE task_id IN
       (SELECT task_id FROM plugin_enrich_tasks WHERE plugin_ref = ?1 LIMIT ?2)";
pub const DELETE_BY_NODE_PLUGIN_SQL: &str = "DELETE FROM plugin_enrich_tasks WHERE task_id IN
       (SELECT task_id FROM plugin_enrich_tasks WHERE node_plugin_ref = ?1 LIMIT ?2)";
/// 데이터 존재 확인 (플러그인당 — 첫 행에서 멈춘다)
pub const HAS_BY_PLUGIN_SQL: &str =
    "SELECT 1 FROM plugin_enrich_tasks WHERE plugin_ref = ?1 LIMIT 1";
pub const HAS_BY_NODE_PLUGIN_SQL: &str =
    "SELECT 1 FROM plugin_enrich_tasks WHERE node_plugin_ref = ?1 LIMIT 1";

/// housekeeping — `task_id` 키셋 구간 `(after, upto]` 에서 끝난(`done`) 행 중 대상 1단 노드가 사라진 것을 지운다
pub const HOUSEKEEPING_PAGE_SQL: &str =
    "SELECT task_id FROM plugin_enrich_tasks WHERE task_id > ?1 ORDER BY task_id LIMIT ?2";
pub const HOUSEKEEPING_DELETE_SQL: &str = "DELETE FROM plugin_enrich_tasks AS t
     WHERE t.task_id > ?1 AND t.task_id <= ?2 AND t.status = 'done'
       AND NOT EXISTS (SELECT 1 FROM plugin_struct_nodes n
         WHERE n.plugin_ref = t.node_plugin_ref AND n.provider_ref = t.node_provider_ref
           AND n.key_path = t.key_path AND n.depth = 1)";

pub const PENDING_COUNT_SQL: &str =
    "SELECT COUNT(*) FROM plugin_enrich_tasks WHERE plugin_ref = ?1 AND status = 'pending'";
pub const FAILED_COUNT_SQL: &str =
    "SELECT COUNT(*) FROM plugin_enrich_tasks WHERE plugin_ref = ?1 AND status = 'failed'";
pub const TOTAL_COUNT_SQL: &str = "SELECT COUNT(*) FROM plugin_enrich_tasks WHERE plugin_ref = ?1";
