-- 플러그인 데이터 폴더의 이미지 원천 정보 (D15~D17). 파일(plugin-data/<plugin_id>/images/<image_id>.webp)은 파생 데이터 —
-- 행이 권위다. 검색 색인 대상이 아니다(revision·search_outbox 미사용). plugin_ref 는 이 DB 안에서만 의미가 있다.
CREATE TABLE plugin_images (
    plugin_ref   INTEGER NOT NULL REFERENCES plugins (plugin_ref),
    -- 재인코딩한 WebP 바이트의 blake3 앞 16바이트 hex (내용 주소 — 파일 이름이 된다)
    image_id     TEXT NOT NULL CHECK (length(image_id) = 32 AND image_id NOT GLOB '*[^0-9a-f]*'),
    -- 허용 원천 이름(호스트 등록값, 예: 'tmdb')과 그 원천 안의 식별자(플러그인이 준 값 — 경로로 쓰지 않는다)
    source       TEXT NOT NULL CHECK (length(source) BETWEEN 1 AND 32 AND source GLOB '[a-z]*' AND source NOT GLOB '*[^a-z0-9-]*'),
    source_ref   TEXT NOT NULL CHECK (length(source_ref) BETWEEN 1 AND 512),
    bytes        INTEGER NOT NULL CHECK (bytes > 0),
    width        INTEGER NOT NULL CHECK (width BETWEEN 1 AND 4096),
    height       INTEGER NOT NULL CHECK (height BETWEEN 1 AND 4096),
    fetched_at   INTEGER NOT NULL,
    last_used_at INTEGER NOT NULL,
    PRIMARY KEY (plugin_ref, image_id)
) STRICT, WITHOUT ROWID;

-- 같은 원천 식별자 재다운로드 방지·교체(옛 행 삭제)
CREATE UNIQUE INDEX uq_plugin_images_source ON plugin_images (plugin_ref, source, source_ref);

-- 용량 초과 시 오래 안 쓴 것부터 정리
CREATE INDEX idx_plugin_images_lru ON plugin_images (plugin_ref, last_used_at);
