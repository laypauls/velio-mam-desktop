//! 구성 보기 "분류되지 않음" 제외 측정 (명세 §9) — 합성 자산 N 개(기본 100만)에 구성 두 개를 만들어
//! 집계(캐시 미스·적중)·분류되지 않음 페이지·희소 최악·지문을 잰다. 실제 경로 그대로 `StructService` 를 부른다.
//!
//! 실행: `cargo run -p mam-core --release --example struct_bench -- --assets 1000000 --iters 30 [--hidden 0|1] [--dir target/bench-struct] [--reuse 1]`
//! 끝나면 `--dir`(수 GB) 을 **지운다** — 로그·결과 표만 남긴다 (project.md 함정). 합성 메타데이터만으로 UI 성능을 판단하지 않는다.
//!
//! 데이터셋 D1 (영상, P = `movies`·Q = `tv` 서로 제외, P minMembers 1·Q minMembers 2, minConfidence 0.6):
//!   A TV 회차 83.5% (P null · Q 시즌 노드) / B 영화 시리즈 1.5% (P 루트 노드 · Q null) / C 단독 영화 12% (P 편 1개짜리 루트 노드 · Q null) /
//!   D P 확인 필요 0.2% (P 신뢰도 0.3 · Q null) / E Q 확인 필요 0.3% (P null · Q 신뢰도 0.3) / F 어디에도 없음 2.5%.
//! 예상(숨김 0): P 분류되지 않음 = E + F, Q 분류되지 않음 = D + F. `--hidden 1` 이면 자산 1% 가 숨김 폴더 — 값이 그만큼 작다.
//! 희소 최악용 세 번째 구성 `sparse` = 전체가 한 노드이고 `n / 50` 번째 자산만 null (분류되지 않음 ≈ 50건).
//! 위치: 짝수 id(숨김 폴더 몫 제외)는 오프라인 볼륨 2.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use mam_core::SharedClock;
use mam_core::plugin_struct::{ExcludeRef, NodeSel, PageRequest, StructParams, StructService};
use mam_db::plugin_registry::{ensure, ensure_provider};
use mam_db::plugin_struct::members::bump_generation;
use mam_db::{DbPool, Priority, SystemClock, migrate, open};

const PLUGIN: &str = "com.bench.series";

fn arg(name: &str) -> Option<String> {
    let a: Vec<String> = std::env::args().collect();
    a.iter()
        .position(|x| x == &format!("--{name}"))
        .and_then(|i| a.get(i + 1).cloned())
}

