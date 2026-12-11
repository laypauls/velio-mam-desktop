//! SFace 입력 정렬 — 5점 랜드마크를 기준점에 맞추는 닮음 변환(회전+균일 배율+이동, 반사 없음)과 112x112 쌍선형 워프.
//!
//! 변환은 `dst = [[a,-b],[b,a]] * src + t` 로 표현하며, 최소제곱 해(Umeyama, 반사 제외)를 닫힌 식으로 구한다.
//! 워프는 OpenCV `warpAffine`(INTER_LINEAR, 경계 상수 0)과 같은 화소 좌표 규칙(화소 중심 = 정수 좌표)을 쓴다.

use image::{Rgb, RgbImage};

pub const ALIGN_SIZE: u32 = 112;

/// ArcFace/SFace 112x112 기준 랜드마크 (오른쪽 눈, 왼쪽 눈, 코끝, 오른쪽 입꼬리, 왼쪽 입꼬리).
pub const REFERENCE_LANDMARKS: [[f32; 2]; 5] = [
    [38.2946, 51.6963],
    [73.5318, 51.5014],
    [56.0252, 71.7366],
    [41.5493, 92.3655],
    [70.7299, 92.2041],
];

/// `dst = [[a,-b],[b,a]] * src + (tx,ty)`. 배율 = `hypot(a,b)`, 회전 = `atan2(b,a)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Similarity {
    pub a: f64,
    pub b: f64,
    pub tx: f64,
    pub ty: f64,
}

impl Similarity {
    pub fn scale(&self) -> f64 {
        self.a.hypot(self.b)
    }

    pub fn apply(&self, p: [f32; 2]) -> [f32; 2] {
        let (x, y) = (p[0] as f64, p[1] as f64);
        [
            (self.a * x - self.b * y + self.tx) as f32,
            (self.b * x + self.a * y + self.ty) as f32,
        ]
    }

    /// 역변환 (`dst` 좌표 -> `src` 좌표). 배율이 0 이면 `None`.
    pub fn invert(&self) -> Option<Similarity> {
        let d = self.a * self.a + self.b * self.b;
        if !d.is_finite() || d <= 0.0 {
            return None;
        }
        let (ia, ib) = (self.a / d, -self.b / d);
        Some(Similarity {
            a: ia,
            b: ib,
            tx: -(ia * self.tx - ib * self.ty),
            ty: -(ib * self.tx + ia * self.ty),
        })
    }
}

/// `src` 점들을 `dst` 점들에 가장 가깝게 옮기는 닮음 변환. 점이 모두 한곳에 몰렸거나(퇴화) 값이 유한하지 않으면 `None`.
pub fn estimate_similarity(src: &[[f32; 2]; 5], dst: &[[f32; 2]; 5]) -> Option<Similarity> {
    let n = src.len() as f64;
    let mean = |pts: &[[f32; 2]; 5], k: usize| pts.iter().map(|p| p[k] as f64).sum::<f64>() / n;
    let (smx, smy, dmx, dmy) = (mean(src, 0), mean(src, 1), mean(dst, 0), mean(dst, 1));
    let (mut num_a, mut num_b, mut var) = (0.0f64, 0.0f64, 0.0f64);
    for (s, d) in src.iter().zip(dst) {
        let (sx, sy) = (s[0] as f64 - smx, s[1] as f64 - smy);
        let (dx, dy) = (d[0] as f64 - dmx, d[1] as f64 - dmy);
        num_a += sx * dx + sy * dy;
        num_b += sx * dy - sy * dx;
        var += sx * sx + sy * sy;
    }
    // 퇴화: 점 흩어짐이 사실상 0 (모두 같은 점) — 눈 간격 0.01px 미만은 정렬 불가로 본다.
    if !var.is_finite() || var < 1e-4 {
        return None;
    }
    let (a, b) = (num_a / var, num_b / var);
    let s = Similarity {
        a,
        b,
        tx: dmx - (a * smx - b * smy),
        ty: dmy - (b * smx + a * smy),
    };
    let ok = [s.a, s.b, s.tx, s.ty].iter().all(|v| v.is_finite()) && s.scale() > 0.0;
    ok.then_some(s)
}

/// 쌍선형 샘플 (이미지 밖은 검정 — `warpAffine` 경계 상수 0 과 같다).
fn sample(img: &RgbImage, x: f32, y: f32) -> [f32; 3] {
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let (x0, y0) = (x0 as i64, y0 as i64);
    let px = |xi: i64, yi: i64| -> [f32; 3] {
        if xi < 0 || yi < 0 || xi >= img.width() as i64 || yi >= img.height() as i64 {
            [0.0; 3]
        } else {
            let p = img.get_pixel(xi as u32, yi as u32);
            [p[0] as f32, p[1] as f32, p[2] as f32]
        }
    };
    let (p00, p10, p01, p11) = (
        px(x0, y0),
        px(x0 + 1, y0),
        px(x0, y0 + 1),
        px(x0 + 1, y0 + 1),
    );
    let mut out = [0f32; 3];
    for c in 0..3 {
        let top = p00[c] + (p10[c] - p00[c]) * fx;
        let bottom = p01[c] + (p11[c] - p01[c]) * fx;
        out[c] = top + (bottom - top) * fy;
    }
    out
}

/// `to_aligned`(원본 -> 정렬 좌표)로 `img` 를 112x112 로 워프한다. 변환이 퇴화면 `None`.
pub fn warp_aligned(img: &RgbImage, to_aligned: &Similarity) -> Option<RgbImage> {
    let inv = to_aligned.invert()?;
    let mut out = RgbImage::new(ALIGN_SIZE, ALIGN_SIZE);
    for (u, v, px) in out.enumerate_pixels_mut() {
        let [sx, sy] = inv.apply([u as f32, v as f32]);
        let c = sample(img, sx, sy);
        *px = Rgb([
            c[0].round().clamp(0.0, 255.0) as u8,
            c[1].round().clamp(0.0, 255.0) as u8,
            c[2].round().clamp(0.0, 255.0) as u8,
        ]);
    }
    Some(out)
}

/// 랜드마크로 얼굴을 정렬한다. 랜드마크가 퇴화(한 점에 몰림, 비유한)면 `None`.
pub fn align_face(img: &RgbImage, landmarks: &[[f32; 2]; 5]) -> Option<RgbImage> {
    let t = estimate_similarity(landmarks, &REFERENCE_LANDMARKS)?;
    warp_aligned(img, &t)
}

/// 랜드마크가 없을 때의 대체 — 가운데 `fraction`(0..1) 비율 정사각형을 잘라 112x112 로 줄인다 (측정용).
pub fn center_crop(img: &RgbImage, fraction: f32) -> Option<RgbImage> {
    let (w, h) = img.dimensions();
    let side = (w.min(h) as f32 * fraction.clamp(0.05, 1.0)).round() as u32;
    if side == 0 {
        return None;
    }
    let (x, y) = ((w - side) / 2, (h - side) / 2);
    let crop = image::imageops::crop_imm(img, x, y, side, side).to_image();
    Some(image::imageops::resize(
        &crop,
        ALIGN_SIZE,
        ALIGN_SIZE,
        image::imageops::FilterType::Triangle,
    ))
}

#[cfg(test)]
mod tests;
