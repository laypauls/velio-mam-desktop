//! 얼굴 PoC 측정 도구 공용 - 모델 로드, LFW 경로, 얼굴 임베딩 캐시, 난수.
//! `#[path = "face_support/mod.rs"] mod face_support;` 로 가져다 쓴다.
#![allow(dead_code)]

pub mod cluster;
pub mod small;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use image::RgbImage;
use mam_ai::local::face::align::{align_face, center_crop};
use mam_ai::local::face::{DetectConfig, FaceDet, FaceDetector, FaceEmbedder};

/// 모델 폴더의 파일 이름 (스크래치 폴더에 받은 이름 그대로).
pub struct ModelFiles {
    pub yunet: String,
    pub sface: String,
    pub sface_int8: String,
}

pub struct Models {
    pub det: FaceDetector,
    pub emb32: FaceEmbedder,
    pub emb8: FaceEmbedder,
}

pub fn load_models(dir: &Path, f: &ModelFiles, threads: usize) -> Models {
    let err = |e: mam_ai::AiError| -> ! { panic!("load model: {e}") };
    Models {
        det: FaceDetector::load(&dir.join(&f.yunet), threads).unwrap_or_else(|e| err(e)),
        emb32: FaceEmbedder::load(&dir.join(&f.sface), threads).unwrap_or_else(|e| err(e)),
        emb8: FaceEmbedder::load(&dir.join(&f.sface_int8), threads).unwrap_or_else(|e| err(e)),
    }
}

pub fn open_rgb(path: &Path) -> RgbImage {
    image::open(path)
        .unwrap_or_else(|e| panic!("open {}: {e}", path.display()))
        .to_rgb8()
}

/// LFW 캐시 키 `Name_0001`.
pub fn key(name: &str, idx: u32) -> String {
    format!("{name}_{idx:04}")
}

/// LFW 키 `Name_0001` -> `<root>/Name/Name_0001.jpg`.
pub fn lfw_path(root: &Path, name: &str, idx: u32) -> (String, PathBuf) {
    let key = format!("{name}_{idx:04}");
    (key.clone(), root.join(name).join(format!("{key}.jpg")))
}

/// 가운데에 가장 가까운 얼굴 (LFW 는 사진 한가운데 인물이 대상이다).
pub fn pick_center_face(dets: &[FaceDet], w: u32, h: u32) -> Option<FaceDet> {
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    dets.iter()
        .min_by(|a, b| {
            let d = |f: &FaceDet| {
                let c = f.center();
                (c[0] - cx).hypot(c[1] - cy)
            };
            d(a).total_cmp(&d(b))
        })
        .copied()
}

/// 이미지 1장의 검출 + 두 모델 임베딩. 검출 실패 시 가운데 잘라내기로 대체하고 `detected = false`.
pub struct Rec {
    pub detected: bool,
    pub det: Option<FaceDet>,
    pub e32: Vec<f32>,
    pub e8: Vec<f32>,
}

pub struct Cache {
    pub root: PathBuf,
    pub models: Models,
    pub cfg: DetectConfig,
    map: HashMap<String, Rec>,
}

impl Cache {
    pub fn new(root: PathBuf, models: Models, cfg: DetectConfig) -> Self {
        Self {
            root,
            models,
            cfg,
            map: HashMap::new(),
        }
    }

    /// `key` = `Name_0001`. 처음 한 번만 계산한다.
    pub fn get(&mut self, key: &str) -> &Rec {
        if !self.map.contains_key(key) {
            let name = key.rsplit_once('_').map_or(key, |(n, _)| n);
            let img = open_rgb(&self.root.join(name).join(format!("{key}.jpg")));
            let rec = self.compute(&img);
            self.map.insert(key.to_string(), rec);
        }
        &self.map[key]
    }

    /// 이미 계산된 항목 (없으면 패닉 - 측정 도구 전용).
    pub fn peek(&self, key: &str) -> &Rec {
        &self.map[key]
    }

    fn compute(&self, img: &RgbImage) -> Rec {
        let dets = self.models.det.detect(img, &self.cfg).expect("detect");
        let det = pick_center_face(&dets, img.width(), img.height());
        let aligned = det
            .as_ref()
            .and_then(|d| align_face(img, &d.landmarks))
            .or_else(|| center_crop(img, 0.5))
            .expect("aligned face");
        Rec {
            detected: det.is_some(),
            det,
            e32: self.models.emb32.embed_aligned(&aligned).expect("emb32"),
            e8: self.models.emb8.embed_aligned(&aligned).expect("emb8"),
        }
    }

    pub fn fallback_count(&self) -> usize {
        self.map.values().filter(|r| !r.detected).count()
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }
}

/// 재현 가능한 xorshift64 난수.
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    pub fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            v.swap(i, self.below(i + 1));
        }
    }
}

/// LFW 에서 이미지가 `min_images` 장 이상인 사람의 (이름, 장수). 이름순.
pub fn people_with_min(root: &Path, min_images: usize) -> Vec<(String, usize)> {
    let mut out: Vec<(String, usize)> = std::fs::read_dir(root)
        .unwrap_or_else(|e| panic!("read {}: {e}", root.display()))
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir())
        .map(|e| {
            let n = std::fs::read_dir(e.path()).map_or(0, |d| d.count());
            (e.file_name().to_string_lossy().into_owned(), n)
        })
        .filter(|(_, n)| *n >= min_images)
        .collect();
    out.sort();
    out
}