fn pct(sorted: &[f64], p: f64) -> f64 {
    let idx = ((p / 100.0) * (sorted.len() as f64 - 1.0)).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

/// `f` 를 `iters` 번 실행해 표 한 줄을 찍는다 — 첫 실행(ms)은 따로, P50/P95/P99 는 전체 기준
fn row(name: &str, budget: &str, iters: usize, mut f: impl FnMut(usize) -> String) {
    let mut v = Vec::with_capacity(iters);
    let mut first = 0.0;
    let mut note = String::new();
    for i in 0..iters {
        let t = Instant::now();
        let n = f(i);
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        if i == 0 {
            first = ms;
            note = n;
        }
        v.push(ms);
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    println!(
        "| {name} | {iters} | {first:.1} | {:.1} / {:.1} / {:.1} | {budget} | {note} |",
        pct(&v, 50.0),
        pct(&v, 95.0),
        pct(&v, 99.0)
    );
}

fn generate(dir: &Path, n: u64, hidden: bool) -> (i64, i64, i64, i64) {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).unwrap();
    let t = Instant::now();
    let mut conn = open(&dir.join("mam.sqlite")).unwrap();
    migrate(&mut conn, &dir.join("backups"), &SystemClock).unwrap();
    conn.pragma_update(None, "synchronous", "OFF").unwrap();
    for (id, key, avail) in [(1, "v1", "online"), (2, "v2", "offline")] {
        conn.execute(
            "INSERT INTO volumes (volume_id, kind, volume_key, label, last_mount_point, availability, last_seen_at)
             VALUES (?1, 'fixed', ?2, ?2, 'C:/Media', ?3, 0)",
            rusqlite::params![id, key, avail],
        )
        .unwrap();
    }
    for (rel, h) in [("lib", 0), ("hid", i64::from(hidden))] {
        conn.execute(
            "INSERT INTO managed_folders (volume_id, rel_root, path_key, display_path, created_at, hidden, enabled)
             VALUES (1, ?1, ?1, ?1, 0, ?2, 1)",
            rusqlite::params![rel, h],
        )
        .unwrap();
    }
    let pr = ensure(&conn, PLUGIN).unwrap();
    let (vp, vq, vs) = (
        ensure_provider(&conn, pr, "movies").unwrap(),
        ensure_provider(&conn, pr, "tv").unwrap(),
        ensure_provider(&conn, pr, "sparse").unwrap(),
    );
    let tx = conn.transaction().unwrap();
    let seq =
        format!("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {n})");
    tx.execute_batch(&format!(
        "{seq} INSERT INTO media_assets (asset_id, media_type, file_size, modified_at, created_at, updated_at)
         SELECT i, 'video', 1000 + i % 5000, i, 0, 0 FROM n;
         {seq} INSERT INTO file_locations (asset_id, volume_id, rel_path, path_key, last_seen_at)
         SELECT i, CASE WHEN i % 100 = 0 OR i % 2 = 1 THEN 1 ELSE 2 END,
                CASE WHEN {h} AND i % 100 = 0 THEN 'hid' ELSE 'lib' END || '/f' || i || '.mp4',
                CASE WHEN {h} AND i % 100 = 0 THEN 'hid' ELSE 'lib' END || '/f' || i || '.mp4', 0 FROM n;",
        h = i64::from(hidden)
    ))
    .unwrap();

    // 노드: P 영화 시리즈 루트 n/200 · 작은 루트 n/10, Q 시리즈 루트 n/50(+ 시즌 하위 1개씩), sparse 루트 1
    let (np, nc, nq) = ((n / 200).max(1), (n / 10).max(1), (n / 50).max(1));
    let nodes = |vr: i64, prefix: &str, count: u64| {
        format!(
            "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < {})
             INSERT INTO plugin_struct_nodes (plugin_ref, provider_ref, parent_id, depth, key_path, title, sort_key, updated_at)
             SELECT {pr}, {vr}, NULL, 1, '{prefix}' || i, '{prefix}' || i, NULL, 0 FROM n;",
            count - 1
        )
    };
    tx.execute_batch(&format!(
        "{} {} {} {}
         INSERT INTO plugin_struct_nodes (plugin_ref, provider_ref, parent_id, depth, key_path, title, sort_key, updated_at)
         SELECT {pr}, {vq}, node_id, 2, key_path || '/1', title, NULL, 0 FROM plugin_struct_nodes
         WHERE plugin_ref = {pr} AND provider_ref = {vq} AND depth = 1;",
        nodes(vp, "m", np),
        nodes(vp, "x", nc),
        nodes(vq, "k", nq),
        nodes(vs, "s", 1),
    ))
    .unwrap();

    // 소속 — id 구간으로 무리를 나눈다 (A < B < C < D < E < F)
    let a = n * 835 / 1000;
    let b = a + n * 15 / 1000;
    let c = b + n * 120 / 1000;
    let d = c + n * 2 / 1000;
    let e = d + n * 3 / 1000;
    let node = |vr: i64, key: &str| {
        format!(
            "(SELECT node_id FROM plugin_struct_nodes WHERE plugin_ref = {pr} AND provider_ref = {vr} AND key_path = {key})"
        )
    };
    let member = |vr: i64, node: &str, sort: &str, conf: &str| {
        format!(
            "{seq} INSERT INTO plugin_struct_members (plugin_ref, provider_ref, asset_id, node_id, sort_key, confidence, updated_at)
             SELECT {pr}, {vr}, i, {node}, {sort}, {conf}, 0 FROM n;"
        )
    };
    let padded = "printf('%08d', i)";
    let p_node = format!(
        "CASE WHEN i <= {a} THEN NULL WHEN i <= {b} OR (i > {c} AND i <= {d}) THEN {m}
              WHEN i <= {c} THEN {x} ELSE NULL END",
        m = node(vp, &format!("'m' || (i % {np})")),
        x = node(vp, &format!("'x' || (i % {nc})")),
    );
    let p_sort = format!("CASE WHEN i > {b} AND i <= {c} THEN '1' ELSE {padded} END");
    let p_conf = format!("CASE WHEN i > {c} AND i <= {d} THEN 0.3 ELSE 1.0 END");
    let q_node = format!(
        "CASE WHEN i <= {a} OR (i > {d} AND i <= {e}) THEN {k} ELSE NULL END",
        k = node(vq, &format!("'k' || (i % {nq}) || '/1'")),
    );
    let q_conf = format!("CASE WHEN i > {d} AND i <= {e} THEN 0.3 ELSE 1.0 END");
    // 나머지 1 — `i % k = 0` 은 100 의 배수(= `--hidden 1` 의 숨김 폴더 몫)와 겹쳐 전부 숨겨져 0건이 됐다
    let s_node = format!(
        "CASE WHEN i % {} = 1 THEN NULL ELSE {} END",
        (n / 50).max(2),
        node(vs, "'s0'")
    );
    for sql in [
        member(vp, &p_node, &p_sort, &p_conf),
        member(vq, &q_node, padded, &q_conf),
        member(vs, &s_node, padded, "1.0"),
    ] {
        tx.execute_batch(&sql).unwrap();
    }
    tx.commit().unwrap();
    conn.execute_batch("ANALYZE").unwrap();
    println!("generate: {:.1}s ({n} assets)", t.elapsed().as_secs_f64());
    (pr, vp, vq, vs)
}

fn dir_size(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| match e.metadata() {
                    Ok(m) if m.is_dir() => dir_size(&e.path()),
                    Ok(m) => m.len(),
                    Err(_) => 0,
                })
                .sum()
        })
        .unwrap_or(0)
}

