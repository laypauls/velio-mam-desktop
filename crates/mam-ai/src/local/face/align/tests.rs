//! T-face-12~19 - 닮음 변환·워프 (모델 불필요). 분류: Happy / Boundary / Validation.

use image::{Rgb, RgbImage};

use super::*;

fn near(a: [f32; 2], b: [f32; 2], eps: f32) -> bool {
    (a[0] - b[0]).abs() < eps && (a[1] - b[1]).abs() < eps
}

/// 기준점을 (angle, scale, t) 로 변환한 가짜 검출 랜드마크.
fn transformed(angle: f64, scale: f64, tx: f64, ty: f64) -> [[f32; 2]; 5] {
    let (a, b) = (scale * angle.cos(), scale * angle.sin());
    let mut out = [[0f32; 2]; 5];
    for (o, p) in out.iter_mut().zip(REFERENCE_LANDMARKS) {
        let (x, y) = (p[0] as f64, p[1] as f64);
        *o = [(a * x - b * y + tx) as f32, (b * x + a * y + ty) as f32];
    }
    out
}

#[test]
fn t_face_12_identity_when_landmarks_equal_reference() {
    // Act
    let s = estimate_similarity(&REFERENCE_LANDMARKS, &REFERENCE_LANDMARKS).unwrap();
    // Assert
    assert!((s.a - 1.0).abs() < 1e-9 && s.b.abs() < 1e-9);
    assert!(s.tx.abs() < 1e-6 && s.ty.abs() < 1e-6);
}

#[test]
fn t_face_13_recovers_rotation_scale_translation() {
    // Arrange: 기준점을 30도 회전, 2.5배, (100,-40) 이동한 랜드마크
    let src = transformed(30f64.to_radians(), 2.5, 100.0, -40.0);
    // Act: 이 랜드마크를 기준점으로 되돌리는 변환
    let t = estimate_similarity(&src, &REFERENCE_LANDMARKS).unwrap();
    // Assert: 배율 1/2.5, 각도 -30도, 그리고 모든 점이 기준점으로 돌아간다
    assert!((t.scale() - 0.4).abs() < 1e-4);
    assert!((t.b.atan2(t.a).to_degrees() + 30.0).abs() < 1e-2);
    for (s, r) in src.iter().zip(REFERENCE_LANDMARKS) {
        assert!(near(t.apply(*s), r, 1e-2), "{:?} -> {:?}", s, t.apply(*s));
    }
}

#[test]
fn t_face_14_mirrored_landmarks_are_not_fitted_by_reflection() {
    // Arrange: 좌우 반전(x -> 200 - x) 랜드마크는 반사 없이는 정확히 맞출 수 없다
    let mut src = REFERENCE_LANDMARKS;
    src.iter_mut().for_each(|p| p[0] = 200.0 - p[0]);
    // Act
    let t = estimate_similarity(&src, &REFERENCE_LANDMARKS).unwrap();
    // Assert: 변환은 회전+균일 배율뿐이라 잔차가 남는다 (반사 해가 아님)
    let residual: f32 = src
        .iter()
        .zip(REFERENCE_LANDMARKS)
        .map(|(s, r)| {
            let p = t.apply(*s);
            (p[0] - r[0]).hypot(p[1] - r[1])
        })
        .sum();
    assert!(residual > 5.0, "residual {residual}");
}

#[test]
fn t_face_15_degenerate_landmarks_return_none() {
    // 모두 한 점 / NaN / 무한대
    assert!(estimate_similarity(&[[5.0, 5.0]; 5], &REFERENCE_LANDMARKS).is_none());
    let mut nan = REFERENCE_LANDMARKS;
    nan[2][0] = f32::NAN;
    assert!(estimate_similarity(&nan, &REFERENCE_LANDMARKS).is_none());
    let mut inf = REFERENCE_LANDMARKS;
    inf[0][1] = f32::INFINITY;
    assert!(estimate_similarity(&inf, &REFERENCE_LANDMARKS).is_none());
    // align_face 도 같은 입력에서 None (패닉 없음)
    assert!(align_face(&RgbImage::new(50, 50), &[[5.0, 5.0]; 5]).is_none());
}

