//! 플러그인 이미지 파이프라인 (호스트 전용) — 허용 원천에서만 받아 재인코딩해 저장한다.
//!
//! - [`source`]: 허용 원천 레지스트리 (플러그인이 준 식별자 → 호스트가 조립한 https URL). **제품 빌드에는 등록된 원천이 없다**
//! - [`fetch`]: HTTP 주입 trait (제품 구현은 Phase B — 이 crate 에는 네트워크 코드가 없다)
//! - [`store`]: 받기 → 판별·재인코딩(`mam_media::image_sanitize`) → 파일·DB 기록 오케스트레이션
//! - [`quota`]·[`reconcile`]·[`touch`]: 용량 LRU, 고아 정리, 사용 시각 버퍼
//!
//! 이미지는 파생 데이터다 — `plugin_images` 행이 권위이고 파일은 내용 주소(`<image_id>.webp`)다. 로그에는 `plugin_id` 외
//! URL·경로·바이트를 남기지 않는다.

mod fetch;
mod quota;
mod reconcile;
mod source;
mod store;
mod touch;

use std::fmt;

pub use fetch::{FetchError, ImageFetcher};
pub use reconcile::{ReconcileReport, TMP_GRACE, reconcile_plugin_images};
pub use source::{AllowedUrl, ImageSource, ImageSourceRegistry, SourceRefError};
pub use store::{ImageError, ImageLimits, PluginImageStore, StoredImage};
pub use touch::TouchBuffer;

/// 재인코딩한 WebP 바이트의 blake3 앞 16바이트 — 32자 소문자 hex (파일 이름이 된다)
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ImageId(String);

impl ImageId {
    /// 32자 소문자 hex 만 허용
    pub fn parse(s: &str) -> Option<Self> {
        let ok = s.len() == 32 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        ok.then(|| Self(s.to_owned()))
    }

    pub fn from_webp(webp: &[u8]) -> Self {
        let hash = blake3::hash(webp);
        Self(hash.to_hex()[..32].to_owned())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ImageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
