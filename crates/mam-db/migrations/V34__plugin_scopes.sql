-- 플러그인 자동 처리 범위 (콘텐츠 전체 / 선택한 관리 폴더). 추가형 — 기존 표·데이터 불변.
-- 행 없음 = 콘텐츠 전체(기존 동작). mode = 'folders' 인데 폴더 행이 0개 = 자동 처리 안 함(전체로 복귀하지 않는다).
-- 폴더 행은 관리 폴더 삭제 시 CASCADE 로 사라진다. 레지스트리 행(plugins)은 지우지 않으므로 keep_data 재설치는 범위를 유지한다.
CREATE TABLE plugin_scopes (
    plugin_ref INTEGER PRIMARY KEY REFERENCES plugins (plugin_ref),
    mode       TEXT NOT NULL CHECK (mode IN ('all', 'folders')),
    updated_at INTEGER NOT NULL
) STRICT;
CREATE TABLE plugin_scope_folders (
    plugin_ref INTEGER NOT NULL REFERENCES plugin_scopes (plugin_ref) ON DELETE CASCADE,
    folder_id  INTEGER NOT NULL REFERENCES managed_folders (folder_id) ON DELETE CASCADE,
    PRIMARY KEY (plugin_ref, folder_id)
) STRICT;
CREATE INDEX idx_plugin_scope_folders_folder ON plugin_scope_folders (folder_id);
