//! 외부에서 받은 이미지 바이트의 판별·디코드·재인코딩 (플러그인 이미지 파이프라인, 순수 함수).
//!
//! 받은 바이트는 신뢰하지 않는다 — 시그니처로 JPEG·PNG·WebP 만 인정하고(SVG·GIF·HTML·BMP 거부), 헤더 크기를 디코드 **전에**
//! 확인한 뒤, 원시 픽셀로 풀어 손실 WebP 로 다시 인코딩한다. 원시 픽셀에서 만들므로 EXIF·ICC·XMP 와 폴리글랏 꼬리 바이트는
//! 구조적으로 남지 않는다(ICC 가 빠져 비 sRGB 원본은 색이 조금 달라진다 — 수용). 디코더 오류 문자열은 입력 값을 인용할 수 있어
//! 버리고 종류만 돌려준다.

use std::io::Cursor;

use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};

use crate::thumbnail::encode_webp;

/// 인정하는 입력 형식
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sniffed {
    Jpeg,
    Png,
    Webp,
}

impl Sniffed {
    fn format(self) -> ImageFormat {
        match self {
            Self::Jpeg => ImageFormat::Jpeg,
            Self::Png => ImageFormat::Png,
            Self::Webp => ImageFormat::WebP,
        }
    }
}

/// JPEG `FF D8 FF`, PNG `89 50 4E 47 0D 0A 1A 0A`, WebP `RIFF????WEBP` — 그 밖은 `None`
pub fn sniff(bytes: &[u8]) -> Option<Sniffed> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(Sniffed::Jpeg)
    } else if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some(Sniffed::Png)
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(Sniffed::Webp)
    } else {
        None
    }
}

/// 재인코딩 결과 (방향 적용 뒤 크기)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sanitized {
    pub webp: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub source: Sniffed,
}

/// 오류 종류만 — 디코더 메시지는 담지 않는다
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SanitizeError {
    #[error("unsupported image format")]
    UnsupportedFormat,
    #[error("image dimensions {width}x{height} are out of range")]
    TooLarge { width: u32, height: u32 },
    #[error("image could not be decoded")]
    Decode,
    #[error("image could not be encoded")]
    Encode,
}

/// `bytes` 를 판별·디코드해 원본 해상도 그대로 손실 WebP 로 다시 인코딩한다. 한 변이 `max_dim` 을 넘거나 0 이면 디코드 전에 거부.
pub fn sanitize_to_webp(bytes: &[u8], max_dim: u32) -> Result<Sanitized, SanitizeError> {
    let source = sniff(bytes).ok_or(SanitizeError::UnsupportedFormat)?;
    // 판별 결과로 형식을 고정한다 (with_guessed_format 미사용)
    let mut decoder = ImageReader::with_format(Cursor::new(bytes), source.format())
        .into_decoder()
        .map_err(|_| SanitizeError::Decode)?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 || width > max_dim || height > max_dim {
        return Err(SanitizeError::TooLarge { width, height });
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(max_dim);
    limits.max_image_height = Some(max_dim);
    limits.max_alloc = Some(u64::from(max_dim) * u64::from(max_dim) * 4 + 16 * 1024 * 1024);
    decoder
        .set_limits(limits)
        .map_err(|_| SanitizeError::Decode)?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder).map_err(|_| SanitizeError::Decode)?;
    img.apply_orientation(orientation);
    let (width, height) = (img.width(), img.height());
    let webp = encode_webp(&img).map_err(|_| SanitizeError::Encode)?;
    Ok(Sanitized {
        webp,
        width,
        height,
        source,
    })
}
