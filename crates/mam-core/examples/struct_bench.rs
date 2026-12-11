//! 구성 보기 "분류되지 않음" 제외 측정 (명세 §9) — 합성 자산 N 개(기본 100만)에 구성 두 개를 만들어
//! 집계(캐시 미스·적중)·분류되지 않음 페이지·희소 최악·지문을 잰다. 실제 경로 그대로 `StructService` 를 부른다.
//!
//! 실행: `cargo run -p mam-core --release --example struct_bench -- --assets 1000000 --iters 30 [--hidden 0|1] [--dir target/bench-struct] [--reuse 1] [--groups 1]`
//! `--groups 1` — 라이브러리 그룹 측정 (명세 §7.1): 관리 폴더 `lib0`~`lib9`(각 ≈10%) + 숨김 `hid`, 경로 `lib{i%10}/f{i}.mp4`, 그룹 G10·G50·G100·G0·GH.
//! 그룹 단언(Σ 그룹 노드 건수 == 범위 안 직접 COUNT, G100 집계 == 전역 집계) 뒤 G1·G1b·G2·G3·G3b·G4·G5·MEM 을 잰다 (`--skip-global 1`·`--skip-g1 1` = 전역·G1 행은 1회만). 숨김 폴더가 필요하므로 `--hidden 0` 과 함께 쓸 수 없다.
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
use mam_core::library_groups::LibraryGroups;
use mam_core::plugin_struct::{
    ExcludeRef, NodeSel, PageRequest, StructParams, StructScope, StructService, cache,
};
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
fn row(name: &str, budget: &str, iters: usize, mut f: impl FnMut(usize) -> String) -> f64 {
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
    pct(&v, 95.0)
}

