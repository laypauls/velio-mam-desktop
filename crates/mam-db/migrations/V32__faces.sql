-- 얼굴 인식 · 인물 묶기 (추가형 — 새 테이블·인덱스뿐이고 기존 테이블·CHECK 는 건드리지 않는다).
-- 기본 꺼짐(`settings` 의 faces.enabled). 얼굴 벡터 본문은 SQLite 가 아니라 `MAMData/faces/<model_id>/raw.f16` 에 있고
-- (`embeddings` 테이블에 섞지 않는다), 여기에는 `raw_offset` 만 둔다. 구 앱은 이 테이블을 모른 채 무시하므로 롤백해도 안전하다.
-- jobs·ai_task_state 의 kind CHECK 를 재생성하지 않으려고 작업 상태는 별도 `face_task_state` 에 두고, 대기열은 `jobs.kind='ai'` 를 쓴다.
-- 인물 이름은 이 테이블에만 있다 (Tantivy·로그·외부 AI·플러그인 API 에 보내지 않는다 — 색인은 person_id 만).
-- PRAGMA 를 쓰지 않는다 (러너가 처리).

CREATE TABLE persons (
    person_id     INTEGER PRIMARY KEY AUTOINCREMENT,
    name          TEXT,
    cover_face_id INTEGER,
    -- 구성원 벡터의 합(f32 LE × dimension). 비교할 때 정규화한다. 보관된 벡터로 다시 계산할 수 있는 파생값이다
    centroid      BLOB,
    face_count    INTEGER NOT NULL DEFAULT 0 CHECK (face_count >= 0),
    asset_count   INTEGER NOT NULL DEFAULT 0 CHECK (asset_count >= 0),
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL
) STRICT;
CREATE INDEX idx_persons_rank ON persons (asset_count, person_id);

-- face_id 는 AUTOINCREMENT — 얼굴 조각 캐시 파일명·face_rejects 가 재사용된 번호를 가리키지 않게 한다
CREATE TABLE faces (
    face_id       INTEGER PRIMARY KEY AUTOINCREMENT,
    asset_id      INTEGER NOT NULL REFERENCES media_assets (asset_id) ON DELETE CASCADE,
    frame_ms      INTEGER,
    bbox_x        REAL NOT NULL,
    bbox_y        REAL NOT NULL,
    bbox_w        REAL NOT NULL,
    bbox_h        REAL NOT NULL,
    det_score     REAL NOT NULL,
    quality       REAL NOT NULL,
    model_id      TEXT NOT NULL,
    model_version TEXT NOT NULL,
    dimension     INTEGER NOT NULL CHECK (dimension > 0),
    raw_offset    INTEGER NOT NULL CHECK (raw_offset >= 0),
    person_id     INTEGER REFERENCES persons (person_id) ON DELETE SET NULL,
    assign        TEXT NOT NULL DEFAULT 'auto' CHECK (assign IN ('auto', 'user')),
    created_at    INTEGER NOT NULL
) STRICT;
CREATE INDEX idx_faces_person ON faces (person_id, asset_id);
CREATE INDEX idx_faces_asset ON faces (asset_id);

-- "이 사람 아님" — 자동 묶기가 이 얼굴을 그 인물에 다시 넣지 않는다
CREATE TABLE face_rejects (
    face_id   INTEGER NOT NULL REFERENCES faces (face_id) ON DELETE CASCADE,
    person_id INTEGER NOT NULL REFERENCES persons (person_id) ON DELETE CASCADE,
    PRIMARY KEY (face_id, person_id)
) STRICT;
CREATE INDEX idx_face_rejects_person ON face_rejects (person_id);

CREATE TABLE face_task_state (
    asset_id      INTEGER PRIMARY KEY REFERENCES media_assets (asset_id) ON DELETE CASCADE,
    state         TEXT NOT NULL CHECK (state IN ('queued', 'running', 'done', 'failed', 'skipped')),
    model_version TEXT,
    error_code    TEXT,
    attempts      INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    face_count    INTEGER NOT NULL DEFAULT 0 CHECK (face_count >= 0),
    updated_at    INTEGER NOT NULL
) STRICT;
CREATE INDEX idx_face_task_queued ON face_task_state (asset_id) WHERE state IN ('queued', 'running');
CREATE INDEX idx_face_task_failed ON face_task_state (asset_id) WHERE state = 'failed';
-- 볼륨이 돌아오거나 모델이 준비되면 다시 대기시킬 후보
CREATE INDEX idx_face_task_waiting ON face_task_state (asset_id)
    WHERE state = 'skipped' AND error_code IN ('source_unavailable', 'model_missing');
