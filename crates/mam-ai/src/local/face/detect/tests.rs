//! T-face-01~12 - YuNet 전처리·decode·NMS (모델 불필요). 분류: Happy / Boundary / Validation.

use image::{Rgb, RgbImage};

use super::*;

fn det(x: f32, y: f32, w: f32, h: f32, score: f32) -> FaceDet {
    FaceDet {
        x,
        y,
        w,
        h,
        score,
        landmarks: [[0.0; 2]; 5],
    }
}

/// stride 32, 64x64 패딩 -> 2x2 격자. 지정한 칸만 cls/obj 를 채운다.
struct Grid {
    cls: Vec<f32>,
    obj: Vec<f32>,
    bbox: Vec<f32>,
    kps: Vec<f32>,
}

impl Grid {
    fn new(n: usize) -> Self {
        Self {
            cls: vec![0.0; n],
            obj: vec![0.0; n],
            bbox: vec![0.0; 4 * n],
            kps: vec![0.0; 10 * n],
        }
    }
    fn level(&self) -> LevelOutputs<'_> {
        LevelOutputs {
            cls: &self.cls,
            obj: &self.obj,
            bbox: &self.bbox,
            kps: &self.kps,
        }
    }
}

// ---------- preprocess ----------

#[test]
fn t_face_01_preprocess_is_bgr_raw_and_zero_padded_to_32() {
    // Arrange: 40x20 단색 RGB(10,20,30)
    let img = RgbImage::from_pixel(40, 20, Rgb([10, 20, 30]));
    // Act
    let p = preprocess(&img, 0).unwrap();
    // Assert: 64x32 로 패딩, 채널 순서 B,G,R, 값은 0..255 그대로
    assert_eq!((p.pad_w, p.pad_h), (64, 32));
    assert_eq!(p.tensor.len(), 3 * 64 * 32);
    assert_eq!(p.scale, 1.0);
    let plane = 64 * 32;
    assert_eq!(p.tensor[0], 30.0); // B
    assert_eq!(p.tensor[plane], 20.0); // G
    assert_eq!(p.tensor[2 * plane], 10.0); // R
    // 패딩 영역(오른쪽·아래)은 0
    assert_eq!(p.tensor[39 + 19 * 64], 30.0);
    assert_eq!(p.tensor[40], 0.0);
    assert_eq!(p.tensor[20 * 64], 0.0);
}

#[test]
fn t_face_02_preprocess_downscales_only_when_longer_than_limit() {
    // Arrange / Act
    let big = preprocess(&RgbImage::new(2000, 1000), 1000).unwrap();
    let small = preprocess(&RgbImage::new(300, 200), 1000).unwrap();
    // Assert: 큰 이미지는 긴 변 1000 으로 줄고(배율 0.5), 작은 이미지는 키우지 않는다
    assert_eq!((big.pad_w, big.pad_h), (1024, 512));
    assert!((big.scale - 0.5).abs() < 1e-6);
    assert_eq!((small.pad_w, small.pad_h), (320, 224));
    assert_eq!(small.scale, 1.0);
}

#[test]
fn t_face_03_preprocess_exact_multiple_gets_no_padding_and_empty_image_is_rejected() {
    // Boundary: 이미 32 의 배수, 1x1
    let p = preprocess(&RgbImage::new(64, 32), 0).unwrap();
    assert_eq!((p.pad_w, p.pad_h), (64, 32));
    let one = preprocess(&RgbImage::new(1, 1), 0).unwrap();
    assert_eq!((one.pad_w, one.pad_h), (32, 32));
    // Validation: 빈 이미지
    assert!(matches!(
        preprocess(&RgbImage::new(0, 10), 0),
        Err(AiError::InvalidInput(_))
    ));
}

// ---------- decode ----------

#[test]
fn t_face_04_decode_reads_bbox_score_and_landmarks_from_grid_cell() {
    // Arrange: 2x2 격자(stride 32), 칸 (r=1, c=0) = idx 2 에 얼굴
    let mut g = Grid::new(4);
    g.cls[2] = 0.81;
    g.obj[2] = 1.0;
    g.bbox[8..12].copy_from_slice(&[0.5, 0.25, 2f32.ln(), 3f32.ln()]);
    g.kps[20..30].copy_from_slice(&[0.0, 0.0, 1.0, 0.0, 0.0, 1.0, -1.0, 0.0, 0.0, -1.0]);
    // Act
    let out = decode_level(32, 64, 64, &g.level(), 0.6).unwrap();
    // Assert: cx=(0+0.5)*32=16, cy=(1+0.25)*32=40, w=2*32=64, h=3*32=96
    assert_eq!(out.len(), 1);
    let d = &out[0];
    assert!((d.score - 0.9).abs() < 1e-6, "sqrt(0.81*1)");
    assert!((d.x - (16.0 - 32.0)).abs() < 1e-3 && (d.y - (40.0 - 48.0)).abs() < 1e-3);
    assert!((d.w - 64.0).abs() < 1e-3 && (d.h - 96.0).abs() < 1e-3);
    // kps n: x=(k+c)*s, y=(k+r)*s -> 첫 점 (0,32), 둘째 (32,32), 넷째 (-32,32)
    assert_eq!(d.landmarks[0], [0.0, 32.0]);
    assert_eq!(d.landmarks[1], [32.0, 32.0]);
    assert_eq!(d.landmarks[3], [-32.0, 32.0]);
}

