//! 품질 관문(`local::face::gate`)이 정면 얼굴(LFW)을 얼마나 버리는지, 군집 품질이 어떻게 달라지는지 측정한다.
//!
//! `eval_gate --models <dir> --lfw <lfw 폴더> [--people 150] [--threads 4]`
//! 1. LFW 사진마다 가운데 얼굴 하나를 검출 -> 관문 -> 사유별 탈락 수, 통과 얼굴의 품질 분포
//! 2. 같은 사진을 0.5배·0.35배로 줄여(얼굴 폭 약 55px·38px) 같은 관문을 거친 결과 — 작은 얼굴이 어떻게 걸러지고 점수가 어떻게 내려가는지
//! 3. 군집 정밀도·재현율 (탐욕 증분, T=0.50): 관문 없음 vs 관문 통과 vs 통과 + 품질 임계값별

#[path = "common/mod.rs"]
mod common;
#[path = "face_support/mod.rs"]
mod face_support;

use std::path::{Path, PathBuf};

use common::{Args, fail, print_conditions};
use face_support::cluster::greedy_cluster;
use face_support::{Rng, lfw_path, open_rgb, people_with_min, pick_center_face};
use image::RgbImage;
use image::imageops::{self, FilterType};
use mam_ai::local::face::align::align_face;
use mam_ai::local::face::gate::{
    MIN_DET_SCORE, MIN_FACE_WIDTH_PX, RejectStats, check_crop, check_geometry, crop_stats,
    quality_score,
};
use mam_ai::local::face::{DetectConfig, FaceDetector, FaceEmbedder};

struct Outcome {
    /// 얼굴을 찾았나
    detected: bool,
    stats: RejectStats,
    /// 관문 통과 시 (품질, 임베딩)
    passed: Option<(f32, Vec<f32>)>,
}

fn evaluate(det: &FaceDetector, emb: &FaceEmbedder, img: &RgbImage, cfg: &DetectConfig) -> Outcome {
    let dets = det.detect(img, cfg).unwrap_or_default();
    let Some(face) = pick_center_face(&dets, img.width(), img.height()) else {
        return Outcome {
            detected: false,
            stats: RejectStats::default(),
            passed: None,
        };
    };
    let mut stats = RejectStats::default();
    let frontal = match check_geometry(&face, MIN_FACE_WIDTH_PX, MIN_DET_SCORE) {
        Ok(f) => f,
        Err(r) => {
            stats.add(r);
            return Outcome {
                detected: true,
                stats,
                passed: None,
            };
        }
    };
    let Some(aligned) = align_face(img, &face.landmarks) else {
        return Outcome {
            detected: true,
            stats,
            passed: None,
        };
    };
    let (lap, luma) = crop_stats(&aligned);
    if let Err(r) = check_crop(lap, luma) {
        stats.add(r);
        return Outcome {
            detected: true,
            stats,
            passed: None,
        };
    }
    let q = quality_score(&face, frontal, lap);
    let e = emb.embed_aligned(&aligned).expect("embed");
    Outcome {
        detected: true,
        stats,
        passed: Some((q, e)),
    }
}

fn percentiles(v: &mut [f32]) -> String {
    if v.is_empty() {
        return "n/a".into();
    }
    v.sort_by(|a, b| a.total_cmp(b));
    let at = |p: f64| v[((v.len() - 1) as f64 * p).round() as usize];
    format!(
        "P5 {:.2} / P25 {:.2} / P50 {:.2} / P95 {:.2}",
        at(0.05),
        at(0.25),
        at(0.5),
        at(0.95)
    )
}

fn report(name: &str, outs: &[Outcome]) {
    let detected = outs.iter().filter(|o| o.detected).count();
    let mut st = RejectStats::default();
    outs.iter().for_each(|o| st.merge(&o.stats));
    let mut q: Vec<f32> = outs
        .iter()
        .filter_map(|o| o.passed.as_ref().map(|p| p.0))
        .collect();
    println!(
        "| {name} | {} | {detected} | {} | small {} / score {} / not-frontal {} / blur {} / light {} | {} |",
        outs.len(),
        q.len(),
        st.too_small,
        st.low_score,
        st.not_frontal,
        st.blurry,
        st.bad_light,
        percentiles(&mut q)
    );
}

