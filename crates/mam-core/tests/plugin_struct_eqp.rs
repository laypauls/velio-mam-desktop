//! 구성 질의의 인덱스 사용 계약 (T-pstruct-21) — EXPLAIN QUERY PLAN, **숨김 폴더 0개·1개 이상** 두 경우.
//!
//! 분류: Performance 계약 (100만 건 실측은 별도 — 이 시험은 계획의 모양만 본다) / Business rule (숨김 0개면 비상관 서브쿼리 한 번,
//! 1개 이상이면 관리 폴더(수십 행)만 훑는 상관 서브쿼리). `SCAN m`(소속 전체 훑기)이 나오면 실패다.
//! SQLite 는 통계 없이 데이터 양을 보지 않으므로 두 경우의 계획은 같은 모양이어야 한다 — 그래서 두 상태 모두에서 확인한다.

use crate::struct_env::SEnv;

use mam_core::plugin_struct::placement::*;
use rusqlite::Connection;

fn plan(c: &Connection, sql: &str) -> Vec<String> {
    let binds = (1..=64)
        .rev()
        .find(|n| sql.contains(&format!("?{n}")))
        .unwrap_or(0);
    let mut stmt = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
    stmt.query_map(
        rusqlite::params_from_iter(std::iter::repeat_n(1i64, binds)),
        |r| r.get::<_, String>(3),
    )
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

fn has(lines: &[String], needle: &str) -> bool {
    lines.iter().any(|l| l.contains(needle))
}

/// 별칭/표 `alias` 의 전체 SCAN 이 있는가 (`SCAN m` 이 `SCAN managed_folders` 와 섞이지 않게 단어 경계로 본다)
fn scans(lines: &[String], alias: &str) -> bool {
    lines
        .iter()
        .any(|l| l == &format!("SCAN {alias}") || l.starts_with(&format!("SCAN {alias} ")))
}

fn assert_has(lines: &[String], needles: &[&str]) {
    for n in needles {
        assert!(
            has(lines, n),
            "missing `{n}` in plan:\n{}",
            lines.join("\n")
        );
    }
}

/// 소속·자산·위치·수정·재매핑·노드 표의 전체 SCAN 이 없다 — 예외로 허용하는 표는 `allowed` (예: 활성 위치 전체를 훑는 UNPROCESSED 의 `l`)
fn assert_no_scan(lines: &[String], allowed: &[&str]) {
    for l in lines.iter().filter(|l| l.starts_with("SCAN")) {
        let table_ok = allowed.iter().any(|a| l.starts_with(&format!("SCAN {a}")))
            || l.contains("CONSTANT ROW")
            || l.starts_with("SCAN (subquery")
            || l.contains("json_each");
        assert!(
            table_ok,
            "unexpected scan `{l}` in plan:\n{}",
            lines.join("\n")
        );
    }
}

/// 다른 구성 제외(T-pstruct-excl-12) — 슬롯마다 상관 서브쿼리가 소속(`mx`)·수정(`ox`)을 키 한 행으로 찾는다
/// (구성 ref 가 번호 인자라 행마다 `json_each` 를 돌리지 않는다). `SCAN mx`·`SCAN ox` 는 실패 — 소속 PK 또는 자산 인덱스(대안 허용)로 찾아야 한다.
fn assert_excluded_probe(lines: &[String], name: &str) {
    let dump = || {
        lines.join(
            "
",
        )
    };
    assert!(
        has(lines, "CORRELATED SCALAR SUBQUERY"),
        "{name} 제외 서브쿼리:
{}",
        dump()
    );
    assert!(
        has(
            lines,
            "SEARCH mx USING PRIMARY KEY (plugin_ref=? AND provider_ref=? AND asset_id=?)"
        ) || has(lines, "SEARCH mx USING INDEX idx_pstruct_members_asset"),
        "{name} mx 조회:
{}",
        dump()
    );
    assert!(
        has(
            lines,
            "SEARCH ox USING PRIMARY KEY (plugin_ref=? AND provider_ref=? AND asset_id=?)"
        ) || has(lines, "SEARCH ox USING INDEX idx_pstruct_overrides_asset"),
        "{name} ox 조회:
{}",
        dump()
    );
    assert!(
        !scans(lines, "mx") && !scans(lines, "ox") && !scans(lines, "m"),
        "{name} 전체 훑기:
{}",
        dump()
    );
}

/// 제외 슬롯이 없는 질의에는 소속 재조회(`mx`)가 없다
fn assert_no_exclusion(lines: &[String], name: &str) {
    assert!(
        !has(lines, "SEARCH mx") && !has(lines, "SCAN mx"),
        "{name} 에 제외 조회가 있다:
{}",
        lines.join("\n")
    );
}

fn check_all(e: &SEnv, hidden: bool) {
    let queries: Vec<(&str, String)> = vec![
        ("census", census_sql(1)),
        ("census2", census_sql(2)),
        ("census0", census_sql(0)),
        ("unprocessed", UNPROCESSED_SQL.to_owned()),
        ("nodes", NODES_SQL.to_owned()),
        ("remaps", REMAPS_SQL.to_owned()),
        ("node_first", NODE_PAGE_FIRST_SQL.to_owned()),
        ("node_after", NODE_PAGE_AFTER_SQL.to_owned()),
        ("node_before", NODE_PAGE_BEFORE_SQL.to_owned()),
        ("virtual_after", virtual_page_after_sql(false, 1)),
        ("virtual_before", virtual_page_before_sql(false, 1)),
        ("virtual_after2", virtual_page_after_sql(false, 2)),
        ("virtual_after0", virtual_page_after_sql(false, 0)),
        ("review_after", virtual_page_after_sql(true, 0)),
        ("review_before", virtual_page_before_sql(true, 0)),
        ("node_count", NODE_COUNT_SQL.to_owned()),
        ("virtual_count", virtual_count_sql(false, 1)),
        ("review_count", virtual_count_sql(true, 0)),
    ];
    let all: Vec<(&str, Vec<String>)> = e
        .pool
        .read(|c| {
            Ok(queries
                .iter()
                .map(|(name, sql)| (*name, plan(c, sql)))
                .collect())
        })
        .unwrap();
    let get = |name: &str| &all.iter().find(|(n, _)| *n == name).unwrap().1;

    // CENSUS: 소속 PK 접두 SEARCH + 나머지는 모두 키 조회
    let census = get("census");
    assert_has(
        census,
        &[
            "SEARCH m USING PRIMARY KEY (plugin_ref=? AND provider_ref=?)",
            "SEARCH a USING INTEGER PRIMARY KEY",
            "SEARCH l USING INDEX uq_file_locations_active_asset (asset_id=?)",
            "SEARCH ro USING INTEGER PRIMARY KEY",
            "SEARCH rm USING INTEGER PRIMARY KEY",
            "SEARCH ps USING INTEGER PRIMARY KEY", // 범위(V34)
        ],
    );
    // 수정(o): PK 또는 자산 인덱스 — 둘 다 (asset, plugin, provider) 를 모두 묶는 한 행 조회다
    assert!(
        has(census, "SEARCH o USING PRIMARY KEY")
            || has(
                census,
                "SEARCH o USING INDEX idx_pstruct_overrides_asset (asset_id=? AND plugin_ref=? AND provider_ref=?)"
            ),
        "수정 조회:
{}",
        census.join(
            "
"
        )
    );
    assert_no_scan(census, &["hf", "managed_folders"]);
    assert_excluded_probe(census, "census");
    // 슬롯이 둘이면 구성 두 개 조회, 없으면 조회 없음
    assert_excluded_probe(get("census2"), "census2");
    assert_no_exclusion(get("census0"), "census0");
    // 안쪽 서브쿼리는 코루틴 — 최적화 장벽(LIMIT -1)이 `ex` 를 행마다 한 번만 계산하게 한다
    assert!(
        has(census, "CO-ROUTINE"),
        "집계 서브쿼리 코루틴:
{}",
        census.join("\n")
    );
    assert!(
        !scans(census, "m"),
        "소속 전체 훑기:\n{}",
        census.join("\n")
    );
    assert!(
        has(census, "SCALAR SUBQUERY"),
        "숨김 조건 서브쿼리:\n{}",
        census.join("\n")
    );
    if hidden {
        assert!(
            has(census, "CORRELATED SCALAR SUBQUERY")
                && (has(census, "SEARCH hf") || has(census, "SCAN hf")),
            "숨김 폴더가 있으면 상관 서브쿼리가 관리 폴더를 훑는다:\n{}",
            census.join("\n")
        );
    }

    // UNPROCESSED: 활성 자산 전체를 종류·상태 인덱스로 훑는다 (TOTAL_COUNT_SQL 과 같은 비용 부류 — 명세는 `SCAN l` 을 예상했으나
    // 계획기는 종류 조건이 있는 자산 쪽을 커버링 인덱스로 구동한다) + 위치·소속 키 조회
    let unprocessed = get("unprocessed");
    assert_has(
        unprocessed,
        &[
            "SEARCH a USING COVERING INDEX idx_media_assets_type_status (media_type=? AND status=?)",
            "SEARCH m USING PRIMARY KEY (plugin_ref=? AND provider_ref=? AND asset_id=?)",
            "SEARCH l USING INDEX uq_file_locations_active_asset (asset_id=?)",
        ],
    );
    assert_no_scan(unprocessed, &["hf", "managed_folders"]);

    // NODES: 경로 인덱스 접두 SEARCH
    assert_has(
        get("nodes"),
        &[
            "SEARCH plugin_struct_nodes USING INDEX uq_pstruct_nodes_path (plugin_ref=? AND provider_ref=?)",
        ],
    );
    assert_has(
        get("remaps"),
        &["SEARCH plugin_struct_remaps USING INDEX idx_pstruct_remaps_provider"],
    );

    // NODE_PAGE: 노드별 소속·수정 인덱스
    // (필터 반영 COUNT 질의 `node_count` 도 같은 인덱스를 써야 한다 — 소속 전체 훑기 금지)
    for name in ["node_first", "node_after", "node_before", "node_count"] {
        let p = get(name);
        assert_has(
            p,
            &[
                "SEARCH m USING INDEX idx_pstruct_members_node (node_id=?",
                "SEARCH o2 USING COVERING INDEX idx_pstruct_overrides_node (node_id=?",
            ],
        );
        assert!(
            !scans(p, "m") && !scans(p, "o2"),
            "{name}:\n{}",
            p.join("\n")
        );
        // 노드 순위(rank) 표 `rk` 는 표시 하위 노드 JSON(노드 수만큼)을 구체화한 것 — 소속 행 쪽(`t`)은 자동 인덱스로 찾는다
        // (`t` 를 행마다 `json_each` 로 훑는 N x M 이 되면 안 된다)
        assert_has(p, &["MATERIALIZE rk", "SEARCH t USING AUTOMATIC"]);
        assert_no_scan(p, &["hf", "managed_folders", "rk"]);
    }

    // VIRTUAL_PAGE: 소속 PK 키셋 — 임시 정렬 없음
    let all_virtual = [
        "virtual_after",
        "virtual_before",
        "virtual_count",
        "virtual_after2",
        "virtual_after0",
        "review_after",
        "review_before",
        "review_count",
    ];
    for name in all_virtual {
        let p = get(name);
        assert_has(
            p,
            &[if name.ends_with("_count") {
                // 건수 질의는 키셋 조건이 없다 — 소속 PK 접두 SEARCH (소속 전체 훑기 아님)
                "SEARCH m USING PRIMARY KEY (plugin_ref=? AND provider_ref=?"
            } else {
                "SEARCH m USING PRIMARY KEY (plugin_ref=? AND provider_ref=? AND asset_id"
            }],
        );
        assert!(!scans(p, "m"), "{name}:\n{}", p.join("\n"));
        assert!(
            !has(p, "TEMP B-TREE"),
            "{name} 임시 정렬:\n{}",
            p.join("\n")
        );
        assert_no_scan(p, &["hf", "managed_folders"]);
        // 분류되지 않음(슬롯 있음)만 제외 조회, 슬롯 없음·확인 필요는 조회 없음
        if name.starts_with("review") || name == "virtual_after0" {
            assert_no_exclusion(p, name);
        } else {
            assert_excluded_probe(p, name);
        }
    }
}

#[test]
fn t_pstruct_21_queries_use_indexes_without_hidden_folders() {
    // Arrange: 숨김 폴더 0개
    let e = SEnv::new();
    e.folder("lib", false, true);
    assert_eq!(
        e.count("SELECT count(*) FROM managed_folders WHERE hidden = 1"),
        0
    );

    // Act / Assert
    check_all(&e, false);
}

#[test]
fn t_pstruct_21b_queries_use_indexes_with_hidden_folders() {
    // Arrange: 숨김 폴더 1개 이상
    let e = SEnv::new();
    e.folder("lib", false, true);
    e.folder("hid", true, true);
    assert!(e.count("SELECT count(*) FROM managed_folders WHERE hidden = 1") >= 1);

    // Act / Assert
    check_all(&e, true);
}
