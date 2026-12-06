-- TMDB 메타 (Phase B, D5). 응답 캐시·요청·이미지는 파생 데이터다(삭제해도 다시 받는다). 연결(사용자 고정 포함)과
-- 시즌·회차 번호는 원천 데이터다. 검색 색인 대상이 아니다(revision·search_outbox 미사용). TMDB 약관 §1.C:
-- 캐시는 180일보다 오래 보관하지 않고, ML·AI 입력으로 쓰지 않는다 — 이 표들을 AI·검색 경로에서 읽지 않는다.

-- 축소 응답 캐시. cache_key 형식: §5.2. body = 호스트가 필요한 필드만 남긴 JSON
CREATE TABLE tmdb_cache (
    plugin_ref      INTEGER NOT NULL REFERENCES plugins (plugin_ref),
    cache_key       TEXT NOT NULL CHECK (length(cache_key) BETWEEN 3 AND 320),
    kind            TEXT NOT NULL CHECK (kind IN ('search', 'tv', 'movie', 'season')),
    status          TEXT NOT NULL CHECK (status IN ('ok', 'not_found')),
    body            TEXT CHECK (body IS NULL OR (json_valid(body) AND length(body) <= 262144)),
    -- tv·movie 의 w342 포스터 (plugin_images.image_id, FK 없음 — 이미지는 파생이라 지워질 수 있다)
    poster_image_id TEXT CHECK (poster_image_id IS NULL OR (length(poster_image_id) = 32 AND poster_image_id NOT GLOB '*[^0-9a-f]*')),
    fetched_at      INTEGER NOT NULL,
    refresh_after   INTEGER NOT NULL,
    expires_at      INTEGER NOT NULL,
    CHECK ((status = 'ok') = (body IS NOT NULL)),
    CHECK (refresh_after <= expires_at),
    CHECK (poster_image_id IS NULL OR kind IN ('tv', 'movie')),
    PRIMARY KEY (plugin_ref, cache_key)
) STRICT, WITHOUT ROWID;
-- 180일 만료 정리 (모든 플러그인 — 제거 keep_data 된 플러그인도)
CREATE INDEX idx_tmdb_cache_expiry ON tmdb_cache (expires_at);
-- 이미지 삭제 전 "아직 참조하는 캐시 행이 있나"
CREATE INDEX idx_tmdb_cache_poster ON tmdb_cache (plugin_ref, poster_image_id) WHERE poster_image_id IS NOT NULL;

-- 1단 노드 ↔ TMDB 작품. key_path = plugin_struct_nodes.key_path (노드 행은 비면 지워지므로 node_id 를 쓰지 않는다).
-- origin='user' = 사용자 고정(D9) — 재처리가 덮지 않는다. state='unlinked' + tmdb_id NULL = "연결 없음"(자동 판단 또는 사용자 해제)
CREATE TABLE tmdb_links (
    plugin_ref   INTEGER NOT NULL,
    provider_ref INTEGER NOT NULL,
    key_path     TEXT NOT NULL CHECK (key_path <> '' AND instr(key_path, char(31)) = 0),
    origin       TEXT NOT NULL CHECK (origin IN ('auto', 'user')),
    state        TEXT NOT NULL CHECK (state IN ('linked', 'review', 'unlinked')),
    media_type   TEXT CHECK (media_type IN ('tv', 'movie')),
    tmdb_id      INTEGER CHECK (tmdb_id BETWEEN 1 AND 2147483647),
    updated_at   INTEGER NOT NULL,
    CHECK ((state = 'unlinked') = (tmdb_id IS NULL)),
    CHECK ((tmdb_id IS NULL) = (media_type IS NULL)),
    CHECK (origin = 'auto' OR state <> 'review'),
    PRIMARY KEY (plugin_ref, provider_ref, key_path),
    FOREIGN KEY (plugin_ref, provider_ref) REFERENCES plugin_providers (plugin_ref, provider_ref)
) STRICT, WITHOUT ROWID;

