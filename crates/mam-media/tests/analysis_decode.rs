//! T-face-45~46 - 분석용 디코딩 (긴 변 제한, 원본 무변경, 실패 경로).
//! 분류: Happy / Boundary / External / 원본 보호.

use crate::common;

use common::no_tools;
use image::{Rgb, RgbImage};
use mam_media::analysis::decode_image_for_analysis;

#[test]
fn t_face_45_decode_downscales_to_the_edge_limit_keeps_small_images_and_never_touches_the_original()
{
    // Arrange
    let dir = tempfile::tempdir().unwrap();
    let big = dir.path().join("big.png");
    let small = dir.path().join("small.png");
    RgbImage::from_pixel(2400, 1200, Rgb([10, 20, 30]))
        .save(&big)
        .unwrap();
    RgbImage::from_pixel(300, 200, Rgb([1, 2, 3]))
        .save(&small)
        .unwrap();
    let before = (
        std::fs::read(&big).unwrap(),
        std::fs::metadata(&big).unwrap().modified().unwrap(),
    );

    // Act
    let a = decode_image_for_analysis(&no_tools(), &big, 1280).unwrap();
    let b = decode_image_for_analysis(&no_tools(), &small, 1280).unwrap();

    // Assert: 비율 유지 축소, 작은 이미지는 그대로(키우지 않음), 원본 내용·수정 시각 불변
    assert_eq!(a.dimensions(), (1280, 640));
    assert_eq!(b.dimensions(), (300, 200));
    assert_eq!(
        (
            std::fs::read(&big).unwrap(),
            std::fs::metadata(&big).unwrap().modified().unwrap()
        ),
        before
    );
}

#[test]
fn t_face_46_decode_failures_are_errors_not_panics() {
    // Arrange
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("bad.jpg");
    std::fs::write(&bad, b"not an image").unwrap();

    // Act / Assert: 손상 파일, 없는 파일
    assert!(decode_image_for_analysis(&no_tools(), &bad, 1280).is_err());
    assert!(decode_image_for_analysis(&no_tools(), &dir.path().join("none.jpg"), 1280).is_err());
}
