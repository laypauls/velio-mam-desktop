//! 얼굴 품질 관문 — 믿을 수 없는 얼굴은 **저장하지 않는다** (조각도 만들지 않는다).
//!
//! 배경: SFace 는 정면 사진(LFW)으로 평가돼 정확하지만, 영화·영상의 뒤통수·옆모습·작고 흐리고 어두운 얼굴은 임베딩 공간의 한 영역으로
//! 몰려 서로 다른 사람이 한 인물로 묶인다 (실앱 스모크: 69편에서 온 116개 얼굴이 한 인물). 그래서 저장 전에 아래를 모두 통과해야 한다.
//!
//! 1. 크기: 분석 입력(긴 변 1280) 기준 얼굴 폭 ≥ [`MIN_FACE_WIDTH_PX`] (48 px)
//! 2. 검출 점수 ≥ [`MIN_DET_SCORE`] (0.85)
//! 3. 정면: 두 눈·코가 상자 안, 코 x 가 두 눈 x 사이(양끝 [`NOSE_MARGIN`] 제외), 눈 사이 거리 / 상자 폭 ≥ [`MIN_EYE_RATIO`],
//!    눈을 잇는 선의 기울기 ≤ [`MAX_ROLL_DEG`]
//! 4. 정렬된 112x112 조각의 선명도(라플라시안 분산) ≥ [`MIN_LAPLACIAN_VAR`], 평균 밝기 [`MIN_LUMA`]..[`MAX_LUMA`]
//!
//! 통과한 얼굴에는 0..1 `quality` 를 매긴다 ([`quality_score`]). 코어는 `quality >= GROUP_MIN_QUALITY` 인 얼굴만 자동으로 인물에 묶는다
//! (그 아래는 저장되지만 미분류로 남는다). 상수는 합성 시험과 LFW(정면 기준선)로 정했고 **실제 영상 데이터로 다시 맞출 수 있다**.

// `!(x >= min)` 형태는 의도적이다 — NaN 이 어떤 관문도 통과하지 못하게 한다 (시험 T-face-120/122).
#![allow(clippy::neg_cmp_op_on_partial_ord)]

use image::RgbImage;

use super::FaceDet;

/// 분석 입력 기준 최소 얼굴 폭 (px). P0: 검출 한계는 12~16px 였지만 임베딩 신뢰는 훨씬 큰 얼굴부터다.
pub const MIN_FACE_WIDTH_PX: f32 = 48.0;
/// 최소 검출 점수 (`sqrt(cls*obj)`). 기본 검출 하한 0.7 보다 높다.
pub const MIN_DET_SCORE: f32 = 0.85;
/// 눈 사이 거리 / 상자 폭 하한 — 정면 얼굴은 보통 0.4 안팎, 옆모습·뒤통수는 0.25 미만으로 떨어진다.
pub const MIN_EYE_RATIO: f32 = 0.25;
/// 코의 가로 위치 `(코 - 한쪽 눈) / 눈 사이`가 이 값 ~ `1 - 이 값` 밖이면 고개가 많이 돌아간 것이다 (0 이면 "눈 사이"만 요구).
pub const NOSE_MARGIN: f32 = 0.15;
/// 두 눈을 잇는 선의 최대 기울기 (도). 누운 얼굴은 정렬이 불안정하다.
pub const MAX_ROLL_DEG: f32 = 30.0;
/// 정렬된 112x112 회색조의 라플라시안(3x3) 분산 하한 — 흐린 얼굴·심하게 확대된 작은 얼굴을 거른다.
pub const MIN_LAPLACIAN_VAR: f32 = 40.0;
/// 라플라시안 분산이 이 값이면 선명도 점수 1.0.
pub const GOOD_LAPLACIAN_VAR: f32 = 300.0;
/// 정렬 조각 평균 밝기(0..255) 허용 범위 — 너무 어둡거나 하얗게 날아간 얼굴을 거른다.
pub const MIN_LUMA: f32 = 40.0;
pub const MAX_LUMA: f32 = 220.0;
/// 얼굴 폭이 이 값(px) 이상이면 크기 점수 1.0 (SFace 입력 112).
const FULL_SIZE_PX: f32 = 112.0;

/// 거절 사유 (기록·통계용 — 얼굴 내용은 담지 않는다)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reject {
    TooSmall,
    LowScore,
    NotFrontal,
    Blurry,
    BadLight,
}

