//! 얼굴 검출·임베딩 속도·RSS 측정 (P0 PoC). 스레드·대상별로 **프로세스를 나눠** 실행해 RSS 가 섞이지 않게 한다.
//!
//! 검출: `bench_face --what det --models <dir> --lfw <lfw> --threads 4 --count 60`
//!   1920x1080 캔버스(얼굴 8개, 너비 64px)를 긴 변 640/1024/1280 으로 줄여 전처리(`pre`)와 추론+해석(`infer`)을 따로 잰다.
//! 임베딩: `bench_face --what emb32|emb8 ...` - 정렬된 112x112 얼굴 1개당 지연 (+ 정렬 워프 시간).
//! 각 측정은 워밍업 5회를 제외한다.

#[path = "common/mod.rs"]
mod common;
#[path = "face_support/mod.rs"]
mod face_support;

use std::path::Path;
use std::time::{Duration, Instant};

use common::{Args, fail, print_conditions, stats, sysinfo};
use face_support::Rng;
use face_support::small::{FACES_PER_CANVAS, build_pool, make_canvas};
use image::RgbImage;
use mam_ai::local::face::align::align_face;
use mam_ai::local::face::{DetectConfig, FaceDetector, FaceEmbedder, preprocess};

const WARMUP: usize = 5;

fn row(name: &str, lat: &[Duration]) {
    let s = stats::summarize(lat);
    println!(
        "| {name} | {} | {:.1} | {:.1} | {:.1} | {:.1} |",
        s.n, s.p50_ms, s.p95_ms, s.p99_ms, s.max_ms
    );
}

fn header() {
    println!(
        "\n| step | n | P50 (ms) | P95 (ms) | P99 (ms) | max (ms) |\n|---|---|---|---|---|---|"
    );
}

fn main() {
    let a = Args::parse();
    let what = a.require("what").to_string();
    let threads: usize = a.num("threads", 4);
    let count: usize = a.num("count", 60);
    let dir = Path::new(a.require("models"));
    let lfw = Path::new(a.require("lfw"));
    let yunet = dir.join(a.get("yunet").unwrap_or("yunet_2026may.onnx"));
    println!("\n== bench_face what={what} threads={threads} count={count} ==");
    let cond = print_conditions();
    let rss0 = sysinfo::current_rss_bytes();
    let det = FaceDetector::load(&yunet, threads).unwrap_or_else(|e| fail(&e.to_string()));
    let pool = build_pool(lfw, &det, 40);
    let canvases = pool.len() / FACES_PER_CANVAS;
    if canvases == 0 {
        fail("not enough LFW faces for a canvas");
    }
    println!("setup: {} pool faces, {canvases} canvases", pool.len());

    match what.as_str() {
        "det" => {
            let rss_loaded = sysinfo::current_rss_bytes();
            let mut rng = Rng(7);
            let imgs: Vec<RgbImage> = (0..canvases)
                .map(|c| {
                    let faces: Vec<&_> = pool[c * FACES_PER_CANVAS..(c + 1) * FACES_PER_CANVAS]
                        .iter()
                        .collect();
                    make_canvas(&faces, 64.0, &mut rng).img
                })
                .collect();
            for edge in [640u32, 1024, 1280] {
                let cfg = DetectConfig {
                    max_long_edge: edge,
                    ..DetectConfig::default()
                };
                let (mut pre, mut infer, mut total) = (Vec::new(), Vec::new(), Vec::new());
                let mut found = 0usize;
                for i in 0..WARMUP + count {
                    let img = &imgs[i % imgs.len()];
                    let t0 = Instant::now();
                    let prep = preprocess(img, edge).expect("pre");
                    let t1 = Instant::now();
                    let dets = det.detect_prepared(prep, &cfg).expect("infer");
                    let t2 = Instant::now();
                    if i >= WARMUP {
                        pre.push(t1 - t0);
                        infer.push(t2 - t1);
                        total.push(t2 - t0);
                        found += dets.len();
                    }
                }
                println!(
                    "\nlong edge {edge} (input from 1920x1080 canvas), avg faces/image found {:.1}, RSS now {:.0} MB",
                    found as f64 / count as f64,
                    sysinfo::mb(sysinfo::current_rss_bytes())
                );
                header();
                row("resize + BGR/pad (pre)", &pre);
                row("inference + decode + NMS", &infer);
                row("detect total", &total);
            }
            println!(
                "\nRSS before load / after YuNet load+pool (MB): {:.0} / {:.0}",
                sysinfo::mb(rss0),
                sysinfo::mb(rss_loaded)
            );
        }
        "emb32" | "emb8" => {
            let crops: Vec<(RgbImage, [[f32; 2]; 5])> = pool
                .iter()
                .filter_map(|f| {
                    let d = det
                        .detect(
                            &f.crop,
                            &DetectConfig {
                                max_long_edge: 0,
                                ..DetectConfig::default()
                            },
                        )
                        .ok()?;
                    Some((f.crop.clone(), d.first()?.landmarks))
                })
                .collect();
            drop(det);
            let file = if what == "emb32" {
                "sface_2021dec.onnx"
            } else {
                "sface_2021dec_int8.onnx"
            };
            let t = Instant::now();
            let emb = FaceEmbedder::load(&dir.join(a.get("sface").unwrap_or(file)), threads)
                .unwrap_or_else(|e| fail(&e.to_string()));
            let load = t.elapsed();
            let rss_loaded = sysinfo::current_rss_bytes();
            let (mut warp, mut infer) = (Vec::new(), Vec::new());
            for i in 0..WARMUP + count * 4 {
                let (crop, lm) = &crops[i % crops.len()];
                let t0 = Instant::now();
                let face = align_face(crop, lm).expect("align");
                let t1 = Instant::now();
                emb.embed_aligned(&face).expect("embed");
                let t2 = Instant::now();
                if i >= WARMUP {
                    warp.push(t1 - t0);
                    infer.push(t2 - t1);
                }
            }
            println!(
                "\n{what}: {} faces available, model load {:.0} ms",
                crops.len(),
                load.as_secs_f64() * 1000.0
            );
            header();
            row("align (landmarks -> 112x112 warp)", &warp);
            row("SFace inference (1 face)", &infer);
            println!(
                "\nRSS before load / after SFace load (MB): {:.0} / {:.0}",
                sysinfo::mb(rss0),
                sysinfo::mb(rss_loaded)
            );
        }
        other => fail(&format!("--what must be det|emb32|emb8, got {other}")),
    }
    println!(
        "peak RSS during run (MB): {:.0}",
        sysinfo::mb(sysinfo::peak_rss_bytes())
    );
    println!(
        "JSON: {{\"tool\":\"bench_face\",\"what\":\"{what}\",\"threads\":{threads},\"cpu\":{:?}}}",
        cond.cpu
    );
}
