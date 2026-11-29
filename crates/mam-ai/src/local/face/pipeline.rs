//! 검출 -> 품질 관문([`super::gate`]) -> 정렬 -> 임베딩을 한 번에 묶은 앱용 진입점.
//!
//! 입력 이미지는 호출자가 **긴 변 1280 이하로 이미 줄여** 넘긴다 (디코딩·축소는 `mam-media`, 원본은 읽기만).
//! 그러면 검출기 안의 `image` 축소(P0 병목 ~45 ms)가 일어나지 않는다. 결과 좌표는 입력 이미지 기준이며 0..1 로 정규화해 함께 돌려준다.

use image::RgbImage;
use image::imageops::{self, FilterType};

use super::align::align_face;
use super::gate::{
    MIN_DET_SCORE, MIN_FACE_WIDTH_PX, RejectStats, check_crop, check_geometry, crop_stats,
    quality_score,
};
use super::{DetectConfig, FaceDet, FaceDetector, FaceEmbedder};
use crate::error::Result;

/// 입력 이미지에서 이보다 좁은 얼굴(px)은 저장하지 않는다 (관문 [`MIN_FACE_WIDTH_PX`] 와 같은 값).
pub const MIN_FACE_PX: f32 = MIN_FACE_WIDTH_PX;
/// 프레임 하나에서 임베딩하는 얼굴 수 상한 (점수 순). 군중 사진에서 추론 시간이 폭주하지 않게 한다.
pub const MAX_FACES_PER_FRAME: usize = 64;
/// 얼굴 조각 한 변(px).
pub const CROP_EDGE: u32 = 128;
/// 얼굴 조각 여백 배율 (상자 긴 변 기준).
const CROP_MARGIN: f32 = 1.5;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EngineConfig {
    pub detect: DetectConfig,
    pub min_face_px: f32,
    /// 관문의 최소 검출 점수 (검출기 하한 `detect.score_threshold` 0.7 과 별개)
    pub min_det_score: f32,
    pub max_faces: usize,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            detect: DetectConfig::default(),
            min_face_px: MIN_FACE_PX,
            min_det_score: MIN_DET_SCORE,
            max_faces: MAX_FACES_PER_FRAME,
        }
    }
}

/// 얼굴 하나의 결과.
#[derive(Debug, Clone)]
pub struct FaceHit {
    /// 입력 이미지 기준 0..1 정규화 상자 (x, y, w, h) — 이미지 밖으로 나간 부분은 잘라 낸다.
    pub bbox: [f32; 4],
    pub det_score: f32,
    /// 0..1 — 크기·정면·선명도·검출 점수의 가중 합 ([`super::gate::quality_score`]).
    pub quality: f32,
    /// 128 차원 단위 벡터.
    pub embedding: Vec<f32>,
    /// 상자 + 여백을 `CROP_EDGE` 정사각형으로 잘라 줄인 조각.
    pub crop: RgbImage,
}

pub struct FaceEngine {
    detector: FaceDetector,
    embedder: FaceEmbedder,
}

impl FaceEngine {
    pub fn load(
        detect_model: &std::path::Path,
        embed_model: &std::path::Path,
        threads: usize,
    ) -> Result<Self> {
        Ok(Self {
            detector: FaceDetector::load(detect_model, threads)?,
            embedder: FaceEmbedder::load(embed_model, threads)?,
        })
    }

    /// 관문을 통과한 얼굴을 점수 내림차순으로 돌려준다. 임베딩에 실패한 얼굴(랜드마크 퇴화)은 건너뛴다. 얼굴이 없으면 빈 벡터.
    pub fn analyze(&self, img: &RgbImage, cfg: &EngineConfig) -> Result<Vec<FaceHit>> {
        Ok(self.analyze_detailed(img, cfg)?.0)
    }

    /// [`Self::analyze`] + 관문이 거른 얼굴의 사유별 개수 (측정·진단용).
    pub fn analyze_detailed(
        &self,
        img: &RgbImage,
        cfg: &EngineConfig,
    ) -> Result<(Vec<FaceHit>, RejectStats)> {
        let dets = self.detector.detect(img, &cfg.detect)?;
        let mut stats = RejectStats::default();
        let mut hits = Vec::new();
        // 싼 검사(크기·점수·정면)를 모든 검출에 먼저 하고, 통과한 것만 상한까지 정렬·임베딩한다
        let mut passed = Vec::new();
        for det in dets {
            match check_geometry(&det, cfg.min_face_px, cfg.min_det_score) {
                Ok(f) => passed.push((det, f)),
                Err(r) => stats.add(r),
            }
        }
        passed.truncate(cfg.max_faces);
        for (det, frontal) in passed {
            let Some(aligned) = align_face(img, &det.landmarks) else {
                continue;
            };
            let (lap, luma) = crop_stats(&aligned);
            if let Err(r) = check_crop(lap, luma) {
                stats.add(r);
                continue;
            }
            let Ok(embedding) = self.embedder.embed_aligned(&aligned) else {
                continue;
            };
            let quality = quality_score(&det, frontal, lap);
            hits.push(hit_of(img, &det, embedding, quality));
        }
        Ok((hits, stats))
    }
}

