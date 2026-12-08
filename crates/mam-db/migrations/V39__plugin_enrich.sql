-- V39 보강(enrichment) provider 노드 작업 · TMDB 노드 대기 · 연결 작성자. 추가형(표·인덱스·NULL 열 추가만).
-- PRAGMA 를 쓰지 않는다(러너가 처리). 검색 색인 대상이 아니다(revision·search_outbox 미사용).

-- 보강 provider 의 노드 단위 작업 (자산 단위 plugin_tasks 의 노드판). 노드는 비면 지워지므로 node_id 가 아니라 key_path 로 가리킨다
CREATE TABLE plugin_enrich_tasks (
    task_id           INTEGER PRIMARY KEY,
    plugin_ref        INTEGER NOT NULL,                  -- 보강 플러그인 (E)
    provider_ref      INTEGER NOT NULL,                  -- 보강 provider
    node_plugin_ref   INTEGER NOT NULL,                  -- 대상 구성 플러그인
    node_provider_ref INTEGER NOT NULL,                  -- 대상 구성 provider
    key_path          TEXT NOT NULL CHECK (key_path <> '' AND instr(key_path, char(31)) = 0), -- 1단 노드 key (node_id 아님: 노드는 비면 지워진다)
    target_revision   INTEGER NOT NULL DEFAULT 1 CHECK (target_revision >= 1),
    done_revision     INTEGER NOT NULL DEFAULT 0 CHECK (done_revision >= 0),
    status            TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'done', 'failed')),
    priority          INTEGER NOT NULL DEFAULT 60 CHECK (priority BETWEEN 0 AND 100),
    attempts          INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    last_error        TEXT CHECK (last_error IS NULL OR length(last_error) <= 32),
    seasons           INTEGER NOT NULL DEFAULT 1 CHECK (seasons IN (0, 1)),  -- 마지막 결과의 seasons (tmdb episodeTitles)
    updated_at        INTEGER NOT NULL,
    FOREIGN KEY (plugin_ref, provider_ref) REFERENCES plugin_providers (plugin_ref, provider_ref),
    FOREIGN KEY (node_plugin_ref, node_provider_ref) REFERENCES plugin_providers (plugin_ref, provider_ref)
) STRICT;
CREATE UNIQUE INDEX uq_penrich_node ON plugin_enrich_tasks (node_plugin_ref, node_provider_ref, key_path, plugin_ref, provider_ref);
CREATE INDEX idx_penrich_pending ON plugin_enrich_tasks (plugin_ref, priority, task_id) WHERE status = 'pending';
CREATE INDEX idx_penrich_failed  ON plugin_enrich_tasks (plugin_ref, task_id) WHERE status = 'failed';
CREATE INDEX idx_penrich_plugin  ON plugin_enrich_tasks (plugin_ref, provider_ref);

-- 캐시 미스를 낸 노드 작업 (tmdb_waiters 의 노드판). 작업 행이 지워지면 함께 지워진다
CREATE TABLE tmdb_node_waiters (
    plugin_ref  INTEGER NOT NULL REFERENCES plugins (plugin_ref),
    request_key TEXT NOT NULL CHECK (length(request_key) BETWEEN 3 AND 320),
    task_id     INTEGER NOT NULL REFERENCES plugin_enrich_tasks (task_id) ON DELETE CASCADE,
    created_at  INTEGER NOT NULL,
    PRIMARY KEY (plugin_ref, request_key, task_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX idx_tmdb_node_waiters_task    ON tmdb_node_waiters (task_id);
CREATE INDEX idx_tmdb_node_waiters_created ON tmdb_node_waiters (created_at);

-- 자동 연결의 작성자 (보강 플러그인). NULL = 구성 ref(레거시) 또는 사용자 고정
ALTER TABLE tmdb_links ADD COLUMN enrich_plugin_ref INTEGER;
CREATE INDEX idx_tmdb_links_writer ON tmdb_links (enrich_plugin_ref) WHERE enrich_plugin_ref IS NOT NULL;
