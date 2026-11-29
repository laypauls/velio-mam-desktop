//! 얼굴 검출·인식 정확도 측정 (P0 PoC - 앱에는 연결하지 않는다).
//!
//! `eval_face --models <dir> --lfw <lfw 폴더> --pairs <pairs.txt> --mode verify|cluster|small|all [--score 0.7] [--threads 4]`
//! 모델 파일 이름: `--yunet yunet_2026may.onnx --sface sface_2021dec.onnx --sface-int8 sface_2021dec_int8.onnx`
//!
//! - verify : LFW 표준 6000쌍, 10-겹 교차 검증(겹마다 나머지 9겹에서 최적 임계값) 정확도 (fp32 vs int8)
//! - cluster: 이미지 5장 이상인 사람만 모아 순서를 섞어 탐욕 증분 군집화, 임계값별 쌍 정밀도·재현율·F1
//! - small  : 얼굴 너비(16~96px) x 입력 해상도(640/1024/1280) 별 검출률 (IoU >= 0.5)

#[path = "common/mod.rs"]
mod common;
#[path = "face_support/mod.rs"]
mod face_support;

use std::path::{Path, PathBuf};

use common::{Args, fail, print_conditions};
use face_support::cluster::cluster;
use face_support::small::{FACES_PER_CANVAS, build_pool, make_canvas, match_dets};
use face_support::{Cache, ModelFiles, Rng, load_models};
use mam_ai::local::face::{DetectConfig, cosine};

struct Pair {
    a: String,
    b: String,
    same: bool,
}

fn parse_pairs(path: &Path) -> Vec<Pair> {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| fail(&format!("pairs: {e}")));
    let mut lines = text.lines();
    let head: Vec<usize> = lines
        .next()
        .unwrap_or("")
        .split_whitespace()
        .filter_map(|t| t.parse().ok())
        .collect();
    if head != [10, 300] {
        fail("pairs.txt header must be `10 300`");
    }
    lines
        .filter(|l| !l.trim().is_empty())
        .enumerate()
        .map(|(i, l)| {
            let t: Vec<&str> = l.split_whitespace().collect();
            let same = i % 600 < 300;
            let idx = |s: &str| s.parse::<u32>().expect("index");
            if same {
                Pair {
                    a: face_support::key(t[0], idx(t[1])),
                    b: face_support::key(t[0], idx(t[2])),
                    same,
                }
            } else {
                Pair {
                    a: face_support::key(t[0], idx(t[1])),
                    b: face_support::key(t[2], idx(t[3])),
                    same,
                }
            }
        })
        .collect()
}

/// 임계값 후보(-1..1, 0.002 간격) 중 `idx` 쌍의 정확도가 최대인 값 (동률이면 가운데).
fn best_threshold(sims: &[f32], same: &[bool], idx: &[usize]) -> f32 {
    let mut best = (-1.0f64, Vec::new());
    for k in 0..=1000 {
        let t = -1.0 + k as f32 * 0.002;
        let ok = idx.iter().filter(|&&i| (sims[i] >= t) == same[i]).count();
        let acc = ok as f64 / idx.len() as f64;
        if acc > best.0 + 1e-12 {
            best = (acc, vec![t]);
        } else if (acc - best.0).abs() <= 1e-12 {
            best.1.push(t);
        }
    }
    best.1[best.1.len() / 2]
}

fn verify(cache: &mut Cache, pairs: &[Pair]) {
    println!("\n### (a) LFW verification, {} pairs, 10-fold", pairs.len());
    let (mut s32, mut s8): (Vec<f32>, Vec<f32>) = (vec![], vec![]);
    let same: Vec<bool> = pairs.iter().map(|p| p.same).collect();
    let mut fallback_pairs = 0;
    for (i, p) in pairs.iter().enumerate() {
        let (a32, a8, ad) = {
            let r = cache.get(&p.a);
            (r.e32.clone(), r.e8.clone(), r.detected)
        };
        let r = cache.get(&p.b);
        s32.push(cosine(&a32, &r.e32));
        s8.push(cosine(&a8, &r.e8));
        fallback_pairs += usize::from(!ad || !r.detected);
        if i % 1000 == 999 {
            eprintln!("  pairs {}/{}", i + 1, pairs.len());
        }
    }
    println!(
        "images embedded: {}, no-face (center-crop fallback): {}, pairs touching a fallback image: {}",
        cache.len(),
        cache.fallback_count(),
        fallback_pairs
    );
    println!(
        "\n| model | accuracy mean +- std (10-fold) | mean threshold | acc @ fixed 0.363 |\n|---|---|---|---|"
    );
    for (name, sims) in [("SFace fp32", &s32), ("SFace int8", &s8)] {
        let (mut accs, mut ths) = (Vec::new(), Vec::new());
        for fold in 0..10 {
            let test: Vec<usize> = (fold * 600..(fold + 1) * 600).collect();
            let train: Vec<usize> = (0..pairs.len()).filter(|i| i / 600 != fold).collect();
            let t = best_threshold(sims, &same, &train);
            let ok = test.iter().filter(|&&i| (sims[i] >= t) == same[i]).count();
            accs.push(ok as f64 / test.len() as f64);
            ths.push(t as f64);
        }
        let mean = accs.iter().sum::<f64>() / 10.0;
        let std = (accs.iter().map(|a| (a - mean).powi(2)).sum::<f64>() / 10.0).sqrt();
        let fixed = (0..pairs.len())
            .filter(|&i| (sims[i] >= 0.363) == same[i])
            .count() as f64
            / pairs.len() as f64;
        println!(
            "| {name} | {:.2}% +- {:.2}% | {:.3} | {:.2}% |",
            mean * 100.0,
            std * 100.0,
            ths.iter().sum::<f64>() / 10.0,
            fixed * 100.0
        );
    }
}

