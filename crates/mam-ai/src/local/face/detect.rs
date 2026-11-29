//! YuNet 얼굴 검출 — 전처리, 출력 해석(decode), NMS.
//!
//! 입력: NCHW f32, **0..255 BGR 그대로**(평균·스케일 없음), 오른쪽·아래를 0 으로 채워 32 의 배수로 맞춘다.
//! 출력: stride 8/16/32 별 `cls_/obj_/bbox_/kps_` (OpenCV `face_detect.cpp` 와 같은 해석).
//! 동적 입력 크기는 `face_detection_yunet_2026may.onnx` 만 지원한다 (2023mar 는 640x640 고정).

use std::path::Path;
use std::sync::Mutex;

use image::RgbImage;
use image::imageops::{self, FilterType};
use ort::session::Session;
use ort::value::Tensor;

use super::FaceDet;
use crate::error::{AiError, Result};
use crate::local::runtime::build_session;

const STRIDES: [usize; 3] = [8, 16, 32];
const PAD_MULTIPLE: usize = 32;

/// 검출 설정.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DetectConfig {
    /// 긴 변이 이보다 크면 비율을 유지해 줄인다 (키우지는 않는다). 0 이면 원본 크기 그대로.
    pub max_long_edge: u32,
    /// `sqrt(cls * obj)` 하한.
    pub score_threshold: f32,
    /// NMS IoU 상한 (OpenCV 기본 0.3).
    pub nms_iou: f32,
}

impl Default for DetectConfig {
    fn default() -> Self {
        Self {
            max_long_edge: 1280,
            score_threshold: 0.7,
            nms_iou: 0.3,
        }
    }
}

/// 전처리 결과 — `tensor` 는 `[1, 3, pad_h, pad_w]`.
#[derive(Debug, Clone)]
pub struct Prepared {
    pub tensor: Vec<f32>,
    pub pad_w: usize,
    pub pad_h: usize,
    /// 원본 -> 입력 배율 (1.0 이하). 검출 좌표는 `/ scale` 로 원본으로 되돌린다.
    pub scale: f32,
}

/// 리사이즈(필요 시) + BGR 0..255 CHW + 32 배수 0 패딩.
pub fn preprocess(img: &RgbImage, max_long_edge: u32) -> Result<Prepared> {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return Err(AiError::InvalidInput("empty image".into()));
    }
    let long = w.max(h);
    let scale = if max_long_edge > 0 && long > max_long_edge {
        max_long_edge as f32 / long as f32
    } else {
        1.0
    };
    let resized;
    let src = if scale < 1.0 {
        let nw = ((w as f32 * scale).round() as u32).max(1);
        let nh = ((h as f32 * scale).round() as u32).max(1);
        resized = imageops::resize(img, nw, nh, FilterType::Triangle);
        &resized
    } else {
        img
    };
    let (nw, nh) = (src.width() as usize, src.height() as usize);
    let pad_w = nw.div_ceil(PAD_MULTIPLE) * PAD_MULTIPLE;
    let pad_h = nh.div_ceil(PAD_MULTIPLE) * PAD_MULTIPLE;
    let plane = pad_w * pad_h;
    let mut tensor = vec![0f32; 3 * plane];
    for (x, y, px) in src.enumerate_pixels() {
        let i = y as usize * pad_w + x as usize;
        tensor[i] = px[2] as f32; // B
        tensor[plane + i] = px[1] as f32; // G
        tensor[2 * plane + i] = px[0] as f32; // R
    }
    Ok(Prepared {
        tensor,
        pad_w,
        pad_h,
        scale: if scale < 1.0 {
            nw as f32 / w as f32
        } else {
            1.0
        },
    })
}

/// 한 stride 의 출력 슬라이스. `cls/obj` 는 `[n]`, `bbox` 는 `[n,4]`, `kps` 는 `[n,10]` (n = rows*cols).
pub struct LevelOutputs<'a> {
    pub cls: &'a [f32],
    pub obj: &'a [f32],
    pub bbox: &'a [f32],
    pub kps: &'a [f32],
}