#[test]
fn t_face_05_decode_zero_faces_and_threshold_boundary() {
    // Boundary: 모두 0 -> 0개. 점수가 하한과 정확히 같으면 포함, 아래면 제외
    let g = Grid::new(4);
    assert!(
        decode_level(32, 64, 64, &g.level(), 0.6)
            .unwrap()
            .is_empty()
    );
    let mut g = Grid::new(4);
    g.cls[0] = 0.25;
    g.obj[0] = 1.0; // score 0.5
    assert_eq!(decode_level(32, 64, 64, &g.level(), 0.5).unwrap().len(), 1);
    assert!(
        decode_level(32, 64, 64, &g.level(), 0.51)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn t_face_06_decode_clamps_scores_and_drops_non_finite_boxes() {
    // cls/obj 는 0..1 로 자른 뒤 곱한다 (OpenCV 와 동일): 2.0 -> 1.0, -1 -> 0
    let mut g = Grid::new(4);
    g.cls[0] = 2.0;
    g.obj[0] = 1.5;
    g.cls[1] = -1.0;
    g.obj[1] = 1.0;
    let out = decode_level(32, 64, 64, &g.level(), 0.9).unwrap();
    assert_eq!(out.len(), 1);
    assert!((out[0].score - 1.0).abs() < 1e-6);
    // NaN 점수, 무한대 상자(exp 폭주)는 버린다
    let mut g = Grid::new(4);
    g.cls[0] = f32::NAN;
    g.obj[0] = 1.0;
    g.cls[1] = 1.0;
    g.obj[1] = 1.0;
    g.bbox[4 + 2] = 1000.0; // exp(1000) = inf
    assert!(
        decode_level(32, 64, 64, &g.level(), 0.1)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn t_face_07_decode_rejects_mismatched_output_lengths_and_bad_padding() {
    // Validation: 앵커 수 불일치(고정 입력 모델에 다른 크기를 줬을 때) / 32 배수가 아닌 패딩
    let g = Grid::new(4);
    assert!(matches!(
        decode_level(32, 96, 64, &g.level(), 0.5),
        Err(AiError::ModelOutput(_))
    ));
    assert!(matches!(
        decode_level(32, 65, 64, &g.level(), 0.5),
        Err(AiError::InvalidInput(_))
    ));
    assert!(matches!(
        decode_level(0, 64, 64, &g.level(), 0.5),
        Err(AiError::InvalidInput(_))
    ));
}

// ---------- iou / nms ----------

#[test]
fn t_face_08_iou_identical_disjoint_and_zero_area() {
    let a = det(0.0, 0.0, 10.0, 10.0, 0.9);
    assert!((iou(&a, &a) - 1.0).abs() < 1e-6);
    assert_eq!(iou(&a, &det(20.0, 20.0, 5.0, 5.0, 0.9)), 0.0);
    // 반만 겹침: inter 50, union 150
    assert!((iou(&a, &det(5.0, 0.0, 10.0, 10.0, 0.9)) - 1.0 / 3.0).abs() < 1e-6);
    // 넓이 0 상자는 0 (0 나눗셈 없음)
    let z = det(1.0, 1.0, 0.0, 0.0, 0.9);
    assert_eq!(iou(&z, &z), 0.0);
}

#[test]
fn t_face_09_nms_keeps_best_of_overlapping_and_both_of_distinct() {
    // Arrange: 거의 같은 두 상자(점수 다름) + 멀리 떨어진 상자
    let dets = vec![
        det(0.0, 0.0, 10.0, 10.0, 0.7),
        det(1.0, 0.0, 10.0, 10.0, 0.95),
        det(100.0, 100.0, 10.0, 10.0, 0.8),
    ];
    // Act
    let kept = nms(dets, 0.3);
    // Assert: 점수 내림차순, 겹친 쪽은 높은 점수만 남는다
    assert_eq!(kept.len(), 2);
    assert_eq!(kept[0].score, 0.95);
    assert_eq!(kept[1].score, 0.8);
}

#[test]
fn t_face_10_nms_threshold_boundary_and_empty_input() {
    assert!(nms(Vec::new(), 0.3).is_empty());
    // IoU 가 정확히 임계값이면 유지(초과일 때만 제거): IoU = 1/3
    let pair = vec![
        det(0.0, 0.0, 10.0, 10.0, 0.9),
        det(5.0, 0.0, 10.0, 10.0, 0.8),
    ];
    assert_eq!(nms(pair.clone(), 1.0 / 3.0 + 1e-4).len(), 2);
    assert_eq!(nms(pair, 0.3).len(), 1);
}

#[test]
fn t_face_11_detect_missing_model_is_reported_not_panicking() {
    let dir = tempfile::tempdir().unwrap();
    let r = FaceDetector::load(&dir.path().join("nope.onnx"), 1);
    assert!(matches!(r, Err(AiError::ModelMissing { .. })));
    let bad = dir.path().join("bad.onnx");
    std::fs::write(&bad, b"not an onnx model").unwrap();
    assert!(matches!(FaceDetector::load(&bad, 1), Err(AiError::Onnx(_))));
}