#[test]
fn t_face_16_invert_round_trips_points_and_rejects_zero_scale() {
    let t = Similarity {
        a: 0.8,
        b: 0.3,
        tx: 12.0,
        ty: -7.0,
    };
    let inv = t.invert().unwrap();
    for p in [[0.0, 0.0], [50.0, 20.0], [-3.0, 99.0]] {
        assert!(near(inv.apply(t.apply(p)), p, 1e-3));
    }
    let zero = Similarity {
        a: 0.0,
        b: 0.0,
        tx: 1.0,
        ty: 1.0,
    };
    assert!(zero.invert().is_none());
}

#[test]
fn t_face_17_warp_identity_copies_pixels_and_fills_outside_with_black() {
    // Arrange: 112x112 그라디언트 + 항등 변환
    let mut img = RgbImage::new(112, 112);
    for (x, y, p) in img.enumerate_pixels_mut() {
        *p = Rgb([x as u8, y as u8, 200]);
    }
    let id = Similarity {
        a: 1.0,
        b: 0.0,
        tx: 0.0,
        ty: 0.0,
    };
    // Act
    let same = warp_aligned(&img, &id).unwrap();
    // 오른쪽으로 56px 이동 -> 왼쪽 56열은 이미지 밖이라 검정
    let shifted = warp_aligned(&img, &Similarity { tx: 56.0, ..id }).unwrap();
    // Assert
    assert_eq!(same, img);
    assert_eq!(*shifted.get_pixel(10, 30), Rgb([0, 0, 0]));
    assert_eq!(*shifted.get_pixel(60, 30), Rgb([4, 30, 200]));
}

#[test]
fn t_face_18_warp_bilinear_interpolates_half_pixel() {
    // Arrange: 가로로 0 -> 100 이 되는 2x1 이미지를 반 화소 이동해 샘플
    let mut img = RgbImage::new(2, 1);
    img.put_pixel(0, 0, Rgb([0, 0, 0]));
    img.put_pixel(1, 0, Rgb([100, 100, 100]));
    // Act: 출력 (0,0) 이 원본 (0.5,0) 을 보게 한다 (dst = src - 0.5)
    let t = Similarity {
        a: 1.0,
        b: 0.0,
        tx: -0.5,
        ty: 0.0,
    };
    let out = warp_aligned(&img, &t).unwrap();
    // Assert
    assert_eq!(*out.get_pixel(0, 0), Rgb([50, 50, 50]));
}

#[test]
fn t_face_19_align_face_produces_112_square_and_maps_eyes_to_reference() {
    // Arrange: 큰 이미지 안에서 기울어진 얼굴 랜드마크 + 눈 위치에 흰 점
    let lm = transformed(15f64.to_radians(), 3.0, 200.0, 100.0);
    let mut img = RgbImage::from_pixel(600, 400, Rgb([0, 0, 0]));
    for p in &lm[..2] {
        for dy in -3i32..=3 {
            for dx in -3i32..=3 {
                img.put_pixel(
                    (p[0] as i32 + dx) as u32,
                    (p[1] as i32 + dy) as u32,
                    Rgb([255, 255, 255]),
                );
            }
        }
    }
    // Act
    let out = align_face(&img, &lm).unwrap();
    // Assert: 정렬 결과의 기준 눈 위치(38,52 / 74,52) 가 밝다
    assert_eq!(out.dimensions(), (ALIGN_SIZE, ALIGN_SIZE));
    assert!(out.get_pixel(38, 52)[0] > 200);
    assert!(out.get_pixel(74, 52)[0] > 200);
    assert!(out.get_pixel(56, 100)[0] < 50);
}

#[test]
fn t_face_19_center_crop_boundaries() {
    let img = RgbImage::from_pixel(250, 250, Rgb([9, 9, 9]));
    assert_eq!(center_crop(&img, 0.5).unwrap().dimensions(), (112, 112));
    assert!(center_crop(&RgbImage::new(0, 0), 0.5).is_none());
    // 비율은 0.05..1 로 제한된다 (패닉 없음)
    assert!(center_crop(&img, 5.0).is_some());
}