fn req(sel: NodeSel, limit: usize) -> PageRequest {
    PageRequest {
        sel,
        limit,
        cursor: None,
        backward: false,
        at: None,
        include_missing: false,
        online_volumes: None,
        media_types: vec![],
    }
}

fn main() {
    let n: u64 = arg("assets")
        .and_then(|v| v.parse().ok())
        .unwrap_or(1_000_000);
    let iters: usize = arg("iters").and_then(|v| v.parse().ok()).unwrap_or(30);
    let hidden = arg("hidden").is_none_or(|v| v != "0");
    let dir: PathBuf = arg("dir").map_or_else(|| "target/bench-struct".into(), PathBuf::from);
    // `--reuse 1` — 이미 만든 데이터셋을 다시 쓴다 (같은 `--assets`·`--hidden` 으로 만든 것이어야 한다). 개발 중 반복 측정용
    let (pr, vp) = if arg("reuse").is_some_and(|v| v == "1") {
        let conn = open(&dir.join("mam.sqlite")).unwrap();
        let pr = mam_db::plugin_registry::lookup(&conn, PLUGIN)
            .unwrap()
            .unwrap();
        let vp = mam_db::plugin_registry::lookup_provider(&conn, pr, "movies")
            .unwrap()
            .unwrap();
        (pr, vp)
    } else {
        let (pr, vp, _vq, _vs) = generate(&dir, n, hidden);
        (pr, vp)
    };

    let db = dir.join("mam.sqlite");
    let pool = Arc::new(DbPool::open(&db, 2).unwrap());
    let clock: SharedClock = Arc::new(SystemClock);
    let svc = StructService::new(Arc::clone(&pool), clock);
    let tv = |min_confidence: f64| ExcludeRef {
        provider_id: "tv".into(),
        asset_kinds: vec![],
        min_confidence,
    };
    let p_params = |exclude: bool| StructParams {
        asset_kinds: vec![],
        min_members: 1,
        min_confidence: 0.6,
        exclude_by: if exclude { vec![tv(0.6)] } else { vec![] },
    };
    let q_params = StructParams {
        asset_kinds: vec![],
        min_members: 2,
        min_confidence: 0.6,
        exclude_by: vec![ExcludeRef {
            provider_id: "movies".into(),
            asset_kinds: vec![],
            min_confidence: 0.6,
        }],
    };
    let sparse = StructParams {
        asset_kinds: vec![],
        min_members: 1,
        min_confidence: 0.6,
        exclude_by: vec![],
    };
    let (pe, pn) = (p_params(true), p_params(false));
    let census = |provider: &str, p: &StructParams| svc.census(PLUGIN, provider, p).unwrap();
    let bump = || {
        pool.write(Priority::High, move |c| {
            let tx = c.transaction()?;
            bump_generation(&tx, pr, vp)?;
            tx.commit()?;
            Ok(())
        })
        .unwrap();
    };

    // 수치 검증 (숨김 0 이면 정확, 아니면 숨김 몫만큼 작다)
    let (cp, cq) = (census("movies", &pe), census("tv", &q_params));
    let n_of = |per_mille: u64| n * per_mille / 1000;
    let (exp_p, exp_q) = (n_of(28), n_of(27));
    println!(
        "P unclassified {} (예상 {exp_p}) · excluded {} / Q unclassified {} (예상 {exp_q}) / hidden={hidden}",
        cp.unclassified, cp.excluded, cq.unclassified
    );
    let tol = |got: i64, exp: u64| {
        (got as f64 - exp as f64).abs() <= exp as f64 * if hidden { 0.02 } else { 0.0 }
    };
    assert!(
        tol(cp.unclassified, exp_p) && tol(cq.unclassified, exp_q),
        "수치 검증 실패"
    );

    println!(
        "\n| 항목 | 횟수 | 첫 실행 ms | P50 / P95 / P99 ms | 목표 P95 | 비고 |\n|---|---|---|---|---|---|"
    );
    // M1 — 집계 캐시 미스 (gens +1 강제), 제외 있음/없음
    row("M1 집계 미스(제외 있음)", "<= 2000", iters, |_| {
        bump();
        format!("unclassified {}", census("movies", &pe).unclassified)
    });
    row(
        "M1 집계 미스(제외 없음)",
        "+35% 이내",
        iters,
        |_| {
            bump();
            format!("unclassified {}", census("movies", &pn).unclassified)
        },
    );
    census("movies", &pe);
    row("M1b 집계 적중", "<= 50", iters, |_| {
        format!("{}", census("movies", &pe).unclassified)
    });
    // M2 — 분류되지 않음 첫·다음 페이지 (limit 100)
    let first = svc
        .page(PLUGIN, "movies", &pe, &req(NodeSel::Unclassified, 100))
        .unwrap();
    row(
        "M2 분류되지 않음 첫 페이지",
        "<= 300",
        iters,
        |_| {
            format!(
                "{} rows",
                svc.page(PLUGIN, "movies", &pe, &req(NodeSel::Unclassified, 100))
                    .unwrap()
                    .ids
                    .len()
            )
        },
    );
    let mut next = req(NodeSel::Unclassified, 100);
    next.cursor = first.next_cursor.clone();
    row(
        "M2 분류되지 않음 다음 페이지",
        "<= 300",
        iters,
        |_| {
            format!(
                "{} rows",
                svc.page(PLUGIN, "movies", &pe, &next).unwrap().ids.len()
            )
        },
    );
    row(
        "M2b 희소 최악(≈50건 첫 페이지)",
        "<= 2000 (첫 실행 = 집계 캐시 미스 포함, 이후 = 목록 경로)",
        iters,
        |_| {
            let p = svc
                .page(PLUGIN, "sparse", &sparse, &req(NodeSel::Unclassified, 100))
                .unwrap();
            format!("{} rows / total {}", p.ids.len(), p.total)
        },
    );
    // M5 — 지문(제외 1개)
    row("M5 지문(제외 1개)", "<= 2", iters, |_| {
        format!("{}", svc.fingerprint(PLUGIN, "movies", &pe).unwrap() % 1000)
    });

    println!(
        "\n환경: os={} cpus={} cpu={:?} release={} db={:.2} GB assets={n} hidden={hidden} 소속={} (RAM·디스크 종류는 실행자가 기록)",
        std::env::consts::OS,
        std::thread::available_parallelism().map_or(0, |v| v.get()),
        std::env::var("PROCESSOR_IDENTIFIER").unwrap_or_default(),
        !cfg!(debug_assertions),
        dir_size(&dir) as f64 / 1e9,
        n * 3
    );
    drop(svc);
    drop(pool);
    println!(
        "측정이 끝났다 — `{}` 을 지우세요 (합성 데이터).",
        dir.display()
    );
}