fn generate(dir: &Path, n: u64, hidden: bool, groups: bool) -> (i64, i64, i64, i64) {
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
    // `--groups 1` — 관리 폴더 lib0~lib9 (각 ≈10%) + hid, 아니면 lib + hid 두 개. 폴더 볼륨은 아래 위치 규칙을 따른다 —
    // 홀수 id 는 볼륨 1(온라인)·짝수 id 는 볼륨 2(오프라인)이므로 `lib{홀수}` = 볼륨 1, `lib{짝수}` = 볼륨 2, `hid` = 볼륨 1
    // (폴더 범위는 볼륨까지 맞아야 소속이다 — 모든 폴더를 볼륨 1 에 두면 오프라인 자산이 어느 그룹에도 들지 않는다)
    let folders: Vec<(String, i64, i64)> = if groups {
        (0..10)
            .map(|k| (format!("lib{k}"), 0, if k % 2 == 1 { 1 } else { 2 }))
            .chain([("hid".to_owned(), i64::from(hidden), 1)])
            .collect()
    } else {
        vec![
            ("lib".to_owned(), 0, 1),
            ("hid".to_owned(), i64::from(hidden), 1),
        ]
    };
    for (rel, h, vol) in &folders {
        conn.execute(
            "INSERT INTO managed_folders (volume_id, rel_root, path_key, display_path, created_at, hidden, enabled)
             VALUES (?3, ?1, ?1, ?1, 0, ?2, 1)",
            rusqlite::params![rel, h, vol],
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
                {loc} || '/f' || i || '.mp4',
                {loc} || '/f' || i || '.mp4', 0 FROM n;",
        loc = format!(
            "CASE WHEN {h} AND i % 100 = 0 THEN 'hid' ELSE {lib} END",
            h = i64::from(hidden),
            lib = if groups { "'lib' || (i % 10)" } else { "'lib'" }
        )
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
    let groups = arg("groups").is_some_and(|v| v == "1");
    assert!(
        !groups || hidden,
        "--groups 1 은 숨김 폴더가 필요하다 (--hidden 0 과 함께 쓸 수 없다)"
    );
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
        let (pr, vp, _vq, _vs) = generate(&dir, n, hidden, groups);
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
    // `--skip-global 1` — 전역 행(M1·M2·M5)은 1회만 잰다 (그룹 행만 다시 잴 때)
    let g_iters = if arg("skip-global").is_some_and(|v| v == "1") {
        1
    } else {
        iters
    };
    // M1 — 집계 캐시 미스 (gens +1 강제), 제외 있음/없음
    let m1_p95 = row(
        "M1 집계 미스(제외 있음)",
        "<= 2000",
        g_iters,
        |_| {
            bump();
            format!("unclassified {}", census("movies", &pe).unclassified)
        },
    );
    row(
        "M1 집계 미스(제외 없음)",
        "+35% 이내",
        g_iters,
        |_| {
            bump();
            format!("unclassified {}", census("movies", &pn).unclassified)
        },
    );
    census("movies", &pe);
    row("M1b 집계 적중", "<= 50", g_iters, |_| {
        format!("{}", census("movies", &pe).unclassified)
    });
    // M2 — 분류되지 않음 첫·다음 페이지 (limit 100)
    let first = svc
        .page(PLUGIN, "movies", &pe, &req(NodeSel::Unclassified, 100))
        .unwrap();
    row(
        "M2 분류되지 않음 첫 페이지",
        "<= 300",
        g_iters,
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
        g_iters,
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
        g_iters,
        |_| {
            let p = svc
                .page(PLUGIN, "sparse", &sparse, &req(NodeSel::Unclassified, 100))
                .unwrap();
            format!("{} rows / total {}", p.ids.len(), p.total)
        },
    );
    // M5 — 지문(제외 1개)
    row("M5 지문(제외 1개)", "<= 2", g_iters, |_| {
        format!("{}", svc.fingerprint(PLUGIN, "movies", &pe).unwrap() % 1000)
    });
    if groups {
        group_bench(
            &pool,
            &svc,
            &pe,
            GroupCtx {
                n,
                iters,
                pr,
                vp,
                m1_p95,
            },
            &bump,
        );
    }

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

/// 그룹 측정에 넘기는 값
struct GroupCtx {
    n: u64,
    iters: usize,
    pr: i64,
    vp: i64,
    /// 같은 실행의 전역 M1(제외 있음) P95 ms — G1-100 의 비교 기준
    m1_p95: f64,
}

/// 이 프로세스의 작업 집합(현재·최대) MB — Windows 전용, 실패하면 `None`
fn working_set_mb() -> Option<(f64, f64)> {
    let out = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            &format!(
                "$p = Get-Process -Id {}; \"$($p.WorkingSet64) $($p.PeakWorkingSet64)\"",
                std::process::id()
            ),
        ])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut it = text
        .split_whitespace()
        .filter_map(|v| v.parse::<f64>().ok());
    Some((it.next()? / 1e6, it.next()? / 1e6))
}

/// 라이브러리 그룹 측정 (명세 §7.1) — 단언 뒤 G1·G1b·G2·G3·G3b·G4·G5·MEM
fn group_bench(
    pool: &Arc<DbPool>,
    svc: &StructService,
    pe: &StructParams,
    ctx: GroupCtx,
    bump: &dyn Fn(),
) {
    let GroupCtx {
        n,
        iters,
        pr,
        vp,
        m1_p95,
    } = ctx;
    let clock: SharedClock = Arc::new(SystemClock);
    let lg = LibraryGroups::new(Arc::clone(pool), clock);
    let query_i64 = |sql: &str, p: &str| -> Option<i64> {
        let (sql, p) = (sql.to_owned(), p.to_owned());
        pool.read(move |c| Ok(c.query_row(&sql, [&p], |r| r.get::<_, i64>(0)).ok()))
            .unwrap()
    };
    let folder_id = |rel: &str| -> i64 {
        query_i64(
            "SELECT folder_id FROM managed_folders WHERE rel_root = ?1",
            rel,
        )
        .unwrap_or_else(|| panic!("관리 폴더 {rel} 없음 — --groups 1 로 만든 데이터셋이어야 한다"))
    };
    let lib: Vec<i64> = (0..10).map(|k| folder_id(&format!("lib{k}"))).collect();
    let hid = folder_id("hid");
    // 그룹 (`--reuse 1` 이면 이미 있다)
    let make = |name: &str, folders: &[i64]| -> i64 {
        query_i64("SELECT group_id FROM library_groups WHERE name = ?1", name)
            .unwrap_or_else(|| lg.create(name, folders).unwrap().group_id)
    };
    let (g10, g50, g100, g0, gh) = (
        make("G10", &lib[1..2]),
        make("G50", &lib[..5]),
        make("G100", &lib),
        make("G0", &[]),
        make("GH", &[hid]),
    );

    // 단언: Σ 그룹 노드 건수 == 범위 안 직접 COUNT (폴더 `libK` = 경로 키 범위 [libK/, libK0)), 그룹 자산 수·G100 == 전역
    let direct = |ks: &[usize]| -> i64 {
        ks.iter()
            .map(|&i| {
                pool.read(move |c| {
                    Ok(c.query_row(
                        "SELECT count(*) FROM file_locations l
                         JOIN media_assets a ON a.asset_id = l.asset_id AND a.status = 'active'
                         WHERE l.volume_id = ?3 AND l.detached_at IS NULL AND l.presence = 'present'
                           AND l.path_key >= ?1 AND l.path_key < ?2",
                        rusqlite::params![
                            format!("lib{i}/"),
                            format!("lib{i}0"),
                            if i % 2 == 1 { 1i64 } else { 2 }
                        ],
                        |r| r.get::<_, i64>(0),
                    ))
                })
                .unwrap()
                .unwrap()
            })
            .sum()
    };
    let census_g = |g: i64| {
        svc.census_in(StructScope::Group(g), PLUGIN, "movies", pe)
            .unwrap()
    };
    let global = svc.census(PLUGIN, "movies", pe).unwrap();
    println!("\n그룹 단언 (P = movies, 제외 tv):");
    // G10 = lib1 (온라인 볼륨), G50 = lib0~lib4 (온라인·오프라인 섞임), G100 = lib0~lib9
    let (k10, k50, k100): (Vec<usize>, Vec<usize>, Vec<usize>) =
        (vec![1], (0..5).collect(), (0..10).collect());
    for (name, g, k) in [
        ("G10", g10, &k10[..]),
        ("G50", g50, &k50[..]),
        ("G100", g100, &k100[..]),
        ("G0", g0, &[][..]),
        ("GH", gh, &[][..]),
    ] {
        let c = census_g(g);
        let sum = c.classified + c.unclassified + c.review + c.excluded;
        println!(
            "  {name}: classified {} + unclassified {} + review {} + excluded {} = {sum} / 직접 COUNT {} / unprocessed {}",
            c.classified,
            c.unclassified,
            c.review,
            c.excluded,
            direct(k),
            c.unprocessed
        );
        assert_eq!(sum, direct(k), "{name}: Σ 그룹 건수 == 직접 COUNT");
    }
    let c100 = census_g(g100);
    assert_eq!(
        (
            c100.classified,
            c100.unclassified,
            c100.review,
            c100.excluded,
            c100.unprocessed
        ),
        (
            global.classified,
            global.unclassified,
            global.review,
            global.excluded,
            global.unprocessed
        ),
        "G100 집계 == 전역 집계"
    );
    let listed = lg.list().unwrap();
    for (g, k) in [
        (g10, &k10[..]),
        (g50, &k50[..]),
        (g100, &k100[..]),
        (g0, &[][..]),
        (gh, &[][..]),
    ] {
        let v = listed.iter().find(|v| v.group_id == g).unwrap();
        assert_eq!(
            v.asset_count,
            direct(k),
            "assetCount == 직접 COUNT (group {g})"
        );
    }
    println!("  G100 == 전역 집계, assetCount == 직접 COUNT: OK (n={n})");

    println!(
        "\n| 항목 | 횟수 | 첫 실행 ms | P50 / P95 / P99 ms | 목표 P95 | 비고 |\n|---|---|---|---|---|---|"
    );
    let ws0 = working_set_mb();
    // 진단 — 집계 질의(제외 슬롯 1개)의 실제 계획 (이 데이터셋·ANALYZE 통계 기준)
    {
        let sql = format!(
            "EXPLAIN QUERY PLAN {}",
            mam_core::plugin_struct::placement::census_range_sql(1)
        );
        let plan: Vec<String> = pool
            .read(move |c| {
                let mut stmt = c.prepare(&sql)?;
                let rows = stmt.query_map(
                    rusqlite::params_from_iter(std::iter::repeat_n(1i64, 11)),
                    |r| r.get::<_, String>(3),
                )?;
                Ok(rows.collect::<Result<Vec<_>, _>>()?)
            })
            .unwrap();
        println!("  census_range_sql(1) 계획: {}", plan.join(" -> "));
    }
    // G1 — 그룹 집계 캐시 미스 (전역 세대 +1 강제 -> 그룹 지문이 달라진다)
    // `--skip-g1 1` — G1 계열(그룹 집계 미스, 가장 오래 걸린다)은 1회만 (나머지 행만 다시 잴 때)
    let g1_iters = if arg("skip-g1").is_some_and(|v| v == "1") {
        1
    } else {
        iters
    };
    let mut g100_p95 = 0.0;
    for (label, g, budget) in [
        ("G1-10 그룹 집계 미스", g10, "<= 700"),
        ("G1-50 그룹 집계 미스", g50, "<= 2500"),
        ("G1-100 그룹 집계 미스(전체)", g100, "<= 전역 M1 x 1.15"),
    ] {
        let p95 = row(label, budget, g1_iters, |_| {
            bump();
            format!("unclassified {}", census_g(g).unclassified)
        });
        if g == g100 {
            g100_p95 = p95;
        }
    }
    println!(
        "  G1-100 P95 / 전역 M1 P95 = {g100_p95:.0} / {m1_p95:.0} = {:.2} (목표 <= 1.15)",
        g100_p95 / m1_p95
    );
    // 진단 — 연결 0개 그룹의 미스: 범위 질의 없이 노드·재매핑 적재와 트리 구성만 드는 고정 비용 (G1-10 의 하한)
    row(
        "G1-0 그룹 집계 미스(연결 0개 — 고정 비용, 진단)",
        "-",
        g1_iters,
        |_| {
            bump();
            format!("unclassified {}", census_g(g0).unclassified)
        },
    );
    // G1b — 적중
    census_g(g50);
    row("G1b 그룹 집계 적중(G50)", "<= 50", iters, |_| {
        format!("{}", census_g(g50).unclassified)
    });
    // G2 — 그룹 노드 첫·다음 페이지 (G50, 가장 큰 1단 노드, limit 100)
    let scope50 = StructScope::Group(g50);
    let kids = svc
        .children_in(scope50, PLUGIN, "movies", pe, None, None, 200)
        .unwrap();
    let node = kids.items.iter().max_by_key(|i| i.count).unwrap();
    println!("  G2 노드: {} (그룹 건수 {})", node.title, node.count);
    let sel = NodeSel::Node(node.node_id);
    row(
        "G2 그룹 노드 첫 페이지(G50)",
        "<= 150",
        iters,
        |_| {
            format!(
                "{} rows",
                svc.page_in(scope50, PLUGIN, "movies", pe, &req(sel, 100))
                    .unwrap()
                    .ids
                    .len()
            )
        },
    );
    let head = svc
        .page_in(scope50, PLUGIN, "movies", pe, &req(sel, 1))
        .unwrap();
    let mut next = req(sel, 100);
    next.cursor = head.next_cursor.clone();
    row(
        "G2 그룹 노드 다음 페이지(G50)",
        "<= 150",
        iters,
        |_| {
            format!(
                "{} rows",
                svc.page_in(scope50, PLUGIN, "movies", pe, &next)
                    .unwrap()
                    .ids
                    .len()
            )
        },
    );
    // G3 — 그룹 "분류되지 않음" 첫 페이지 (id 목록 경로, 기본 필터)
    for (label, g) in [("G10", g10), ("G50", g50)] {
        row(
            &format!("G3 그룹 분류되지 않음 첫 페이지({label})"),
            "<= 300",
            iters,
            |_| {
                let p = svc
                    .page_in(
                        StructScope::Group(g),
                        PLUGIN,
                        "movies",
                        pe,
                        &req(NodeSel::Unclassified, 100),
                    )
                    .unwrap();
                format!("{} rows / total {}", p.ids.len(), p.total)
            },
        );
    }
    // G3b — 같은 페이지, 비기본 필터(온라인만) = SQL 경로 + 행마다 json_each 평가 (R1)
    let online = |sel| {
        let mut r = req(sel, 100);
        r.online_volumes = Some(vec![1]);
        r
    };
    for (label, g) in [("G10", g10), ("G50", g50), ("G100", g100)] {
        row(
            &format!("G3b 그룹 분류되지 않음 첫 페이지 온라인만({label})"),
            "<= 2000",
            iters,
            |_| {
                let p = svc
                    .page_in(
                        StructScope::Group(g),
                        PLUGIN,
                        "movies",
                        pe,
                        &online(NodeSel::Unclassified),
                    )
                    .unwrap();
                format!("{} rows / total {}", p.ids.len(), p.total)
            },
        );
    }
    // G4 — library_groups_list (그룹 5개): 미스(outbox 이벤트로 도장 변경) / 적중
    row(
        "G4 library_groups_list 미스(5개)",
        "<= 1000",
        iters,
        |_| {
            pool.write(mam_db::Priority::High, |c| {
            Ok(c.execute(
                "INSERT INTO search_outbox (asset_id, revision, event_type, created_at) VALUES (1, 1, 'upsert', 0)",
                [],
            ))
        })
        .unwrap()
        .unwrap();
            format!("{} groups", lg.list().unwrap().len())
        },
    );
    lg.list().unwrap();
    row(
        "G4 library_groups_list 적중(5개)",
        "<= 20",
        iters,
        |_| format!("{} groups", lg.list().unwrap().len()),
    );
    // G5 — 그룹 지문 (전역 지문 + 그룹 범위)
    row("G5 그룹 지문(G50)", "<= 2", iters, |_| {
        let fp = pool
            .read(|c| {
                let base = cache::fingerprint(c, pr, vp, pe)?;
                Ok(cache::group_fingerprint(c, base, g50))
            })
            .unwrap()
            .unwrap()
            .map(|(fp, ranges)| fp % 1000 + ranges.len() as u64);
        format!("{fp:?}")
    });
    // G6 — 시리즈 그리드 (`struct_group_series`): 합친 목록(제목 키 정렬 + 첫 글자 구간) 비용과 대표 자산 일괄 질의.
    // 목록은 집계의 1단 표시 노드(movies: 큰 루트 n/200 + 단독 영화 n/10)를 정렬한다 — IPC 층(`src-tauri/src/struct_series.rs`)과 같은 키·구간 함수.
    {
        use mam_search::coordinator::{name_initial_bounds, name_initial_slot};
        use unicode_normalization::UnicodeNormalization;
        for (label, g) in [("G50", g50), ("G100", g100)] {
            let scope = StructScope::Group(g);
            let build = || {
                let c = svc.census_in(scope, PLUGIN, "movies", pe).unwrap();
                let roots = c.children.get(&None).map_or(&[][..], Vec::as_slice);
                let mut rows: Vec<(String, String, i64)> = roots
                    .iter()
                    .map(|id| {
                        let t = &c.nodes[id].title;
                        (t.nfc().collect::<String>().to_lowercase(), t.clone(), *id)
                    })
                    .collect();
                rows.sort();
                let bounds = name_initial_bounds();
                let mut per = vec![0i64; bounds.len()];
                for r in &rows {
                    per[name_initial_slot(&bounds, &r.1)] += 1;
                }
                (rows, per.iter().filter(|c| **c > 0).count())
            };
            row(
                &format!("G6 시리즈 목록 정렬·구간({label}, 집계 적중)"),
                "<= 300",
                iters,
                |_| {
                    let (rows, sections) = build();
                    format!("{} series / {sections} sections", rows.len())
                },
            );
            // 지문 확인 + 목록 캐시 적중 경로 = 그룹 집계 적중(G1b) + 지문(G5) 만큼 — 목록 재정렬 없음
            let (rows, _) = build();
            let sorted_ids: Vec<i64> = rows.iter().map(|r| r.2).collect();
            for count in [60usize, 200] {
                let ids = &sorted_ids[..count.min(sorted_ids.len())];
                row(
                    &format!("G6 대표 자산 일괄 질의 첫 페이지 {count}장({label})"),
                    "<= 150",
                    iters,
                    |_| {
                        let v = svc.series_covers(scope, PLUGIN, "movies", pe, ids).unwrap();
                        format!("{} covers", v.iter().flatten().count())
                    },
                );
            }
            // 마지막 페이지 근처 (단독 영화 루트 구간)
            let tail = &sorted_ids[sorted_ids.len().saturating_sub(60)..];
            row(
                &format!("G6 대표 자산 일괄 질의 마지막 60장({label})"),
                "<= 150",
                iters,
                |_| {
                    let v = svc
                        .series_covers(scope, PLUGIN, "movies", pe, tail)
                        .unwrap();
                    format!("{} covers", v.iter().flatten().count())
                },
            );
        }
        // 최악 — 노드 하나가 전체 소속인 구성(sparse: 루트 1개 · n 건)의 대표 자산 (정렬 키 인덱스 순서로 첫 행에서 멈추는지)
        let sparse = StructParams {
            asset_kinds: vec![],
            min_members: 1,
            min_confidence: 0.6,
            exclude_by: vec![],
        };
        let scope = StructScope::Group(g100);
        let big = svc
            .children_in(scope, PLUGIN, "sparse", &sparse, None, None, 10)
            .unwrap();
        let root = big.items[0].node_id;
        row(
            "G6 대표 자산 — 거대 노드 1장(sparse, G100)",
            "<= 150",
            iters,
            |_| {
                let v = svc
                    .series_covers(scope, PLUGIN, "sparse", &sparse, &[root])
                    .unwrap();
                format!("{:?} (노드 {} 건)", v[0], big.items[0].count)
            },
        );
    }
    // MEM — 그룹 집계(캐시된 항목) 크기 추정 + 프로세스 작업 집합
    let c = census_g(g100);
    let node_bytes: usize = c
        .nodes
        .values()
        .map(|v| std::mem::size_of_val(v) + v.title.len())
        .sum();
    println!(
        "\nMEM: G100 집계 nodes {} · children {} · id 목록 {} + {} → 구조 추정 ≈ {:.1} MB (노드 {:.1} MB + id 목록 {:.2} MB, HashMap 오버헤드 제외)",
        c.nodes.len(),
        c.children.len(),
        c.unclassified_ids().map_or(0, <[i64]>::len),
        c.review_ids().map_or(0, <[i64]>::len),
        (node_bytes
            + 8 * (c.unclassified_ids().map_or(0, <[i64]>::len)
                + c.review_ids().map_or(0, <[i64]>::len))) as f64
            / 1e6,
        node_bytes as f64 / 1e6,
        (8 * (c.unclassified_ids().map_or(0, <[i64]>::len)
            + c.review_ids().map_or(0, <[i64]>::len))) as f64
            / 1e6,
    );
    if let (Some((a_ws, _)), Some((b_ws, b_peak))) = (ws0, working_set_mb()) {
        println!(
            "MEM: 프로세스 작업 집합 그룹 측정 전 {a_ws:.0} MB → 후 {b_ws:.0} MB (최대 {b_peak:.0} MB; 그룹 집계 캐시 최대 16개 + 전역 포함 값)"
        );
    }
}
