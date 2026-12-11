//! T-pimage-01 ~ 03: 외부 이미지 재인코딩 (`mam_media::image_sanitize`).
//!
//! 분류: Happy / Boundary / Validation / Business rule(메타데이터·꼬리 바이트 제거). 외부 입력은 합성 바이트뿐이다.

use crate::common::*;

use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use mam_media::image_sanitize::{SanitizeError, Sniffed, sanitize_to_webp, sniff};
use mam_media::thumbnail::encode_webp;

const MAX: u32 = 4096;

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut c = Vec::new();
    c.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut body = kind.to_vec();
    body.extend_from_slice(data);
    c.extend_from_slice(&body);
    c.extend_from_slice(&crc32(&body).to_be_bytes());
    c
}

/// 헤더만 `w`x`h` 를 주장하는 작은 PNG (본문은 IDAT 1바이트 — 디코드하면 실패한다)
fn png_header_only(w: u32, h: u32) -> Vec<u8> {
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    let mut out = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
    out.extend(chunk(b"IHDR", &ihdr));
    out.extend(chunk(b"IDAT", &[0x78]));
    out
}

fn webp_of(img: &RgbImage) -> Vec<u8> {
    encode_webp(&DynamicImage::ImageRgb8(img.clone())).unwrap()
}

fn decode(bytes: &[u8]) -> image::RgbaImage {
    image::load_from_memory(bytes).unwrap().to_rgba8()
}

#[test]
fn t_pimage_01_png_jpeg_webp_become_webp_with_size_kept() {
    // Arrange
    let img = red_blue(48, 24);
    let cases = [
        (encode(&img, ImageFormat::Png), Sniffed::Png),
        (encode(&img, ImageFormat::Jpeg), Sniffed::Jpeg),
        (webp_of(&img), Sniffed::Webp),
    ];

    for (bytes, kind) in cases {
        // Act
        let out = sanitize_to_webp(&bytes, MAX).unwrap();

        // Assert
        assert_eq!(out.source, kind);
        assert_eq!((out.width, out.height), (48, 24));
        assert_eq!(sniff(&out.webp), Some(Sniffed::Webp));
        let back = decode(&out.webp);
        assert_eq!((back.width(), back.height()), (48, 24));
        let (l, r) = (back.get_pixel(4, 12), back.get_pixel(44, 12));
        assert!(l[0] > 200 && l[2] < 60, "left must stay red");
        assert!(r[2] > 200 && r[0] < 60, "right must stay blue");
    }
}

#[test]
fn t_pimage_01b_exif_orientation_applied_and_no_metadata_chunks_remain() {
    // Arrange: 64x32 (왼쪽 빨강) + EXIF 방향 6 -> 시계 방향 90도 = 32x64, 빨강이 위
    let jpg = jpeg_with_exif(&red_blue(64, 32), 6, "2024:05:01 12:34:56");
    assert!(contains(&jpg, b"Exif"));

    // Act
    let out = sanitize_to_webp(&jpg, MAX).unwrap();

    // Assert
    assert_eq!((out.width, out.height), (32, 64));
    let back = decode(&out.webp);
    let (top, bottom) = (back.get_pixel(16, 4), back.get_pixel(16, 60));
    assert!(top[0] > 200 && top[2] < 60, "red must be on top");
    assert!(
        bottom[2] > 200 && bottom[0] < 60,
        "blue must be at the bottom"
    );
    for tag in [&b"EXIF"[..], b"ICCP", b"XMP ", b"Exif", b"2024:05:01"] {
        assert!(!contains(&out.webp, tag), "metadata must not survive");
    }
}