/// 한 stride 를 해석해 점수 하한 이상의 후보를 입력(패딩된) 이미지 좌표로 돌려준다 (NMS 전).
pub fn decode_level(
    stride: usize,
    pad_w: usize,
    pad_h: usize,
    o: &LevelOutputs<'_>,
    score_threshold: f32,
) -> Result<Vec<FaceDet>> {
    if stride == 0 || !pad_w.is_multiple_of(stride) || !pad_h.is_multiple_of(stride) {
        return Err(AiError::InvalidInput(format!(
            "padded size {pad_w}x{pad_h} is not a multiple of stride {stride}"
        )));
    }
    let (cols, rows) = (pad_w / stride, pad_h / stride);
    let n = cols * rows;
    if o.cls.len() != n || o.obj.len() != n || o.bbox.len() != 4 * n || o.kps.len() != 10 * n {
        return Err(AiError::ModelOutput(format!(
            "stride {stride}: expected {n} anchors, got cls {} obj {} bbox {} kps {}",
            o.cls.len(),
            o.obj.len(),
            o.bbox.len(),
            o.kps.len()
        )));
    }
    let s = stride as f32;
    let mut out = Vec::new();
    for idx in 0..n {
        let score = (o.cls[idx].clamp(0.0, 1.0) * o.obj[idx].clamp(0.0, 1.0)).sqrt();
        if score.is_nan() || score < score_threshold {
            continue; // NaN 도 여기서 걸러진다
        }
        let (r, c) = ((idx / cols) as f32, (idx % cols) as f32);
        let b = &o.bbox[4 * idx..4 * idx + 4];
        let (cx, cy) = ((c + b[0]) * s, (r + b[1]) * s);
        let (w, h) = (b[2].exp() * s, b[3].exp() * s);
        let k = &o.kps[10 * idx..10 * idx + 10];
        let mut landmarks = [[0f32; 2]; 5];
        for (n, lm) in landmarks.iter_mut().enumerate() {
            *lm = [(k[2 * n] + c) * s, (k[2 * n + 1] + r) * s];
        }
        let det = FaceDet {
            x: cx - w / 2.0,
            y: cy - h / 2.0,
            w,
            h,
            score,
            landmarks,
        };
        let finite = [det.x, det.y, det.w, det.h]
            .iter()
            .chain(landmarks.iter().flatten())
            .all(|v| v.is_finite());
        if finite && w > 0.0 && h > 0.0 {
            out.push(det);
        }
    }
    Ok(out)
}

/// 두 상자의 IoU. 겹침이 없거나 넓이가 0 이면 0.
pub fn iou(a: &FaceDet, b: &FaceDet) -> f32 {
    let iw = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
    let ih = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
    if iw <= 0.0 || ih <= 0.0 {
        return 0.0;
    }
    let inter = iw * ih;
    let union = a.area() + b.area() - inter;
    if union <= 0.0 { 0.0 } else { inter / union }
}

/// 점수 내림차순 탐욕 NMS. IoU 가 `iou_threshold` 를 **넘는** 낮은 점수 상자를 버린다.
pub fn nms(mut dets: Vec<FaceDet>, iou_threshold: f32) -> Vec<FaceDet> {
    dets.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut kept: Vec<FaceDet> = Vec::new();
    for d in dets {
        if kept.iter().all(|k| iou(k, &d) <= iou_threshold) {
            kept.push(d);
        }
    }
    kept
}

pub struct FaceDetector {
    session: Mutex<Session>,
}

impl FaceDetector {
    /// 동적 입력 모델(2026may)을 권장한다. 고정 모델은 로드되지만 640x640 외 입력에서 실행 오류가 난다.
    pub fn load(model: &Path, threads: usize) -> Result<Self> {
        Ok(Self {
            session: Mutex::new(build_session(model, threads)?),
        })
    }

    /// 얼굴을 점수 내림차순으로 돌려준다 (좌표는 원본 이미지 기준). 얼굴이 없으면 빈 벡터.
    pub fn detect(&self, img: &RgbImage, cfg: &DetectConfig) -> Result<Vec<FaceDet>> {
        let prep = preprocess(img, cfg.max_long_edge)?;
        self.detect_prepared(prep, cfg)
    }

    /// 전처리를 마친 입력으로 추론 + 해석 (측정 도구에서 전처리와 추론 시간을 나눌 때 쓴다).
    pub fn detect_prepared(&self, prep: Prepared, cfg: &DetectConfig) -> Result<Vec<FaceDet>> {
        let (pad_w, pad_h, scale) = (prep.pad_w, prep.pad_h, prep.scale);
        let input = Tensor::from_array(([1, 3, pad_h, pad_w], prep.tensor))?;
        let mut session = self
            .session
            .lock()
            .map_err(|_| AiError::Onnx("session lock poisoned".into()))?;
        let outputs = session.run(ort::inputs!["input" => input])?;
        let mut all = Vec::new();
        for stride in STRIDES {
            let get = |kind: &str| -> Result<&[f32]> {
                let (_, data) =
                    outputs[format!("{kind}_{stride}").as_str()].try_extract_tensor::<f32>()?;
                Ok(data)
            };
            let level = LevelOutputs {
                cls: get("cls")?,
                obj: get("obj")?,
                bbox: get("bbox")?,
                kps: get("kps")?,
            };
            all.extend(decode_level(
                stride,
                pad_w,
                pad_h,
                &level,
                cfg.score_threshold,
            )?);
        }
        let mut kept = nms(all, cfg.nms_iou);
        let inv = 1.0 / scale;
        for d in &mut kept {
            d.x *= inv;
            d.y *= inv;
            d.w *= inv;
            d.h *= inv;
            d.landmarks.iter_mut().flatten().for_each(|v| *v *= inv);
        }
        Ok(kept)
    }
}

#[cfg(test)]
mod tests;
