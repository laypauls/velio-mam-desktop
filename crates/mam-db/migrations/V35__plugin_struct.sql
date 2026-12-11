-- 플러그인 구성(structure provider) 원천 데이터. 검색 색인 대상이 아니다(V8(a)) — revision·search_outbox 를 쓰지 않는다.
-- 추가형 — 기존 표·데이터 불변. PRAGMA 를 쓰지 않는다 (FK OFF·트랜잭션·foreign_key_check 는 러너가 처리).
-- plugin_ref·provider_ref 는 이 DB 안에서만 의미가 있다. 레지스트리 행은 지우지 않는다.

-- 노드: (플러그인, 구성) 안에서 key 경로가 같으면 같은 노드 (V12 — 관리 폴더를 가로질러 합쳐진다)
-- key_path = 루트부터의 key 를 U+001F 로 이은 값 (key 에는 제어 문자가 금지되어 구분자가 안전하다)
CREATE TABLE plugin_struct_nodes (
    node_id      INTEGER PRIMARY KEY,
    plugin_ref   INTEGER NOT NULL,
    provider_ref INTEGER NOT NULL,
    parent_id    INTEGER REFERENCES plugin_struct_nodes (node_id),
    depth        INTEGER NOT NULL CHECK (depth BETWEEN 1 AND 4),
    key_path     TEXT NOT NULL CHECK (key_path <> ''),
    title        TEXT NOT NULL CHECK (title <> ''),
    sort_key     TEXT,
    updated_at   INTEGER NOT NULL,
    CHECK ((parent_id IS NULL) = (depth = 1)),
    FOREIGN KEY (plugin_ref, provider_ref) REFERENCES plugin_providers (plugin_ref, provider_ref)
) STRICT;
CREATE UNIQUE INDEX uq_pstruct_nodes_path ON plugin_struct_nodes (plugin_ref, provider_ref, key_path);
CREATE INDEX idx_pstruct_nodes_parent ON plugin_struct_nodes (parent_id);

-- 소속: (플러그인, 구성, 자산) 당 1행 = 플러그인이 돌려준 원래 경로의 노드(재매핑 전). node_id NULL = 플러그인이 null(구성 밖) 반환.
-- seen_* = 처리 시점 활성 위치의 폴더 (형제 재처리 판정, §5). 행 없음 = 아직 처리 안 됨(분류 전).
CREATE TABLE plugin_struct_members (
    plugin_ref     INTEGER NOT NULL,
    provider_ref   INTEGER NOT NULL,
    asset_id       INTEGER NOT NULL REFERENCES media_assets (asset_id) ON DELETE CASCADE,
    node_id        INTEGER REFERENCES plugin_struct_nodes (node_id),
    sort_key       TEXT NOT NULL DEFAULT '',
    label          TEXT,
    confidence     REAL NOT NULL DEFAULT 1.0 CHECK (confidence >= 0.0 AND confidence <= 1.0),
    seen_volume_id INTEGER,
    seen_dir_key   TEXT,
    updated_at     INTEGER NOT NULL,
    PRIMARY KEY (plugin_ref, provider_ref, asset_id),
    CHECK ((seen_volume_id IS NULL) = (seen_dir_key IS NULL)),
    FOREIGN KEY (plugin_ref, provider_ref) REFERENCES plugin_providers (plugin_ref, provider_ref)
) STRICT, WITHOUT ROWID;
-- node_id 는 전역 유일이므로 앞에 plugin/provider 를 두지 않는다 — 노드 갤러리 정렬과 FK 자식 검사를 이 인덱스 하나가 맡는다
CREATE INDEX idx_pstruct_members_node ON plugin_struct_members (node_id, sort_key, asset_id);
CREATE INDEX idx_pstruct_members_asset ON plugin_struct_members (asset_id);

-- 사용자 수정(V7): 자산별. node_id NULL = "구성에서 제외". provider 재실행이 건드리지 않는다
CREATE TABLE plugin_struct_overrides (
    plugin_ref   INTEGER NOT NULL,
    provider_ref INTEGER NOT NULL,
    asset_id     INTEGER NOT NULL REFERENCES media_assets (asset_id) ON DELETE CASCADE,
    node_id      INTEGER REFERENCES plugin_struct_nodes (node_id),
    updated_at   INTEGER NOT NULL,
    PRIMARY KEY (plugin_ref, provider_ref, asset_id),
    FOREIGN KEY (plugin_ref, provider_ref) REFERENCES plugin_providers (plugin_ref, provider_ref)
) STRICT, WITHOUT ROWID;
CREATE INDEX idx_pstruct_overrides_node ON plugin_struct_overrides (node_id);
CREATE INDEX idx_pstruct_overrides_asset ON plugin_struct_overrides (asset_id);

-- key 재매핑(V17): 노드 단위 1:1, 연쇄는 저장 시 끝 노드로 편다(to_node_id 는 항상 재매핑되지 않은 노드).
-- origin_from = 사용자가 고른 "합칠 노드"(하위 쌍도 같은 값) — 분리는 이 값으로 지운다.
-- orig_to = 이 쌍이 만들어질 때의 대상 — 중간 노드가 분리되면 to_node_id 를 다시 계산하는 기준.
CREATE TABLE plugin_struct_remaps (
    from_node_id INTEGER PRIMARY KEY REFERENCES plugin_struct_nodes (node_id),
    to_node_id   INTEGER NOT NULL REFERENCES plugin_struct_nodes (node_id),
    origin_from  INTEGER NOT NULL REFERENCES plugin_struct_nodes (node_id),
    orig_to      INTEGER NOT NULL REFERENCES plugin_struct_nodes (node_id),
    plugin_ref   INTEGER NOT NULL,
    provider_ref INTEGER NOT NULL,
    created_at   INTEGER NOT NULL,
    CHECK (from_node_id <> to_node_id),
    FOREIGN KEY (plugin_ref, provider_ref) REFERENCES plugin_providers (plugin_ref, provider_ref)
) STRICT;
CREATE INDEX idx_pstruct_remaps_to ON plugin_struct_remaps (to_node_id);
CREATE INDEX idx_pstruct_remaps_origin ON plugin_struct_remaps (origin_from);
CREATE INDEX idx_pstruct_remaps_orig_to ON plugin_struct_remaps (orig_to);
CREATE INDEX idx_pstruct_remaps_provider ON plugin_struct_remaps (plugin_ref, provider_ref);

-- 구성별 변경 세대 — 구성 데이터를 쓰는 모든 트랜잭션이 +1 한다(집계 캐시 지문, §2.6)
CREATE TABLE plugin_struct_gens (
    plugin_ref   INTEGER NOT NULL,
    provider_ref INTEGER NOT NULL,
    generation   INTEGER NOT NULL DEFAULT 0 CHECK (generation >= 0),
    PRIMARY KEY (plugin_ref, provider_ref),
    FOREIGN KEY (plugin_ref, provider_ref) REFERENCES plugin_providers (plugin_ref, provider_ref)
) STRICT, WITHOUT ROWID;
