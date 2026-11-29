//! 작은 얼굴 검출률 측정용 합성 캔버스 - LFW 얼굴 조각을 얼굴 너비별로 줄여 1920x1080 회색 캔버스에 붙인다.

use std::path::Path;

use image::imageops::{self, FilterType};
use image::{Rgb, RgbImage};
use mam_ai::local::face::{DetectConfig, FaceDet, FaceDetector, iou};

use super::{Rng, lfw_path, open_rgb, people_with_min, pick_center_face};

pub const CANVAS_W: u32 = 1920;
pub const CANVAS_H: u32 = 1080;
pub const GRID_COLS: u32 = 4;
pub const GRID_ROWS: u32 = 2;
pub const FACES_PER_CANVAS: usize = (GRID_COLS * GRID_ROWS) as usize;
const MARGIN: f32 = 0.3;
const GRAY: u8 = 128;

/// 얼굴 상자 주변 여백을 포함한 원본 조각과, 조각 안에서의 얼굴 상자.
pub struct Face {
    pub crop: RgbImage,
    pub rel: [f32; 4],
}

/// 서로 다른 사람의 첫 사진 `count` 장에서 (원본 크기 검출 점수 0.9 이상, 너비 50px 이상인) 얼굴 조각을 모은다.
pub fn build_pool(root: &Path, det: &FaceDetector, count: usize) -> Vec<Face> {
    let cfg = DetectConfig {
        max_long_edge: 0,
        score_threshold: 0.9,
        nms_iou: 0.3,
    };
    let people = people_with_min(root, 1);
    let step = (people.len() / (count * 2)).max(1);
    let mut pool = Vec::new();
    for (name, _) in people.iter().step_by(step) {
        if pool.len() >= count {
            break;
        }
        let (_, path) = lfw_path(root, name, 1);
        if !path.is_file() {
            continue;
        }
        let img = open_rgb(&path);
        let dets = det.detect(&img, &cfg).expect("detect");
        let Some(d) = pick_center_face(&dets, img.width(), img.height()) else {
            continue;
        };
        if d.w < 50.0 {
            continue;
        }
        let x0 = (d.x - MARGIN * d.w).max(0.0).floor();
        let y0 = (d.y - MARGIN * d.h).max(0.0).floor();
        let x1 = (d.x + d.w * (1.0 + MARGIN)).min(img.width() as f32).ceil();
        let y1 = (d.y + d.h * (1.0 + MARGIN)).min(img.height() as f32).ceil();
        let crop = imageops::crop_imm(
            &img,
            x0 as u32,
            y0 as u32,
            (x1 - x0) as u32,
            (y1 - y0) as u32,
        )
        .to_image();
        pool.push(Face {
            crop,
            rel: [d.x - x0, d.y - y0, d.w, d.h],
        });
    }
    pool
}

pub struct Canvas {
    pub img: RgbImage,
    /// 정답 얼굴 상자 `[x, y, w, h]` (캔버스 픽셀).
    pub gt: Vec<[f32; 4]>,
}

/// 4x2 격자 칸마다 얼굴 1개 (칸 안 위치는 무작위). 얼굴 너비(상자 기준)가 `face_w` 가 되도록 줄인다.
pub fn make_canvas(faces: &[&Face], face_w: f32, rng: &mut Rng) -> Canvas {
    let mut img = RgbImage::from_pixel(CANVAS_W, CANVAS_H, Rgb([GRAY; 3]));
    let (cell_w, cell_h) = (CANVAS_W / GRID_COLS, CANVAS_H / GRID_ROWS);
    let mut gt = Vec::new();
    for (i, f) in faces.iter().enumerate().take(FACES_PER_CANVAS) {
        let scale = face_w / f.rel[2];
        let nw = ((f.crop.width() as f32 * scale).round() as u32).max(1);
        let nh = ((f.crop.height() as f32 * scale).round() as u32).max(1);
        let small = imageops::resize(&f.crop, nw, nh, FilterType::Triangle);
        let (col, row) = (i as u32 % GRID_COLS, i as u32 / GRID_COLS);
        let ox = col * cell_w + rng.below((cell_w.saturating_sub(nw)).max(1) as usize) as u32;
        let oy = row * cell_h + rng.below((cell_h.saturating_sub(nh)).max(1) as usize) as u32;
        imageops::replace(&mut img, &small, ox as i64, oy as i64);
        gt.push([
            ox as f32 + f.rel[0] * scale,
            oy as f32 + f.rel[1] * scale,
            face_w,
            f.rel[3] * scale,
        ]);
    }
    Canvas { img, gt }
}

fn as_det(b: &[f32; 4]) -> FaceDet {
    FaceDet {
        x: b[0],
        y: b[1],
        w: b[2],
        h: b[3],
        score: 1.0,
        landmarks: [[0.0; 2]; 5],
    }
}

/// 점수 순으로 IoU 가 가장 높은 미매칭 정답에 붙인다. (맞춘 정답 수, 오검출 수)
pub fn match_dets(gt: &[[f32; 4]], dets: &[FaceDet], iou_threshold: f32) -> (usize, usize) {
    let gts: Vec<FaceDet> = gt.iter().map(as_det).collect();
    let mut used = vec![false; gts.len()];
    let (mut hit, mut fp) = (0, 0);
    for d in dets {
        let best = gts
            .iter()
            .enumerate()
            .filter(|(i, _)| !used[*i])
            .map(|(i, g)| (i, iou(d, g)))
            .filter(|(_, v)| *v >= iou_threshold)
            .max_by(|a, b| a.1.total_cmp(&b.1));
        match best {
            Some((i, _)) => {
                used[i] = true;
                hit += 1;
            }
            None => fp += 1,
        }
    }
    (hit, fp)
}
