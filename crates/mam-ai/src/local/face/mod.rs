//! 로컬 얼굴 검출·인식. 앱 진입점은 [`FaceEngine`] (검출 -> 크기 필터 -> 정렬 -> 임베딩 + 얼굴 조각).
//!
//! - [`FaceDetector`] : YuNet (OpenCV Zoo) — 얼굴 상자 + 5점 랜드마크
//! - [`align`] : 5점 랜드마크 -> 112x112 정렬 얼굴 (닮음 변환 + 쌍선형 워프)
//! - [`FaceEngine`] : 위 셋을 묶은 앱용 진입점
//! - [`FaceEmbedder`] : SFace (OpenCV Zoo) — 정렬 얼굴 -> 128차원 단위 벡터, 거리는 코사인
//!
//! 모델 파일은 읽기만 하며 네트워크를 쓰지 않는다. 입력 이미지는 호출자가 디코딩해 넘긴다.

pub mod align;
mod detect;
mod embed;
pub mod gate;
mod pipeline;

pub use detect::{
    DetectConfig, FaceDetector, LevelOutputs, Prepared, decode_level, iou, nms, preprocess,
};
pub use embed::{FaceEmbedder, SFACE_DIM, SFACE_MODEL_ID, cosine};
pub use pipeline::{
    CROP_EDGE, EngineConfig, FaceEngine, FaceHit, MAX_FACES_PER_FRAME, MIN_FACE_PX, crop_face,
    select_faces,
};

/// 벡터와 함께 저장하는 모델 식별자 (모델 교체 시 새 인덱스를 만든다).
pub const YUNET_MODEL_ID: &str = "yunet-2026may";

/// 검출된 얼굴 하나. 좌표는 입력 이미지 픽셀 단위(소수).
///
/// 랜드마크 순서: 오른쪽 눈, 왼쪽 눈, 코끝, 오른쪽 입꼬리, 왼쪽 입꼬리
/// (OpenCV 기준 - "오른쪽/왼쪽"은 사진 속 인물 기준이라 화면에서는 왼쪽/오른쪽 순서로 나온다).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FaceDet {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub score: f32,
    pub landmarks: [[f32; 2]; 5],
}

impl FaceDet {
    pub fn area(&self) -> f32 {
        self.w.max(0.0) * self.h.max(0.0)
    }

    pub fn center(&self) -> [f32; 2] {
        [self.x + self.w / 2.0, self.y + self.h / 2.0]
    }
}