-- 2단(시즌) 노드의 시즌 번호. 작품 id 는 부모 1단 노드의 유효 연결에서 얻는다(고정을 바꾸면 시즌이 자동으로 따라간다)
CREATE TABLE tmdb_season_refs (
    plugin_ref   INTEGER NOT NULL,
    provider_ref INTEGER NOT NULL,
    key_path     TEXT NOT NULL CHECK (key_path <> ''),
    season       INTEGER NOT NULL CHECK (season BETWEEN 0 AND 1000),
    updated_at   INTEGER NOT NULL,
    PRIMARY KEY (plugin_ref, provider_ref, key_path),
    FOREIGN KEY (plugin_ref, provider_ref) REFERENCES plugin_providers (plugin_ref, provider_ref)
) STRICT, WITHOUT ROWID;

-- 자산(회차)의 시즌·회차 번호 — 플러그인이 이름에서 뽑은 값(TMDB 데이터 아님)
CREATE TABLE tmdb_episode_refs (
    plugin_ref   INTEGER NOT NULL,
    provider_ref INTEGER NOT NULL,
    asset_id     INTEGER NOT NULL REFERENCES media_assets (asset_id) ON DELETE CASCADE,
    season       INTEGER NOT NULL CHECK (season BETWEEN 0 AND 1000),
    episode      INTEGER CHECK (episode BETWEEN 0 AND 10000),
    updated_at   INTEGER NOT NULL,
    PRIMARY KEY (plugin_ref, provider_ref, asset_id),
    FOREIGN KEY (plugin_ref, provider_ref) REFERENCES plugin_providers (plugin_ref, provider_ref)
) STRICT, WITHOUT ROWID;
CREATE INDEX idx_tmdb_episode_refs_asset ON tmdb_episode_refs (asset_id);

-- 조회 요청. 완료하면 행을 지운다(결과는 tmdb_cache). deferred = 정착 대기·게이트 닫힘·표시 노드 아님
CREATE TABLE tmdb_requests (
    plugin_ref  INTEGER NOT NULL REFERENCES plugins (plugin_ref),
    request_key TEXT NOT NULL CHECK (length(request_key) BETWEEN 3 AND 320),
    kind        TEXT NOT NULL CHECK (kind IN ('search', 'tv', 'movie', 'season', 'poster')),
    params      TEXT NOT NULL CHECK (json_valid(params) AND length(params) <= 2048),
    state       TEXT NOT NULL CHECK (state IN ('deferred', 'queued', 'failed')),
    reason      TEXT CHECK (reason IS NULL OR reason IN ('settle', 'gate', 'scope')),
    priority    INTEGER NOT NULL CHECK (priority BETWEEN 0 AND 100),
    attempts    INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    next_at     INTEGER NOT NULL,
    last_error  TEXT CHECK (last_error IS NULL OR last_error IN
                  ('offline', 'timeout', 'rate_limited', 'server', 'config', 'invalid_response', 'image')),
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL,
    CHECK ((state = 'deferred') = (reason IS NOT NULL)),
    PRIMARY KEY (plugin_ref, request_key)
) STRICT, WITHOUT ROWID;
CREATE INDEX idx_tmdb_requests_due ON tmdb_requests (state, priority, next_at);

-- 캐시 미스를 낸 자산 — 결과가 들어오면 다시 처리한다. 요청 행이 끝나도(삭제) 남는다(정착 대기 뒤 소비)
CREATE TABLE tmdb_waiters (
    plugin_ref  INTEGER NOT NULL,
    request_key TEXT NOT NULL,
    asset_id    INTEGER NOT NULL REFERENCES media_assets (asset_id) ON DELETE CASCADE,
    created_at  INTEGER NOT NULL,
    PRIMARY KEY (plugin_ref, request_key, asset_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX idx_tmdb_waiters_asset ON tmdb_waiters (asset_id);
CREATE INDEX idx_tmdb_waiters_created ON tmdb_waiters (created_at);
