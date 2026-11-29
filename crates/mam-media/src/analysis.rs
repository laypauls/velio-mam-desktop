//! 분석용 디코딩 — 얼굴 인식처럼 썸네일보다 큰 입력(긴 변 1280)이 필요한 작업이 원본에서 직접 읽는다.
//!
//! 원본은 읽기 전용으로만 열고 산출물은 만들지 않는다 (호출자가 캐시에 쓴다). 축소는 FFmpeg(HEIC·큰 이미지) 또는
//! `image` 의 `thumbnail`(박스 평균, 일반 이미지)이다.

use std::path::Path;

use image::RgbImage;
use image::metadata::Orientation;

use crate::error::Result;
use crate::thumbnail::{ThumbnailOptions, decode_source_edge, fit};
use crate::tool::MediaTools;

/// 이미지 원본을 EXIF 방향을 적용해 긴 변 `max_edge` 이하의 RGB 로 디코딩한다.
pub fn decode_image_for_analysis(
    tools: &MediaTools,
    path: &Path,
    max_edge: u32,
) -> Result<RgbImage> {
    let (img, _method, exif) =
        decode_source_edge(tools, path, &ThumbnailOptions::default(), max_edge)?;
    let mut img = fit(&img, max_edge);
    img.apply_orientation(Orientation::from_exif(exif).unwrap_or(Orientation::NoTransforms));
    Ok(img.to_rgb8())
}
