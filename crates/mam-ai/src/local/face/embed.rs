//! SFace 얼굴 임베딩 (ONNX `data[1,3,112,112]` -> `fc1[1,128]`).
//!
//! 입력은 정렬된 112x112 얼굴을 **RGB 0..255 그대로** 넣는다 (OpenCV `blobFromImage(swapRB=true)`, 평균·스케일 없음).
//! 출력은 L2 정규화해 돌려주며 거리 함수는 코사인(내적)이다. OpenCV 의 동일인 판정 기준은 코사인 0.363.

use std::path::Path;
use std::sync::Mutex;

use image::RgbImage;
use ort::session::Session;
use ort::value::Tensor;

use super::FaceDet;
use super::align::{ALIGN_SIZE, align_face};
use crate::error::{AiError, Result};
use crate::local::runtime::build_session;

pub const SFACE_DIM: usize = 128;
/// 벡터와 함께 저장하는 모델 식별자. fp32 와 int8 은 벡터 공간이 달라 섞지 않는다 (int8 은 별도 ID 를 쓸 것).
pub const SFACE_MODEL_ID: &str = "sface-2021dec";

pub struct FaceEmbedder {
    session: Mutex<Session>,
}

impl FaceEmbedder {
    pub fn load(model: &Path, threads: usize) -> Result<Self> {
        Ok(Self {
            session: Mutex::new(build_session(model, threads)?),
        })
    }

    /// 원본 이미지와 검출 결과로 정렬 + 임베딩. 랜드마크가 퇴화면 `InvalidInput`.
    pub fn embed_face(&self, img: &RgbImage, det: &FaceDet) -> Result<Vec<f32>> {
        let aligned = align_face(img, &det.landmarks)
            .ok_or_else(|| AiError::InvalidInput("degenerate face landmarks".into()))?;
        self.embed_aligned(&aligned)
    }

    /// 정렬된 112x112 얼굴 1개 -> 단위 길이 128차원.
    pub fn embed_aligned(&self, face: &RgbImage) -> Result<Vec<f32>> {
        if face.dimensions() != (ALIGN_SIZE, ALIGN_SIZE) {
            return Err(AiError::InvalidInput(format!(
                "aligned face must be {ALIGN_SIZE}x{ALIGN_SIZE}, got {}x{}",
                face.width(),
                face.height()
            )));
        }
        let size = ALIGN_SIZE as usize;
        let plane = size * size;
        let mut pixels = vec![0f32; 3 * plane];
        for (x, y, px) in face.enumerate_pixels() {
            let i = y as usize * size + x as usize;
            for c in 0..3 {
                pixels[c * plane + i] = px[c] as f32; // RGB 순서
            }
        }
        let input = Tensor::from_array(([1usize, 3, size, size], pixels))?;
        let mut session = self
            .session
            .lock()
            .map_err(|_| AiError::Onnx("session lock poisoned".into()))?;
        let outputs = session.run(ort::inputs!["data" => input])?;
        let (dims, data) = outputs["fc1"].try_extract_tensor::<f32>()?;
        if **dims != [1i64, SFACE_DIM as i64] {
            return Err(AiError::ModelOutput(format!(
                "fc1 shape {:?}, expected [1, {SFACE_DIM}]",
                &**dims
            )));
        }
        let mut v = data.to_vec();
        let norm2: f32 = v.iter().map(|x| x * x).sum();
        if !norm2.is_finite() || norm2 <= f32::MIN_POSITIVE {
            return Err(AiError::ModelOutput(
                "embedding is zero or not finite".into(),
            ));
        }
        let inv = norm2.sqrt().recip();
        v.iter_mut().for_each(|x| *x *= inv);
        Ok(v)
    }
}

/// 두 벡터의 코사인 유사도 (단위 벡터면 내적). 길이가 다르거나 비어 있거나 영벡터면 0.
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let (mut dot, mut na, mut nb) = (0f32, 0f32, 0f32);
    for (x, y) in a.iter().zip(b) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    let d = (na * nb).sqrt();
    if d.is_finite() && d > 0.0 {
        dot / d
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn t_face_20_cosine_happy_and_boundary() {
        // Arrange / Act / Assert
        assert!((cosine(&[1.0, 0.0], &[1.0, 0.0]) - 1.0).abs() < 1e-6);
        assert!(cosine(&[1.0, 0.0], &[0.0, 1.0]).abs() < 1e-6);
        assert!((cosine(&[1.0, 0.0], &[-2.0, 0.0]) + 1.0).abs() < 1e-6);
        // 경계: 빈 벡터, 길이 불일치, 영벡터는 0
        assert_eq!(cosine(&[], &[]), 0.0);
        assert_eq!(cosine(&[1.0], &[1.0, 2.0]), 0.0);
        assert_eq!(cosine(&[0.0, 0.0], &[1.0, 1.0]), 0.0);
    }
}