/// 크기 필터 + 상한 (입력은 점수 내림차순). 검출 결과를 그대로 신뢰하지 않고 여기서 한 번 더 거른다.
pub fn select_faces(dets: Vec<FaceDet>, cfg: &EngineConfig) -> Vec<FaceDet> {
    dets.into_iter()
        .filter(|d| d.w >= cfg.min_face_px && d.h > 0.0)
        .take(cfg.max_faces)
        .collect()
}

fn hit_of(img: &RgbImage, det: &FaceDet, embedding: Vec<f32>, quality: f32) -> FaceHit {
    let (w, h) = (img.width() as f32, img.height() as f32);
    let x0 = det.x.clamp(0.0, w);
    let y0 = det.y.clamp(0.0, h);
    let x1 = (det.x + det.w).clamp(0.0, w);
    let y1 = (det.y + det.h).clamp(0.0, h);
    FaceHit {
        bbox: [x0 / w, y0 / h, (x1 - x0) / w, (y1 - y0) / h],
        det_score: det.score,
        quality,
        embedding,
        crop: crop_face(img, det),
    }
}

/// 상자 중심 기준 정사각형(변 = 긴 변 × 1.5, 이미지 안으로 밀어 넣음)을 잘라 `CROP_EDGE` 로 줄인다.
pub fn crop_face(img: &RgbImage, det: &FaceDet) -> RgbImage {
    let (iw, ih) = (img.width(), img.height());
    let side = (det.w.max(det.h) * CROP_MARGIN)
        .round()
        .clamp(1.0, iw.min(ih) as f32) as u32;
    let [cx, cy] = det.center();
    let x = ((cx - side as f32 / 2.0).round().max(0.0) as u32).min(iw - side);
    let y = ((cy - side as f32 / 2.0).round().max(0.0) as u32).min(ih - side);
    let region = imageops::crop_imm(img, x, y, side, side).to_image();
    imageops::resize(&region, CROP_EDGE, CROP_EDGE, FilterType::Triangle)
}

#[cfg(test)]
mod tests {
    //! 분류: Boundary (경계·상한) / Business rule (작은 얼굴 제외)
    use super::*;

    fn det(x: f32, w: f32, score: f32) -> FaceDet {
        FaceDet {
            x,
            y: 10.0,
            w,
            h: w,
            score,
            landmarks: [[0.0; 2]; 5],
        }
    }

    #[test]
    fn t_face_40_select_drops_faces_narrower_than_the_minimum_and_caps_the_count() {
        // Arrange
        let cfg = EngineConfig {
            max_faces: 2,
            ..EngineConfig::default()
        };
        let dets = vec![
            det(0.0, 60.0, 0.99),
            det(50.0, 47.9, 0.95),
            det(100.0, 48.0, 0.9),
            det(150.0, 30.0, 0.8),
        ];

        // Act
        let kept = select_faces(dets, &cfg);

        // Assert: 47.9px 는 버리고 48px(경계)는 남기며 상한 2 에서 자른다
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].w, 60.0);
        assert_eq!(kept[1].w, 48.0);
    }

    #[test]
    fn t_face_41_crop_is_square_edge_sized_and_stays_inside_the_image() {
        // Arrange: 이미지 구석에 붙은 얼굴 / 이미지보다 큰 여백
        let img = RgbImage::from_pixel(200, 120, image::Rgb([9, 9, 9]));
        let corner = det(0.0, 40.0, 0.9);
        let huge = FaceDet {
            h: 300.0,
            w: 300.0,
            ..det(-50.0, 300.0, 0.9)
        };

        // Act
        let (a, b) = (crop_face(&img, &corner), crop_face(&img, &huge));

        // Assert
        assert_eq!(a.dimensions(), (CROP_EDGE, CROP_EDGE));
        assert_eq!(b.dimensions(), (CROP_EDGE, CROP_EDGE));
    }

    #[test]
    fn t_face_42_hit_bbox_is_normalized_and_clamped_to_the_image() {
        // Arrange: 왼쪽·위로 삐져나간 상자
        let img = RgbImage::from_pixel(100, 50, image::Rgb([0, 0, 0]));
        let d = FaceDet {
            x: -10.0,
            y: -5.0,
            w: 60.0,
            h: 30.0,
            score: 0.9,
            landmarks: [[0.0; 2]; 5],
        };

        // Act
        let hit = hit_of(&img, &d, vec![1.0], 0.7);

        // Assert
        assert_eq!(hit.bbox, [0.0, 0.0, 0.5, 0.5]);
        assert_eq!(hit.quality, 0.7);
    }
}
