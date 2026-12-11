//! T-face-30~32 - 얼굴 검출·인식 (실제 모델). 분류: Happy / Boundary / Validation / Business rule.
//!
//! 모델 파일이 필요한 시험은 `MAM_AI_TEST_FACE_MODELS`(`yunet_2026may.onnx`, `sface_2021dec.onnx`, `sface_2021dec_int8.onnx`
//! 가 있는 폴더)가 없으면 사유를 출력하고 건너뛴다. 실제 얼굴 사진은 저장소에 없다 - 얼굴 시험은 `MAM_AI_TEST_LFW`
//! (LFW 압축을 푼 `lfw` 폴더)가 있을 때만 실행한다.

use std::path::{Path, PathBuf};

use image::{Rgb, RgbImage};
use mam_ai::AiError;
use mam_ai::local::face::align::ALIGN_SIZE;
use mam_ai::local::face::{DetectConfig, FaceDet, FaceDetector, FaceEmbedder, SFACE_DIM, cosine};

fn env_dir(var: &str, test: &str) -> Option<PathBuf> {
    let dir = std::env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_dir());
    if dir.is_none() {
        println!("SKIP {test}: {var} not set");
    }
    dir
}

fn models(test: &str) -> Option<PathBuf> {
    env_dir("MAM_AI_TEST_FACE_MODELS", test)
}

fn noise(seed: u32) -> RgbImage {
    let mut s = seed.wrapping_mul(2_654_435_761).wrapping_add(1);
    RgbImage::from_fn(ALIGN_SIZE, ALIGN_SIZE, |_, _| {
        s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        Rgb([(s >> 8) as u8, (s >> 16) as u8, (s >> 24) as u8])
    })
}

#[test]
fn t_face_30_blank_and_tiny_images_have_zero_faces() {
    let Some(dir) = models("t_face_30") else {
        return;
    };
    let det = FaceDetector::load(&dir.join("yunet_2026may.onnx"), 2).unwrap();
    let cfg = DetectConfig::default();
    // 단색 / 1x1 / 가로로 아주 긴 이미지 (동적 입력 모델이라 어떤 크기든 실행된다)
    for img in [
        RgbImage::from_pixel(640, 480, Rgb([128, 128, 128])),
        RgbImage::from_pixel(1, 1, Rgb([0, 0, 0])),
        RgbImage::from_pixel(2000, 40, Rgb([200, 10, 10])),
    ] {
        assert!(det.detect(&img, &cfg).unwrap().is_empty());
    }
    assert!(matches!(
        det.detect(&RgbImage::new(0, 0), &cfg),
        Err(AiError::InvalidInput(_))
    ));
}

#[test]
fn t_face_31_embedding_is_unit_deterministic_and_validates_input() {
    let Some(dir) = models("t_face_31") else {
        return;
    };
    for file in ["sface_2021dec.onnx", "sface_2021dec_int8.onnx"] {
        let emb = FaceEmbedder::load(&dir.join(file), 2).unwrap();
        let (a, b) = (noise(1), noise(2));
        let (va, va2, vb) = (
            emb.embed_aligned(&a).unwrap(),
            emb.embed_aligned(&a).unwrap(),
            emb.embed_aligned(&b).unwrap(),
        );
        assert_eq!(va.len(), SFACE_DIM, "{file}");
        assert!((cosine(&va, &va) - 1.0).abs() < 1e-5);
        assert!((va.iter().map(|x| x * x).sum::<f32>() - 1.0).abs() < 1e-4);
        assert!(cosine(&va, &va2) > 0.99999, "same input, same vector");
        assert!(cosine(&va, &vb) < 0.99, "different inputs differ");
        // 112x112 가 아니면 오류, 퇴화 랜드마크도 오류 (패닉 없음)
        assert!(matches!(
            emb.embed_aligned(&RgbImage::new(111, 112)),
            Err(AiError::InvalidInput(_))
        ));
        let degenerate = FaceDet {
            x: 0.0,
            y: 0.0,
            w: 10.0,
            h: 10.0,
            score: 1.0,
            landmarks: [[3.0, 3.0]; 5],
        };
        assert!(matches!(
            emb.embed_face(&noise(3), &degenerate),
            Err(AiError::InvalidInput(_))
        ));
    }
}

fn lfw_image(root: &Path, name: &str, idx: u32) -> PathBuf {
    root.join(name).join(format!("{name}_{idx:04}.jpg"))
}

#[test]
fn t_face_32_same_person_is_closer_than_different_person_and_original_is_untouched() {
    let (Some(dir), Some(lfw)) = (models("t_face_32"), env_dir("MAM_AI_TEST_LFW", "t_face_32"))
    else {
        return;
    };
    let det = FaceDetector::load(&dir.join("yunet_2026may.onnx"), 2).unwrap();
    let cfg = DetectConfig {
        max_long_edge: 0,
        ..DetectConfig::default()
    };
    let paths = [
        lfw_image(&lfw, "Colin_Powell", 1),
        lfw_image(&lfw, "Colin_Powell", 2),
        lfw_image(&lfw, "Tony_Blair", 1),
    ];
    let before: Vec<(Vec<u8>, _)> = paths
        .iter()
        .map(|p| {
            (
                std::fs::read(p).unwrap(),
                std::fs::metadata(p).unwrap().modified().unwrap(),
            )
        })
        .collect();
    let imgs: Vec<RgbImage> = paths
        .iter()
        .map(|p| image::open(p).unwrap().to_rgb8())
        .collect();
    let faces: Vec<FaceDet> = imgs
        .iter()
        .map(|i| {
            let d = det.detect(i, &cfg).unwrap();
            // 배경 인물이 함께 잡힐 수 있어 가장 큰 얼굴(= 사진의 주인공)을 쓴다
            *d.iter()
                .max_by(|a, b| a.area().total_cmp(&b.area()))
                .expect("a face in each LFW portrait")
        })
        .collect();
    for file in ["sface_2021dec.onnx", "sface_2021dec_int8.onnx"] {
        let emb = FaceEmbedder::load(&dir.join(file), 2).unwrap();
        let v: Vec<Vec<f32>> = imgs
            .iter()
            .zip(&faces)
            .map(|(i, f)| emb.embed_face(i, f).unwrap())
            .collect();
        let (same, diff) = (cosine(&v[0], &v[1]), cosine(&v[0], &v[2]));
        assert!(same > 0.363, "{file}: same person cosine {same}");
        assert!(diff < 0.363, "{file}: different person cosine {diff}");
    }
    for (p, (bytes, mtime)) in paths.iter().zip(before) {
        assert_eq!(std::fs::read(p).unwrap(), bytes);
        assert_eq!(std::fs::metadata(p).unwrap().modified().unwrap(), mtime);
    }
}

#[test]
fn t_face_44_engine_returns_no_faces_for_blank_images_and_reports_missing_models() {
    let Some(dir) = models("t_face_44") else {
        return;
    };
    let engine = mam_ai::local::face::FaceEngine::load(
        &dir.join("yunet_2026may.onnx"),
        &dir.join("sface_2021dec.onnx"),
        2,
    )
    .unwrap();
    let cfg = mam_ai::local::face::EngineConfig::default();
    assert!(
        engine
            .analyze(&RgbImage::from_pixel(640, 480, Rgb([90, 90, 90])), &cfg)
            .unwrap()
            .is_empty()
    );
    let missing = mam_ai::local::face::FaceEngine::load(
        &dir.join("nope.onnx"),
        &dir.join("sface_2021dec.onnx"),
        1,
    );
    assert!(matches!(missing, Err(AiError::ModelMissing { .. })));
}
