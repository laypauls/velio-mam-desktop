//! 얼굴 검출 전처리 속도 측정 (P2) — P0 의 병목(`image` Triangle 축소 ~45 ms)을 제품 경로(디코딩 단계의 `thumbnail` 축소)와 비교한다.
//!
//! `bench_face_pre [--count 30]` — 모델 파일이 필요 없다. 입력은 사진과 비슷하게 매끈한 그라디언트 + 약한 잡음의 합성 이미지
//! (12MP 4000x3000, 1080p). 합성 데이터라 JPEG 디코딩 시간은 실제 사진과 다를 수 있다 — 조건과 함께 읽을 것.
//!   A  = 옛 경로: `preprocess(원본, 1280)` (검출기 안에서 Triangle 축소 + BGR/패딩)
//!   B1 = 새 경로 축소: `DynamicImage::thumbnail(1280)` (디코딩 단계 — `mam_media::analysis`)
//!   B2 = 새 경로 전처리: `preprocess(1280 이하 이미지, 1280)` (축소 없이 BGR/패딩만)
//!   JPEG = 12MP JPEG 디코딩 (참고)

#[path = "common/mod.rs"]
mod common;

use std::time::{Duration, Instant};

use common::{Args, print_conditions, stats};
use image::{DynamicImage, RgbImage};
use mam_ai::local::face::preprocess;

const WARMUP: usize = 3;

fn photo_like(w: u32, h: u32) -> RgbImage {
    let mut s = 0x9E37_79B9u32;
    RgbImage::from_fn(w, h, |x, y| {
        s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let n = (s >> 29) as u8; // 0..7
        let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
        image::Rgb([
            (fx * 200.0) as u8 + n,
            (fy * 180.0) as u8 + n,
            (((fx + fy) * 100.0) as u8) + n,
        ])
    })
}

fn time<T>(count: usize, mut f: impl FnMut() -> T) -> Vec<Duration> {
    (0..WARMUP + count)
        .filter_map(|i| {
            let t = Instant::now();
            std::hint::black_box(f());
            (i >= WARMUP).then(|| t.elapsed())
        })
        .collect()
}

fn row(name: &str, lat: &[Duration]) {
    let s = stats::summarize(lat);
    println!(
        "| {name} | {} | {:.1} | {:.1} | {:.1} | {:.1} |",
        s.n, s.p50_ms, s.p95_ms, s.p99_ms, s.max_ms
    );
}

fn main() {
    let a = Args::parse();
    let count: usize = a.num("count", 30);
    println!("\n== bench_face_pre count={count} (release 로 실행할 것) ==");
    print_conditions();
    for (w, h) in [(4000u32, 3000u32), (1920, 1080)] {
        let img = photo_like(w, h);
        let dynimg = DynamicImage::ImageRgb8(img.clone());
        let small = dynimg.thumbnail(1280, 1280).to_rgb8();
        let mut jpeg = std::io::Cursor::new(Vec::new());
        dynimg
            .write_to(&mut jpeg, image::ImageFormat::Jpeg)
            .expect("encode jpeg");
        let jpeg = jpeg.into_inner();
        println!(
            "\ninput {w}x{h} -> {}x{} ({} KB JPEG)\n\n| step | n | P50 (ms) | P95 (ms) | P99 (ms) | max (ms) |\n|---|---|---|---|---|---|",
            small.width(),
            small.height(),
            jpeg.len() / 1024
        );
        row(
            "A  old: preprocess(original, 1280) = Triangle resize + BGR/pad",
            &time(count, || preprocess(&img, 1280).expect("pre")),
        );
        row(
            "B1 new: DynamicImage::thumbnail(1280)",
            &time(count, || dynimg.thumbnail(1280, 1280)),
        );
        row(
            "B2 new: preprocess(<=1280, 1280) = BGR/pad only",
            &time(count, || preprocess(&small, 1280).expect("pre")),
        );
        row(
            "B1+B2 new total (resize + preprocess)",
            &time(count, || {
                let s = dynimg.thumbnail(1280, 1280).to_rgb8();
                preprocess(&s, 1280).expect("pre")
            }),
        );
        row(
            "JPEG decode (reference)",
            &time(count, || image::load_from_memory(&jpeg).expect("decode")),
        );
    }
}
