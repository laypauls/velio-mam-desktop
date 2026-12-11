-- idx_face_task_waiting 조건을 `state = 'skipped'` 하나로 단순화 (추가형 — 인덱스만 바꾼다, 데이터·컬럼 불변).
-- V32 의 부분 인덱스는 `error_code IN (...)` 까지 조건에 넣어, `error_code = 'source_unavailable'` 형태의 재대기 질의에서
-- 플래너가 포함 관계를 증명하지 못해 쓰지 못했다. 재대기 질의(source_unavailable·source_changed·model_missing)는 모두 이 인덱스를 쓴다.
-- 적용된 V32 는 수정하지 않는다 (db.md §5). PRAGMA 를 쓰지 않는다.
DROP INDEX IF EXISTS idx_face_task_waiting;
CREATE INDEX idx_face_task_waiting ON face_task_state (asset_id) WHERE state = 'skipped';