/// 거절 통계 (프레임·이미지 단위 합산용)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RejectStats {
    pub too_small: usize,
    pub low_score: usize,
    pub not_frontal: usize,
    pub blurry: usize,
    pub bad_light: usize,
}

impl RejectStats {
    pub fn add(&mut self, r: Reject) {
        match r {
            Reject::TooSmall => self.too_small += 1,
            Reject::LowScore => self.low_score += 1,
            Reject::NotFrontal => self.not_frontal += 1,
            Reject::Blurry => self.blurry += 1,
            Reject::BadLight => self.bad_light += 1,
        }
    }

    pub fn total(&self) -> usize {
        self.too_small + self.low_score + self.not_frontal + self.blurry + self.bad_light
    }

    pub fn merge(&mut self, o: &RejectStats) {
        self.too_small += o.too_small;
        self.low_score += o.low_score;
        self.not_frontal += o.not_frontal;
        self.blurry += o.blurry;
        self.bad_light += o.bad_light;
    }
}

/// 기하(크기·점수·정면) 검사를 통과했을 때의 정면 지표 — 품질 점수에 쓴다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frontal {
    /// 눈 사이 거리 / 상자 폭
    pub eye_ratio: f32,
    /// 코의 가로 위치 0..1 (0.5 = 두 눈 한가운데)
    pub nose_t: f32,
}

/// 크기·검출 점수·정면 검사 (정렬·추론 전에 싸게 거른다). 임계값은 인자로 받아 시험·측정에서 바꿀 수 있다.
pub fn check_geometry(det: &FaceDet, min_width: f32, min_score: f32) -> Result<Frontal, Reject> {
    if !(det.w >= min_width) {
        return Err(Reject::TooSmall);
    }
    if !(det.score >= min_score) {
        return Err(Reject::LowScore);
    }
    frontal(det).ok_or(Reject::NotFrontal)
}

/// 랜드마크 순서: 오른쪽 눈(화면 왼쪽), 왼쪽 눈, 코끝, 입꼬리 둘. 정면이 아니면 `None`.
fn frontal(det: &FaceDet) -> Option<Frontal> {
    let [e0, e1, nose, ..] = det.landmarks;
    let (x0, y0, x1, y1) = (det.x, det.y, det.x + det.w, det.y + det.h);
    let inside = |p: [f32; 2]| p[0] >= x0 && p[0] <= x1 && p[1] >= y0 && p[1] <= y1;
    if ![e0, e1, nose].into_iter().all(inside) {
        return None;
    }
    let (left, right) = if e0[0] <= e1[0] { (e0, e1) } else { (e1, e0) };
    let span = right[0] - left[0];
    let eye_dist = ((right[0] - left[0]).powi(2) + (right[1] - left[1]).powi(2)).sqrt();
    let eye_ratio = eye_dist / det.w;
    if !(span > 0.0) || !(eye_ratio >= MIN_EYE_RATIO) {
        return None;
    }
    let nose_t = (nose[0] - left[0]) / span;
    if !(nose_t > NOSE_MARGIN && nose_t < 1.0 - NOSE_MARGIN) {
        return None; // 코가 두 눈 사이(여유 포함)가 아니다 — 옆모습·뒤통수
    }
    let roll = ((right[1] - left[1]).abs()).atan2(span).to_degrees();
    (roll <= MAX_ROLL_DEG).then_some(Frontal { eye_ratio, nose_t })
}

/// 정렬된 얼굴의 (라플라시안 분산, 평균 밝기). 회색조는 Rec.601 가중 평균.
pub fn crop_stats(aligned: &RgbImage) -> (f32, f32) {
    let (w, h) = (aligned.width() as usize, aligned.height() as usize);
    if w < 3 || h < 3 {
        return (0.0, 0.0);
    }
    let gray: Vec<f32> = aligned
        .pixels()
        .map(|p| 0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32)
        .collect();
    let mean = gray.iter().sum::<f32>() / gray.len() as f32;
    let mut lap = Vec::with_capacity((w - 2) * (h - 2));
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let i = y * w + x;
            lap.push(gray[i - w] + gray[i + w] + gray[i - 1] + gray[i + 1] - 4.0 * gray[i]);
        }
    }
    let m = lap.iter().sum::<f32>() / lap.len() as f32;
    let var = lap.iter().map(|v| (v - m).powi(2)).sum::<f32>() / lap.len() as f32;
    (var, mean)
}