fn small(cache: &Cache, root: &Path, score: f32, per_size: usize) {
    println!("\n### (c) small-face detection rate (IoU >= 0.5), score threshold {score}");
    let pool = build_pool(root, &cache.models.det, per_size);
    println!(
        "face pool: {} distinct people (LFW crops, native detection score >= 0.9, width >= 50px)",
        pool.len()
    );
    let sizes = [16.0f32, 24.0, 32.0, 48.0, 64.0, 96.0];
    let edges = [640u32, 1024, 1280];
    let canvases = pool.len() / FACES_PER_CANVAS;
    println!(
        "canvas 1920x1080 gray, {FACES_PER_CANVAS} faces/canvas, {canvases} canvases/size = {} faces/size\n",
        canvases * FACES_PER_CANVAS
    );
    println!(
        "| face width (px @1920) | long edge 640 (face px in input) | 1024 | 1280 |\n|---|---|---|---|"
    );
    let mut fp_rows = Vec::new();
    for &w in &sizes {
        let mut rng = Rng(0xC0FFEE ^ w as u64);
        let (mut hit, mut fp, mut total) = ([0usize; 3], [0usize; 3], 0usize);
        for c in 0..canvases {
            let faces: Vec<&_> = pool[c * FACES_PER_CANVAS..(c + 1) * FACES_PER_CANVAS]
                .iter()
                .collect();
            let canvas = make_canvas(&faces, w, &mut rng);
            total += canvas.gt.len();
            for (k, &edge) in edges.iter().enumerate() {
                let cfg = DetectConfig {
                    max_long_edge: edge,
                    score_threshold: score,
                    nms_iou: 0.3,
                };
                let dets = cache.models.det.detect(&canvas.img, &cfg).expect("detect");
                let (h, f) = match_dets(&canvas.gt, &dets, 0.5);
                hit[k] += h;
                fp[k] += f;
            }
        }
        let cell = |k: usize| {
            format!(
                "{:.1}% ({:.1}px)",
                100.0 * hit[k] as f64 / total as f64,
                w * edges[k] as f32 / 1920.0
            )
        };
        println!("| {w:.0} | {} | {} | {} |", cell(0), cell(1), cell(2));
        fp_rows.push(format!("| {w:.0} | {} | {} | {} |", fp[0], fp[1], fp[2]));
    }
    println!(
        "\nfalse positives (detections matching no face, total over {} canvases/size)\n\n| face width | 640 | 1024 | 1280 |\n|---|---|---|---|",
        canvases
    );
    fp_rows.iter().for_each(|r| println!("{r}"));
}

fn main() {
    let a = Args::parse();
    let mode = a.get("mode").unwrap_or("all").to_string();
    let threads: usize = a.num("threads", 4);
    let score: f32 = a.num("score", 0.7);
    let files = ModelFiles {
        yunet: a.get("yunet").unwrap_or("yunet_2026may.onnx").into(),
        sface: a.get("sface").unwrap_or("sface_2021dec.onnx").into(),
        sface_int8: a
            .get("sface-int8")
            .unwrap_or("sface_2021dec_int8.onnx")
            .into(),
    };
    println!(
        "== eval_face mode={mode} threads={threads} score={score} yunet={} ==",
        files.yunet
    );
    print_conditions();
    let root = PathBuf::from(a.require("lfw"));
    let models = load_models(Path::new(a.require("models")), &files, threads);
    // LFW 250x250 는 원본 크기로 검출한다 (리사이즈 없음). NMS 0.3 은 OpenCV 기본값.
    let cfg = DetectConfig {
        max_long_edge: 0,
        score_threshold: score,
        nms_iou: 0.3,
    };
    let mut cache = Cache::new(root.clone(), models, cfg);
    if matches!(mode.as_str(), "verify" | "all") {
        verify(&mut cache, &parse_pairs(Path::new(a.require("pairs"))));
    }
    if matches!(mode.as_str(), "cluster" | "all") {
        cluster(&mut cache, &root);
    }
    if matches!(mode.as_str(), "small" | "all") {
        small(&cache, &root, score, a.num("faces-per-size", 160));
    }
    println!(
        "\npeak RSS (MB): {:.0}",
        common::sysinfo::mb(common::sysinfo::peak_rss_bytes())
    );
}
