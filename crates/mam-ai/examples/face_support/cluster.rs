//! LFW 군집화 측정 - 탐욕 증분 군집(인물 평균과 코사인 비교)과 쌍 정밀도·재현율.

use std::collections::HashMap;
use std::path::Path;

use super::{Cache, Rng, lfw_path, people_with_min};

fn choose2(n: usize) -> f64 {
    (n * n.saturating_sub(1) / 2) as f64
}

/// (군집 수, 쌍 정밀도, 쌍 재현율). `labels` 는 정답 인물 번호, `order` 는 처리 순서.
pub fn greedy_cluster(
    embs: &[&[f32]],
    labels: &[usize],
    order: &[usize],
    t: f32,
) -> (usize, f64, f64) {
    let dim = embs[0].len();
    let mut sums: Vec<Vec<f32>> = Vec::new();
    let mut units: Vec<Vec<f32>> = Vec::new();
    let mut assign = vec![0usize; embs.len()];
    for &i in order {
        let best = units
            .iter()
            .enumerate()
            .map(|(c, u)| (c, u.iter().zip(embs[i]).map(|(a, b)| a * b).sum::<f32>()))
            .max_by(|a, b| a.1.total_cmp(&b.1));
        let c = match best {
            Some((c, s)) if s >= t => c,
            _ => {
                sums.push(vec![0.0; dim]);
                units.push(vec![0.0; dim]);
                sums.len() - 1
            }
        };
        sums[c].iter_mut().zip(embs[i]).for_each(|(s, e)| *s += e);
        let norm = sums[c].iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-12);
        units[c]
            .iter_mut()
            .zip(&sums[c])
            .for_each(|(u, s)| *u = s / norm);
        assign[i] = c;
    }
    let mut joint: HashMap<(usize, usize), usize> = HashMap::new();
    let (mut per_cluster, mut per_label) = (vec![0usize; units.len()], HashMap::new());
    for (i, &c) in assign.iter().enumerate() {
        *joint.entry((c, labels[i])).or_default() += 1;
        per_cluster[c] += 1;
        *per_label.entry(labels[i]).or_insert(0usize) += 1;
    }
    let tp: f64 = joint.values().map(|&n| choose2(n)).sum();
    let pred: f64 = per_cluster.iter().map(|&n| choose2(n)).sum();
    let truth: f64 = per_label.values().map(|&n| choose2(n)).sum();
    (units.len(), tp / pred.max(1.0), tp / truth.max(1.0))
}

pub fn cluster(cache: &mut Cache, root: &Path) {
    let people = people_with_min(root, 5);
    println!(
        "\n### (b) greedy incremental clustering, people with >= 5 images: {}",
        people.len()
    );
    let (mut keys, mut labels) = (Vec::new(), Vec::new());
    for (pi, (name, n)) in people.iter().enumerate() {
        for idx in 1..=*n as u32 {
            keys.push(lfw_path(root, name, idx).0);
            labels.push(pi);
        }
    }
    let mut kept = Vec::new();
    for (i, k) in keys.iter().enumerate() {
        if cache.get(k).detected {
            kept.push(i);
        }
        if i % 1000 == 999 {
            eprintln!("  images {}/{}", i + 1, keys.len());
        }
    }
    // 얼굴이 검출된 이미지만 쓴다 (검출 실패는 파이프라인에서 얼굴로 취급되지 않는다). 사람 수는 다시 센다.
    let lab: Vec<usize> = kept.iter().map(|&i| labels[i]).collect();
    let mut counts: HashMap<usize, usize> = HashMap::new();
    lab.iter().for_each(|l| *counts.entry(*l).or_default() += 1);
    println!(
        "images: {} total, {} with a detected face used ({} dropped), true identities among used: {}",
        keys.len(),
        kept.len(),
        keys.len() - kept.len(),
        counts.len()
    );
    let mut thresholds: Vec<f32> = (0..=12)
        .map(|k| 0.30 + 0.025 * k as f32)
        .chain([0.363])
        .collect();
    thresholds.sort_by(f32::total_cmp);
    for (name, int8) in [("SFace fp32", false), ("SFace int8", true)] {
        let embs: Vec<&[f32]> = kept
            .iter()
            .map(|&i| {
                let r = cache.peek(&keys[i]);
                if int8 {
                    r.e8.as_slice()
                } else {
                    r.e32.as_slice()
                }
            })
            .collect();
        println!(
            "\n{name} (mean of 3 shuffled orders)\n\n| T | clusters (true {}) | precision | recall | F1 |\n|---|---|---|---|---|",
            counts.len()
        );
        for &t in &thresholds {
            let (mut nc, mut p, mut r) = (0.0, 0.0, 0.0);
            for seed in 1..=3u64 {
                let mut order: Vec<usize> = (0..kept.len()).collect();
                Rng(0x9E37_79B9_7F4A_7C15 ^ seed).shuffle(&mut order);
                let (c, pp, rr) = greedy_cluster(&embs, &lab, &order, t);
                nc += c as f64 / 3.0;
                p += pp / 3.0;
                r += rr / 3.0;
            }
            println!(
                "| {t:.3} | {nc:.0} | {:.4} | {:.4} | {:.4} |",
                p,
                r,
                2.0 * p * r / (p + r).max(1e-12)
            );
        }
    }
}