/// 선명도·밝기 검사.
pub fn check_crop(lap_var: f32, mean_luma: f32) -> Result<(), Reject> {
    if !(lap_var >= MIN_LAPLACIAN_VAR) {
        return Err(Reject::Blurry);
    }
    if !(MIN_LUMA..=MAX_LUMA).contains(&mean_luma) {
        return Err(Reject::BadLight);
    }
    Ok(())
}

/// 통과한 얼굴의 품질 0..1 — 크기 0.30 + 정면 0.30 + 선명도 0.25 + 검출 점수 0.15.
/// 정면 = 눈 간격 비율(0.4 에서 1.0)과 코 위치(한가운데 1.0, 가장자리 0.0)의 평균.
pub fn quality_score(det: &FaceDet, f: Frontal, lap_var: f32) -> f32 {
    let size = (det.w / FULL_SIZE_PX).clamp(0.0, 1.0);
    let eyes = (f.eye_ratio / 0.4).clamp(0.0, 1.0);
    let yaw = (1.0 - (f.nose_t - 0.5).abs() / 0.5).clamp(0.0, 1.0);
    let sharp = (lap_var / GOOD_LAPLACIAN_VAR).clamp(0.0, 1.0);
    let score = ((det.score - MIN_DET_SCORE) / (1.0 - MIN_DET_SCORE)).clamp(0.0, 1.0);
    (0.30 * size + 0.30 * (0.5 * eyes + 0.5 * yaw) + 0.25 * sharp + 0.15 * score).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    //! 분류: Business rule (각 관문) / Boundary (경계값) / Validation (NaN)
    use image::Rgb;

    use super::*;

    /// 폭 `w` 의 정면 얼굴 (눈 간격 0.4w, 코는 한가운데)
    fn face(w: f32) -> FaceDet {
        let (x, y) = (100.0, 100.0);
        FaceDet {
            x,
            y,
            w,
            h: w * 1.2,
            score: 0.95,
            landmarks: [
                [x + 0.30 * w, y + 0.35 * w],
                [x + 0.70 * w, y + 0.35 * w],
                [x + 0.50 * w, y + 0.60 * w],
                [x + 0.35 * w, y + 0.82 * w],
                [x + 0.65 * w, y + 0.82 * w],
            ],
        }
    }

    fn ok(d: &FaceDet) -> Result<Frontal, Reject> {
        check_geometry(d, MIN_FACE_WIDTH_PX, MIN_DET_SCORE)
    }

    #[test]
    fn t_face_120_frontal_face_passes_and_boundaries_are_inclusive() {
        // Arrange / Act / Assert
        assert!(ok(&face(100.0)).is_ok());
        assert!(ok(&face(MIN_FACE_WIDTH_PX)).is_ok(), "48px 는 통과");
        assert_eq!(ok(&face(47.9)), Err(Reject::TooSmall));
        let mut d = face(100.0);
        d.score = 0.85;
        assert!(ok(&d).is_ok());
        d.score = 0.849;
        assert_eq!(ok(&d), Err(Reject::LowScore));
        d.score = f32::NAN;
        assert_eq!(ok(&d), Err(Reject::LowScore), "NaN 은 통과하지 못한다");
    }

    #[test]
    fn t_face_121_profiles_back_of_head_and_tilted_faces_are_rejected() {
        // 옆모습: 코가 한쪽 눈 바깥쪽 / 눈이 한쪽으로 몰림
        let mut profile = face(100.0);
        profile.landmarks[2][0] = profile.landmarks[0][0] - 5.0; // 코가 눈 밖
        assert_eq!(ok(&profile), Err(Reject::NotFrontal));
        let mut turned = face(100.0);
        turned.landmarks[2][0] = turned.landmarks[1][0] - 3.0; // 코가 오른쪽 눈 바로 옆 (여유 밖)
        assert_eq!(ok(&turned), Err(Reject::NotFrontal));
        // 눈 간격이 상자 폭의 0.25 미만 (뒤통수·심한 측면)
        let mut narrow = face(100.0);
        narrow.landmarks[0][0] = narrow.x + 0.45 * 100.0;
        narrow.landmarks[1][0] = narrow.x + 0.60 * 100.0;
        narrow.landmarks[2][0] = narrow.x + 0.52 * 100.0;
        assert_eq!(ok(&narrow), Err(Reject::NotFrontal));
        // 눈이 상자 밖
        let mut outside = face(100.0);
        outside.landmarks[1][0] = outside.x + 1.2 * 100.0;
        assert_eq!(ok(&outside), Err(Reject::NotFrontal));
        // 기울기: 29° 통과, 35° 거절
        let tilt = |deg: f32| {
            let mut d = face(100.0);
            let dy = 40.0 * deg.to_radians().tan();
            d.landmarks[1][1] = d.landmarks[0][1] + dy;
            d.h = 400.0; // 상자 안에 머물게
            d
        };
        assert!(ok(&tilt(29.0)).is_ok());
        assert_eq!(ok(&tilt(35.0)), Err(Reject::NotFrontal));
        // 눈 순서가 바뀌어도(화면 기준 좌우) 같은 판정
        let mut swapped = face(100.0);
        swapped.landmarks.swap(0, 1);
        assert!(ok(&swapped).is_ok());
    }

    /// 격자 무늬 (선명) / 상자 블러 (흐림) / 단색 밝기
    fn textured(luma: u8) -> RgbImage {
        RgbImage::from_fn(112, 112, |x, y| {
            let v = if (x / 2 + y / 2) % 2 == 0 {
                luma
            } else {
                luma.saturating_sub(60)
            };
            Rgb([v, v, v])
        })
    }

    fn blurred(img: &RgbImage, radius: i32) -> RgbImage {
        RgbImage::from_fn(112, 112, |x, y| {
            let mut sum = [0u32; 3];
            let mut n = 0;
            for dy in -radius..=radius {
                for dx in -radius..=radius {
                    let (px, py) = ((x as i32 + dx).clamp(0, 111), (y as i32 + dy).clamp(0, 111));
                    let p = img.get_pixel(px as u32, py as u32);
                    (0..3).for_each(|c| sum[c] += p[c] as u32);
                    n += 1;
                }
            }
            Rgb([(sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8])
        })
    }

    #[test]
    fn t_face_122_blurred_dark_or_blown_out_crops_are_rejected_and_sharp_ones_pass() {
        // Arrange
        let sharp = textured(180);
        let soft = blurred(&sharp, 3);
        let dark = textured(50);
        let white = textured(255);

        // Act
        let (lap_sharp, luma_sharp) = crop_stats(&sharp);
        let (lap_soft, _) = crop_stats(&soft);
        let (lap_dark, luma_dark) = crop_stats(&dark);
        let (_, luma_white) = crop_stats(&white);

        // Assert
        assert!(
            check_crop(lap_sharp, luma_sharp).is_ok(),
            "{lap_sharp} {luma_sharp}"
        );
        assert_eq!(
            check_crop(lap_soft, 150.0),
            Err(Reject::Blurry),
            "{lap_soft}"
        );
        assert_eq!(
            check_crop(lap_dark, luma_dark),
            Err(Reject::BadLight),
            "{luma_dark}"
        );
        assert_eq!(check_crop(lap_sharp, luma_white), Err(Reject::BadLight));
        assert_eq!(check_crop(f32::NAN, 100.0), Err(Reject::Blurry));
        // 너무 작은 조각은 0 으로 (패닉 없음)
        assert_eq!(crop_stats(&RgbImage::new(2, 2)), (0.0, 0.0));
    }

    #[test]
    fn t_face_123_quality_grows_with_size_frontality_sharpness_and_score_and_stays_in_range() {
        // Arrange
        let big = face(120.0);
        let f = ok(&big).unwrap();
        let best = quality_score(&big, f, 400.0);
        let small = face(MIN_FACE_WIDTH_PX);
        let small_q = quality_score(&small, ok(&small).unwrap(), 400.0);
        let soft_q = quality_score(&big, f, MIN_LAPLACIAN_VAR);
        let mut tilted = big;
        tilted.landmarks[2][0] =
            tilted.landmarks[0][0] + 0.2 * (tilted.landmarks[1][0] - tilted.landmarks[0][0]);
        let yaw_q = quality_score(&tilted, frontal(&tilted).unwrap(), 400.0);

        // Assert
        assert!(best > 0.9 && best <= 1.0, "{best}");
        assert!(small_q < best && soft_q < best && yaw_q < best);
        for q in [best, small_q, soft_q, yaw_q] {
            assert!((0.0..=1.0).contains(&q));
        }
    }
}
