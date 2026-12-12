-- 사용자가 지운 처리 대기(cancelled)·정리한 처리 실패(dismissed). 백필은 두 사유 모두, 실패 집계·목록·일괄 재시도는 dismissed 만 제외한다.
-- 실패 원문 행(asset_derivatives·hash_state·jobs failed)은 유지한다 (원인 이력 보존). 추가형 마이그레이션 — 구 앱은 표를 무시한다.
CREATE TABLE job_dismissals (
    kind     TEXT NOT NULL CHECK (kind IN ('meta', 'thumb', 'hash', 'ai', 'scene', 'plugin')),
    asset_id INTEGER NOT NULL REFERENCES media_assets (asset_id) ON DELETE CASCADE,
    reason   TEXT NOT NULL CHECK (reason IN ('cancelled', 'dismissed')),
    at       INTEGER NOT NULL,
    PRIMARY KEY (kind, asset_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX idx_job_dismissals_asset ON job_dismissals (asset_id);