#[test]
fn t_pimage_02_unsupported_formats_are_rejected_before_decoding() {
    // Arrange
    let img = red_blue(8, 8);
    let rejects: Vec<Vec<u8>> = vec![
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><script>1</script></svg>".to_vec(),
        b"<!DOCTYPE html><html></html>".to_vec(),
        encode(&img, ImageFormat::Gif),
        encode(&img, ImageFormat::Bmp),
        Vec::new(),
        vec![0xFF, 0xD8],
        b"RIFF\0\0\0\0WAVE".to_vec(),
    ];

    for bytes in rejects {
        // Act / Assert
        assert_eq!(
            sanitize_to_webp(&bytes, MAX).unwrap_err(),
            SanitizeError::UnsupportedFormat
        );
    }
}

#[test]
fn t_pimage_02b_polyglot_and_truncated_files_fail_as_decode_without_leaking_bytes() {
    // Arrange: PNG 시그니처 + HTML 본문, 잘린 JPEG, 잘린 PNG
    let mut polyglot = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
    polyglot.extend_from_slice(b"<html><script>alert(1)</script></html>");
    let jpeg = encode(&red_blue(64, 64), ImageFormat::Jpeg);
    let png = encode(&red_blue(64, 64), ImageFormat::Png);

    // Act / Assert
    assert_eq!(
        sanitize_to_webp(&polyglot, MAX).unwrap_err(),
        SanitizeError::Decode
    );
    assert_eq!(
        sanitize_to_webp(&jpeg[..40], MAX).unwrap_err(),
        SanitizeError::Decode
    );
    assert_eq!(
        sanitize_to_webp(&png[..60], MAX).unwrap_err(),
        SanitizeError::Decode
    );
}

#[test]
fn t_pimage_02c_valid_image_followed_by_html_tail_drops_the_tail() {
    // Arrange: 정상 PNG 뒤에 HTML 을 붙인 폴리글랏
    let mut bytes = encode(&red_blue(16, 16), ImageFormat::Png);
    bytes.extend_from_slice(b"<html><script>alert(1)</script></html>");

    // Act
    let out = sanitize_to_webp(&bytes, MAX);

    // Assert: 거부되거나, 통과해도 결과에 꼬리가 없다
    if let Ok(ok) = out {
        assert!(!contains(&ok.webp, b"<script>"));
    }
}

#[test]
fn t_pimage_03_oversized_header_is_rejected_before_any_allocation() {
    // Arrange: 헤더만 큰 폭탄 파일 (본문은 수십 바이트)
    let bomb = png_header_only(60_000, 60_000);
    let wide = png_header_only(MAX + 1, 1);
    let zero = png_header_only(0, 10);

    // Act / Assert
    assert!(bomb.len() < 100);
    assert_eq!(
        sanitize_to_webp(&bomb, MAX).unwrap_err(),
        SanitizeError::TooLarge {
            width: 60_000,
            height: 60_000
        }
    );
    assert_eq!(
        sanitize_to_webp(&wide, MAX).unwrap_err(),
        SanitizeError::TooLarge {
            width: MAX + 1,
            height: 1
        }
    );
    assert!(matches!(
        sanitize_to_webp(&zero, MAX).unwrap_err(),
        SanitizeError::TooLarge { .. } | SanitizeError::Decode
    ));
}

#[test]
fn t_pimage_03b_boundary_4096_passes_and_4097_fails_on_real_images() {
    // Arrange
    let edge = RgbImage::from_pixel(MAX, 2, Rgb([10, 200, 30]));
    let over = RgbImage::from_pixel(MAX + 1, 2, Rgb([10, 200, 30]));
    let square = RgbImage::from_pixel(MAX, MAX, Rgb([10, 200, 30]));

    // Act / Assert
    let ok = sanitize_to_webp(&encode(&edge, ImageFormat::Png), MAX).unwrap();
    assert_eq!((ok.width, ok.height), (MAX, 2));
    assert!(matches!(
        sanitize_to_webp(&encode(&over, ImageFormat::Png), MAX),
        Err(SanitizeError::TooLarge { width, .. }) if width == MAX + 1
    ));
    let big = sanitize_to_webp(&encode(&square, ImageFormat::Png), MAX).unwrap();
    assert_eq!((big.width, big.height), (MAX, MAX));
}
