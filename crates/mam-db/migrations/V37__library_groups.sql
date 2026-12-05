-- 라이브러리 그룹 — 사용자가 이름을 정하고 관리 폴더를 연결하는 표시용 묶음. 원본·분류·검색 색인과 무관하다.
-- 추가형 — 기존 표·데이터 불변. PRAGMA 를 쓰지 않는다 (FK OFF·트랜잭션·foreign_key_check 는 러너가 처리).
-- name_key = NFC + 소문자 (userdata::name_key 와 같은 규칙) — 대소문자·정규화 형태만 다른 이름을 막는다.
-- group_id 는 AUTOINCREMENT — 지운 그룹의 번호를 다시 쓰지 않는다 (UI 보기 상태·캐시 키가 다른 그룹을 가리키지 않게).
CREATE TABLE library_groups (
    group_id   INTEGER PRIMARY KEY AUTOINCREMENT,
    name       TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 64),
    name_key   TEXT NOT NULL UNIQUE CHECK (name_key <> ''),
    sort_order INTEGER NOT NULL CHECK (sort_order >= 0),
    created_at INTEGER NOT NULL
) STRICT;

-- 관리 폴더는 여러 그룹에 연결할 수 있다(U3). 관리 폴더가 지워지면 연결도 사라진다(CASCADE). 숨긴 폴더도 연결은 유지한다.
CREATE TABLE library_group_folders (
    group_id  INTEGER NOT NULL REFERENCES library_groups (group_id) ON DELETE CASCADE,
    folder_id INTEGER NOT NULL REFERENCES managed_folders (folder_id) ON DELETE CASCADE,
    PRIMARY KEY (group_id, folder_id)
) STRICT, WITHOUT ROWID;
-- FK 자식 인덱스: 관리 폴더 삭제 시 CASCADE 조회
CREATE INDEX idx_library_group_folders_folder ON library_group_folders (folder_id);