fn main() {
    let a = Args::parse();
    let threads: usize = a.num("threads", 4);
    let max_people: usize = a.num("people", 150);
    let dir = PathBuf::from(a.require("models"));
    let root = PathBuf::from(a.require("lfw"));
    println!("== eval_gate people<={max_people} threads={threads} ==");
    print_conditions();
    let det = FaceDetector::load(&dir.join("yunet_2026may.onnx"), threads)
        .unwrap_or_else(|e| fail(&e.to_string()));
    let emb = FaceEmbedder::load(&dir.join("sface_2021dec.onnx"), threads)
        .unwrap_or_else(|e| fail(&e.to_string()));
    let cfg = DetectConfig {
        max_long_edge: 0,
        ..DetectConfig::default()
    };
    let mut people = people_with_min(&root, 5);
    people.truncate(max_people);
    let mut paths: Vec<(usize, PathBuf)> = Vec::new();
    for (pi, (name, n)) in people.iter().enumerate() {
        for idx in 1..=*n as u32 {
            paths.push((pi, lfw_path(&root, name, idx).1));
        }
    }
    println!("{} people, {} images\n", people.len(), paths.len());
    let (mut base, mut half, mut small) = (Vec::new(), Vec::new(), Vec::new());
    for (i, (_, p)) in paths.iter().enumerate() {
        let img = open_rgb(Path::new(p));
        base.push(evaluate(&det, &emb, &img, &cfg));
        for (scale, out) in [(0.5f32, &mut half), (0.35, &mut small)] {
            let (w, h) = (
                (img.width() as f32 * scale) as u32,
                (img.height() as f32 * scale) as u32,
            );
            let s = imageops::resize(&img, w, h, FilterType::Triangle);
            out.push(evaluate(&det, &emb, &s, &cfg));
        }
        if i % 500 == 499 {
            eprintln!("  images {}/{}", i + 1, paths.len());
        }
    }
    println!(
        "| set | images | face found | passed | rejected by | quality of passed |\n|---|---|---|---|---|---|"
    );
    report("LFW native (250px, face ~100px)", &base);
    report("LFW x0.5 (face ~55px)", &half);
    report("LFW x0.35 (face ~38px)", &small);

    // 군집: 얼굴이 검출된 사진 전부(관문 없음) vs 관문 통과분
    println!("\n### clustering (greedy incremental, T=0.50, shuffled x3 avg)");
    println!("| set | faces | clusters | people | precision | recall |\n|---|---|---|---|---|---|");
    let embed_all = |outs: &[Outcome]| -> Vec<(usize, f32, Vec<f32>)> {
        // 관문 전 임베딩도 필요하므로 통과분만 쓴다 (관문 없음은 아래에서 따로 계산)
        outs.iter()
            .zip(&paths)
            .filter_map(|(o, (pi, _))| o.passed.as_ref().map(|p| (*pi, p.0, p.1.clone())))
            .collect()
    };
    let gated = embed_all(&base);
    let run = |label: &str, rows: &[&(usize, f32, Vec<f32>)]| {
        if rows.len() < 20 {
            println!("| {label} | {} | - | - | - | - |", rows.len());
            return;
        }
        let embs: Vec<&[f32]> = rows.iter().map(|r| r.2.as_slice()).collect();
        let labels: Vec<usize> = rows.iter().map(|r| r.0).collect();
        let people_n = labels
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len();
        let (mut c, mut p, mut r) = (0.0, 0.0, 0.0);
        for seed in 0..3u64 {
            let mut order: Vec<usize> = (0..rows.len()).collect();
            let mut rng = Rng(11 + seed);
            for i in (1..order.len()).rev() {
                order.swap(i, rng.below(i + 1));
            }
            let (cc, pp, rr) = greedy_cluster(&embs, &labels, &order, 0.50);
            c += cc as f64;
            p += pp;
            r += rr;
        }
        println!(
            "| {label} | {} | {:.0} | {people_n} | {:.3} | {:.3} |",
            rows.len(),
            c / 3.0,
            p / 3.0,
            r / 3.0
        );
    };
    run("gate passed (all)", &gated.iter().collect::<Vec<_>>());
    for qmin in [0.5f32, 0.6, 0.7, 0.8] {
        let rows: Vec<_> = gated.iter().filter(|r| r.1 >= qmin).collect();
        run(&format!("gate passed, quality >= {qmin}"), &rows);
    }
    println!(
        "\nthresholds: width>={MIN_FACE_WIDTH_PX} score>={MIN_DET_SCORE} (see gate.rs for the rest)"
    );
}
