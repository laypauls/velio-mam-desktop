-- V40 해시 실패 부분 인덱스. 추가형(인덱스 1개만). PRAGMA 를 쓰지 않는다(러너가 처리).
-- 실패 행만 담아 작다 — 작업 요약의 "해시 실패 수" 집계와 수동 재시도(`hash_state = 'failed'` 갱신)가
-- 100만 행 전수 스캔을 하지 않게 한다 (`idx_media_assets_hash_pending` 의 failed 판).
CREATE INDEX idx_media_assets_hash_failed ON media_assets (asset_id) WHERE hash_state = 'failed';
