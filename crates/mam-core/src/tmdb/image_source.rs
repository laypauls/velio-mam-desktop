//! TMDB 이미지 원천 (명세 §7.1) — `w185|w342|w500/<파일명>` 만 `image.tmdb.org/t/p/` 로 조립한다. `original` 은 허용하지 않는다.

use crate::plugin_files::images::{AllowedUrl, ImageSource, SourceRefError};

pub const SOURCE_NAME: &str = "tmdb";
pub const IMAGE_HOST: &str = "image.tmdb.org";
/// 포스터는 w342 만 받는다
pub const POSTER_SIZE: &str = "w342";

/// `^[A-Za-z0-9_-]{1,64}\.(jpg|jpeg|png|webp)$`
fn valid_file(name: &str) -> bool {
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return false;
    };
    (1..=64).contains(&stem.len())
        && stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        && matches!(ext, "jpg" | "jpeg" | "png" | "webp")
}

/// 상세 응답 `poster_path`(`/abc.jpg`) → 앞 `/` 를 뗀 파일명 (정규식을 통과한 값만)
pub fn poster_file(poster_path: &str) -> Option<String> {
    let name = poster_path.strip_prefix('/')?;
    valid_file(name).then(|| name.to_owned())
}

/// 포스터 `source_ref` (`w342/<파일명>`)
pub fn poster_ref(file: &str) -> String {
    format!("{POSTER_SIZE}/{file}")
}

/// 포스터 `source_ref` 에서 파일명을 되돌린다 (`w342/` 접두 + 정규식)
pub fn file_of_poster_ref(source_ref: &str) -> Option<&str> {
    let file = source_ref.strip_prefix("w342/")?;
    valid_file(file).then_some(file)
}

pub struct TmdbImageSource;

impl ImageSource for TmdbImageSource {
    fn name(&self) -> &'static str {
        SOURCE_NAME
    }

    fn resolve(&self, source_ref: &str) -> Result<AllowedUrl, SourceRefError> {
        let (size, file) = source_ref.split_once('/').ok_or(SourceRefError)?;
        if !matches!(size, "w185" | "w342" | "w500") || !valid_file(file) {
            return Err(SourceRefError);
        }
        AllowedUrl::https(IMAGE_HOST, &format!("/t/p/{source_ref}")).ok_or(SourceRefError)
    }
}
