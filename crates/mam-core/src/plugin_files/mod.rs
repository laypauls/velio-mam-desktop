//! 플러그인 데이터 폴더 — 경로 레이아웃([`layout`])과 호스트 전용 이미지 저장 파이프라인([`images`]).
//!
//! 쓰기는 호스트만 한다(플러그인은 파일 시스템 접근이 없다). 산출물은 MAMData 의 `plugin-data/` 에만 쓴다.

pub mod images;
pub mod layout;

pub use layout::{
    IMAGES_DIR, LayoutError, PLUGIN_DATA_DIR, PluginDataLayout, SETTINGS_FILE, TRASH_DIR,
    is_reparse_point, is_valid_plugin_id,
};
