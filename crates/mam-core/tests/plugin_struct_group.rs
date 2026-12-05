//! 그룹 거름 구성 집계·갤러리 (T-libgrp-30 ~ 40, 42) — `StructScope::Group` 의 집계·페이지·건수·캐시·지문.
//!
//! 분류: Business rule (그룹 폴더 자산만, 숨김 제외, minMembers 그룹 지역, 가상 노드) / Boundary (연결 0개·모두 숨김, 캐시 상한 16, 합계 id 상한) /
//! Time (지문) / External (레지스트리에 없는 구성) / 회귀 (그룹 작업이 전역 결과·지문을 바꾸지 않는다, 전역 SQL 문자열 불변).
//! 핵심 oracle: **모든 연결 폴더를 가진 그룹의 결과 == 전역 결과**, **폴더 분할 그룹의 결과 합집합 == 전역 결과**.
//! 실제 SQLite + 마이그레이션, 숨김 폴더 ON 상태로 실행한다.

use crate::struct_env::{PLUGIN, PROVIDER, SEnv};

use std::collections::BTreeSet;
use std::sync::Arc;

use mam_core::plugin_struct::placement::*;
use mam_core::plugin_struct::{
    ExcludeRef, NodeSel, PageRequest, StructParams, StructScope, StructService,
};
use mam_core::scan::IngestError;

fn req(sel: NodeSel) -> PageRequest {
    PageRequest {
        sel,
        limit: 2,
        cursor: None,
        backward: false,
        at: None,
        include_missing: false,
        online_volumes: None,
        media_types: vec![],
    }
}

/// 정방향으로 끝까지 읽은 (id, 첫 페이지 total)
fn read_all(
    svc: &StructService,
    scope: StructScope,
    p: &StructParams,
    r: &PageRequest,
) -> (Vec<i64>, i64) {
    let mut r = r.clone();
    let mut ids = Vec::new();
    let mut total = None;
    loop {
        let page = svc.page_in(scope, PLUGIN, PROVIDER, p, &r).unwrap();
        total.get_or_insert(page.total);
        assert_eq!(Some(page.total), total, "페이지마다 total 이 같다");
        ids.extend(page.ids.iter().copied());
        match page.next_cursor {
            Some(c) => r.cursor = Some(c),
            None => return (ids, total.unwrap_or(0)),
        }
    }
}

/// 마지막 페이지에서 `prev_cursor` 로 거슬러 이은 id (정방향 순서)
fn read_all_backward(
    svc: &StructService,
    scope: StructScope,
    p: &StructParams,
    r: &PageRequest,
) -> Vec<i64> {
    let mut forward = r.clone();
    let mut last = svc.page_in(scope, PLUGIN, PROVIDER, p, &forward).unwrap();
    while let Some(c) = last.next_cursor.clone() {
        forward.cursor = Some(c);
        last = svc.page_in(scope, PLUGIN, PROVIDER, p, &forward).unwrap();
    }
    let mut ids = last.ids.clone();
    let mut prev = last.prev_cursor.clone();
    while let Some(c) = prev {
        let mut b = r.clone();
        b.cursor = Some(c);
        b.backward = true;
        let page = svc.page_in(scope, PLUGIN, PROVIDER, p, &b).unwrap();
        ids.splice(0..0, page.ids.iter().copied());
        prev = page.prev_cursor;
    }
    ids
}

struct Fx {
    e: SEnv,
    lib0: i64,
    lib1: i64,
    hid: i64,
    /// 루트 노드 A(하위 A1)·B·C
    a: i64,
    a1: i64,
    b: i64,
    c: i64,
    /// 그룹: lib0 / lib1 / lib0+lib1 / 연결 없음 / 숨김 폴더만
    g0: i64,
    g1: i64,
    g_all: i64,
    g_none: i64,
    g_hid: i64,
}

/// lib0·lib1·hid(숨김) 폴더에 영상·이미지·음성과 분류 상태가 섞인 자산 (모두 같은 볼륨)
fn fixture() -> Fx {
    let e = SEnv::new();
    let (lib0, lib1) = (e.folder("lib0", false, true), e.folder("lib1", false, true));
    let hid = e.folder("hid", true, true);
    let a = e.node(&["A"]);
    let a1 = e.node(&["A", "A1"]);
    let (b, c) = (e.node(&["B"]), e.node(&["C"]));
    let put = |path: &str, kind: &str, node: Option<i64>, sort: &str, conf: f64| {
        let id = e.asset_of(path, kind);
        e.member(id, node, sort, conf);
        id
    };
    // lib0
    put("lib0/v1.mp4", "video", Some(a1), "1", 1.0);
    put("lib0/v2.mp4", "video", Some(b), "1", 1.0);
    put("lib0/v3.mp4", "video", None, "", 1.0);
    put("lib0/v4.mp4", "video", Some(a), "2", 0.3); // 확인 필요
    put("lib0/v5.mp4", "video", Some(c), "1", 1.0);
    put("lib0/i1.jpg", "image", Some(a), "3", 1.0);
    let missing = put("lib0/v6.mp4", "video", Some(b), "2", 1.0);
    e.exec(&format!(
        "UPDATE file_locations SET presence = 'missing' WHERE asset_id = {missing}"
    ));
    // lib1
    put("lib1/v7.mp4", "video", Some(a1), "2", 1.0);
    put("lib1/v8.mp4", "video", Some(a), "4", 1.0);
    put("lib1/v9.mp4", "video", None, "", 1.0);
    put("lib1/v10.mp4", "video", Some(b), "3", 0.2); // 확인 필요
    put("lib1/a1.mp3", "audio", Some(b), "4", 1.0);
    // 숨김 폴더 — 어느 보기에도 나오지 않는다
    put("hid/v11.mp4", "video", Some(a), "5", 1.0);
    // 분류 전 (소속 행 없음)
    e.asset_of("lib0/raw0.mp4", "video");
    e.asset_of("lib1/raw1.mp4", "video");
    let g0 = e.grp("G0", &[lib0]);
    let g1 = e.grp("G1", &[lib1]);
    let g_all = e.grp("GALL", &[lib0, lib1]);
    let g_none = e.grp("GNONE", &[]);
    let g_hid = e.grp("GHID", &[hid]);
    Fx {
        e,
        lib0,
        lib1,
        hid,
        a,
        a1,
        b,
        c,
        g0,
        g1,
        g_all,
        g_none,
        g_hid,
    }
}

fn params(e: &SEnv) -> StructParams {
    e.params(1, 0.6)
}

fn census_of(
    e: &SEnv,
    scope: StructScope,
    p: &StructParams,
) -> Arc<mam_core::plugin_struct::Census> {
    e.svc.census_in(scope, PLUGIN, PROVIDER, p).unwrap()
}

#[test]
fn t_libgrp_30_group_census_counts_only_group_folder_assets_and_hides_nodes_without_members() {
    // Arrange
    let f = fixture();
    let p = params(&f.e);

    // Act
    let g0 = census_of(&f.e, StructScope::Group(f.g0), &p);
    let all = census_of(&f.e, StructScope::All, &p);

    // Assert: lib0 만 — B(v2, v6 파일 없음은 제외 → 1), C 1, A 합계 = A1(1) + A 직속(이미지 포함 v4 는 확인 필요 제외, i1) ...
    assert_eq!(g0.nodes[&f.b].total, 1);
    assert_eq!(g0.nodes[&f.c].total, 1);
    assert_eq!(g0.nodes[&f.a1].total, 1);
    assert_eq!(
        g0.nodes[&f.a].total, 2,
        "A1(v1) + A 직속(i1) — v4 는 확인 필요"
    );
    assert_eq!((g0.unclassified, g0.review), (1, 1));
    // lib1 쪽 노드 건수는 섞이지 않는다 (전역은 합)
    assert!(all.nodes[&f.a].total > g0.nodes[&f.a].total);
    // 숨김 폴더 자산(hid/v11)은 어느 쪽에도 없다
    assert_eq!(
        f.e.groups.get(f.g_hid).unwrap().folder_ids,
        vec![f.hid],
        "숨김 폴더 연결은 유지되지만 소속에서는 빠진다"
    );
    let g_hid = census_of(&f.e, StructScope::Group(f.g_hid), &p);
    assert_eq!(g_hid.classified + g_hid.unclassified + g_hid.review, 0);
    assert!(g_hid.nodes.is_empty());
    // lib1 에만 있는 노드가 없는 그룹: C 는 lib0 에만 — lib1 그룹에서는 비표시·경로·갤러리 NotFound
    let g1 = census_of(&f.e, StructScope::Group(f.g1), &p);
    assert!(!g1.nodes.contains_key(&f.c), "소속 0 노드는 담지 않는다");
    assert!(!g1.is_visible(f.c));
    let kids =
        f.e.svc
            .children_in(
                StructScope::Group(f.g1),
                PLUGIN,
                PROVIDER,
                &p,
                None,
                None,
                50,
            )
            .unwrap();
    assert!(kids.items.iter().all(|n| n.node_id != f.c));
    assert!(matches!(
        f.e.svc
            .node_path_in(StructScope::Group(f.g1), PLUGIN, PROVIDER, &p, f.c),
        Err(IngestError::NotFound)
    ));
    assert!(matches!(
        f.e.svc.page_in(
            StructScope::Group(f.g1),
            PLUGIN,
            PROVIDER,
            &p,
            &req(NodeSel::Node(f.c))
        ),
        Err(IngestError::NotFound)
    ));
    // 전역에서는 그대로 보인다
    assert!(all.is_visible(f.c));
}

#[test]
fn t_libgrp_31_group_virtual_nodes_follow_group_membership_with_exclusion_slots_and_kinds() {
    // Arrange: 구성 P(tree) 는 영상만, 다른 구성 Q 가 분류한 자산은 P 의 "분류되지 않음"에서 제외 (슬롯 1개·2개)
    let f = fixture();
    let q = f.e.provider("q");
    let r = f.e.provider("r");
    let (qa, ra) = (f.e.node_in(q, &["QA"]), f.e.node_in(r, &["RA"]));
    // lib0/v3 (P null) 을 Q 가, lib1/v9 (P null) 을 R 이 분류 -> 제외 대상
    let id_of = |path: &str| -> i64 {
        f.e.pool
            .read(|c| {
                Ok(c.query_row(
                    "SELECT asset_id FROM file_locations WHERE rel_path = ?1",
                    [path],
                    |row| row.get::<_, i64>(0),
                ))
            })
            .unwrap()
            .unwrap()
    };
    f.e.member_in(q, id_of("lib0/v3.mp4"), Some(qa), "1", 1.0);
    f.e.member_in(r, id_of("lib1/v9.mp4"), Some(ra), "1", 1.0);
    let mk = |refs: Vec<ExcludeRef>| StructParams {
        asset_kinds: vec!["video".to_owned()],
        min_members: 1,
        min_confidence: 0.6,
        exclude_by: refs,
    };
    let ex = |id: &str| ExcludeRef {
        provider_id: id.to_owned(),
        asset_kinds: vec![],
        min_confidence: 0.6,
    };

    for (label, p) in [
        ("슬롯 0", mk(vec![])),
        ("슬롯 1", mk(vec![ex("q")])),
        ("슬롯 2", mk(vec![ex("q"), ex("r")])),
    ] {
        let slots = p.exclude_by.len();
        // Act: 분할 그룹의 합집합 == 전역 (가상 노드별), 이미지·음성은 어디에도 없다
        for sel in [NodeSel::Unclassified, NodeSel::Review] {
            let (all, all_total) = read_all(&f.e.svc, StructScope::All, &p, &req(sel));
            let (a0, t0) = read_all(&f.e.svc, StructScope::Group(f.g0), &p, &req(sel));
            let (a1, t1) = read_all(&f.e.svc, StructScope::Group(f.g1), &p, &req(sel));
            let union: BTreeSet<i64> = a0.iter().chain(&a1).copied().collect();

            // Assert
            assert_eq!(union, all.iter().copied().collect(), "{label} {sel:?}");
            assert_eq!(a0.len() + a1.len(), all.len(), "{label} {sel:?} 겹침 없음");
            assert_eq!(
                (t0 + t1, a0.len() as i64),
                (all_total, t0),
                "{label} {sel:?}"
            );
            // 숨김 폴더 자산·이미지·음성 없음
            for id in &union {
                let (path, kind): (String, String) =
                    f.e.pool
                        .read(|c| {
                            Ok(c.query_row(
                                "SELECT l.rel_path, a.media_type FROM file_locations l
                             JOIN media_assets a USING (asset_id) WHERE a.asset_id = ?1",
                                [id],
                                |row| Ok((row.get(0)?, row.get(1)?)),
                            ))
                        })
                        .unwrap()
                        .unwrap();
                assert_eq!(kind, "video", "{path}");
                assert!(!path.starts_with("hid/"), "{path}");
            }
        }
        // 제외가 그룹 안에서도 적용된다: 슬롯 1 은 lib0/v3, 슬롯 2 는 lib1/v9 도 빠진다
        let (g0_un, _) = read_all(
            &f.e.svc,
            StructScope::Group(f.g0),
            &p,
            &req(NodeSel::Unclassified),
        );
        let (g1_un, _) = read_all(
            &f.e.svc,
            StructScope::Group(f.g1),
            &p,
            &req(NodeSel::Unclassified),
        );
        assert_eq!(
            g0_un.len(),
            usize::from(slots == 0),
            "{label}: lib0 은 v3 (Q 가 분류하면 제외)"
        );
        assert_eq!(
            g1_un.len(),
            usize::from(slots < 2),
            "{label}: lib1 은 v9 (R 이 분류하면 제외)"
        );
    }
}

#[test]
fn t_libgrp_32_min_members_is_judged_inside_the_group() {
    // Arrange: minMembers 2 — 서로 다른 정렬 키가 2 개 이상이어야 1단 노드가 보인다
    let f = fixture();
    let p = f.e.params(2, 0.6);

    // Act
    let all = census_of(&f.e, StructScope::All, &p);
    let g0 = census_of(&f.e, StructScope::Group(f.g0), &p);
    let g1 = census_of(&f.e, StructScope::Group(f.g1), &p);

    // Assert: A 는 전역(키 1·2·3·4)·lib0(키 1·2·3)·lib1(키 2·4)에서 모두 ≥ 2 → 보임. C 는 lib0 에서 키 1개 → 전역에서도 작다
    assert!(all.is_visible(f.a) && g0.is_visible(f.a) && g1.is_visible(f.a));
    assert!(
        !all.is_visible(f.c),
        "C: 정렬 키 1개 → 전역에서도 분류되지 않음"
    );
    // B 는 lib0 에서 키(1)(v6 은 파일 없음이라 건수 밖) 1개 → 그룹 안에서는 작은 노드, lib1 에서는 키(3) 1개 → 작은 노드.
    // 전역에서는 lib0 키 1 + lib1 키 3 = 2개라 보인다 — 그룹 지역 판정이라 결과가 다르다
    assert!(all.is_visible(f.b));
    assert!(!g0.is_visible(f.b) && !g1.is_visible(f.b));
    assert!(g0.small_roots.contains(&f.b) && g0.small_roots.contains(&f.c));
    // 작은 노드의 건수가 그룹의 "분류되지 않음"으로 옮겨 간다 (null 1 + raw 는 소속 행이 없어 분류 전)
    assert_eq!(g0.unclassified, 1 + 1 + 1, "v3(null) + B(v2) + C(v5)");
    // 갤러리 "분류되지 않음" = 집계 건수, 작은 노드 소속 포함 (SQL 경로)
    let (ids, total) = read_all(
        &f.e.svc,
        StructScope::Group(f.g0),
        &p,
        &req(NodeSel::Unclassified),
    );
    assert_eq!(
        (ids.len() as i64, total),
        (g0.unclassified, g0.unclassified)
    );
    assert!(
        g0.unclassified_ids().is_none(),
        "작은 노드가 섞이면 id 목록을 쓰지 않는다"
    );
}

#[test]
fn t_libgrp_33_every_page_matches_the_aggregate_count_for_nodes_and_virtual_nodes_across_filters() {
    // Arrange
    let f = fixture();
    let p = params(&f.e);
    let vol = f.e.vol;
    type FilterFn = Box<dyn Fn(&mut PageRequest)>;
    let filters: Vec<(&str, FilterFn)> = vec![
        ("기본", Box::new(|_| {})),
        ("영상만", Box::new(|r| r.media_types = vec!["video".into()])),
        (
            "온라인만",
            Box::new(move |r| r.online_volumes = Some(vec![vol])),
        ),
        ("온라인 없음", Box::new(|r| r.online_volumes = Some(vec![]))),
        ("파일 없음 포함", Box::new(|r| r.include_missing = true)),
    ];
    let mut seen = 0usize;
    let sels = [
        NodeSel::Node(f.a),
        NodeSel::Node(f.a1),
        NodeSel::Node(f.b),
        NodeSel::Node(f.c),
        NodeSel::Unclassified,
        NodeSel::Review,
    ];

    for (label, apply) in &filters {
        for sel in sels {
            let mut r = req(sel);
            apply(&mut r);
            // Act: 전역·전체 연결 그룹·분할 그룹
            let all = f.e.svc.page_in(StructScope::All, PLUGIN, PROVIDER, &p, &r);
            let all = all
                .map(|_| read_all(&f.e.svc, StructScope::All, &p, &r))
                .ok();
            let g_all = read_all_checked(&f, f.g_all, &p, &r);
            let g0 = read_all_checked(&f, f.g0, &p, &r);
            let g1 = read_all_checked(&f, f.g1, &p, &r);

            // Assert: 전체 연결 그룹 == 전역 (순서·total 까지)
            let ctx = format!("{label} {sel:?}");
            match (&all, &g_all) {
                (Some(a), Some(b)) => assert_eq!(a, b, "{ctx}: 전체 연결 그룹 == 전역"),
                (None, None) => {}
                other => panic!("{ctx}: 가시성이 다르다 {other:?}"),
            }
            // 분할 그룹 합집합 == 전역, 겹침 없음, total == 읽은 길이
            let parts: Vec<&(Vec<i64>, i64)> = [&g0, &g1].into_iter().flatten().collect();
            let union: BTreeSet<i64> = parts
                .iter()
                .flat_map(|(ids, _)| ids.iter().copied())
                .collect();
            let sum: usize = parts.iter().map(|(ids, _)| ids.len()).sum();
            let global: BTreeSet<i64> = all
                .iter()
                .flat_map(|(ids, _)| ids.iter().copied())
                .collect();
            seen += global.len();
            assert_eq!(union, global, "{ctx}: 분할 합집합");
            assert_eq!(sum, union.len(), "{ctx}: 겹침 없음");
            for (ids, total) in parts {
                assert_eq!(ids.len() as i64, *total, "{ctx}: total == 읽은 길이");
            }
            // 역방향 커서로 읽어도 같다
            if g0.is_some() {
                assert_eq!(
                    read_all_backward(&f.e.svc, StructScope::Group(f.g0), &p, &r),
                    g0.as_ref().map(|x| x.0.clone()).unwrap_or_default(),
                    "{ctx}: 역방향"
                );
            }
        }
    }
    assert!(seen > 20, "비교가 비어 있지 않다 (seen={seen})");
}

/// 노드가 그 그룹에서 안 보이면 `NotFound`(= `None`), 보이면 (id, total)
fn read_all_checked(f: &Fx, g: i64, p: &StructParams, r: &PageRequest) -> Option<(Vec<i64>, i64)> {
    let scope = StructScope::Group(g);
    match f.e.svc.page_in(scope, PLUGIN, PROVIDER, p, r) {
        Ok(_) => Some(read_all(&f.e.svc, scope, p, r)),
        Err(IngestError::NotFound) => {
            assert!(matches!(
                f.e.svc.total_in(scope, PLUGIN, PROVIDER, p, r),
                Err(IngestError::NotFound)
            ));
            None
        }
        Err(e) => panic!("{e:?}"),
    }
}

#[test]
fn t_libgrp_34_id_list_path_equals_sql_path_across_folders_and_at_the_cap_boundary() {
    // Arrange: 같은 풀을 보는 서비스 둘 — 기본(id 목록) / 상한 0(항상 SQL 경로)
    let f = fixture();
    let p = params(&f.e);
    let clock: mam_core::SharedClock = Arc::new(crate::common::env::AtomicClock::new());
    let sql_svc = StructService::new(Arc::clone(&f.e.pool), clock).with_id_list_cap(0);

    for g in [f.g0, f.g1, f.g_all] {
        for sel in [NodeSel::Unclassified, NodeSel::Review] {
            // Act
            let scope = StructScope::Group(g);
            let list = read_all(&f.e.svc, scope, &p, &req(sel));
            let sql = read_all(&sql_svc, scope, &p, &req(sel));

            // Assert: 같은 id·같은 순서, 다폴더 그룹은 폴더별 id 를 이어 붙여 정렬한 목록
            assert_eq!(list, sql, "g={g} {sel:?}");
            assert!(list.0.windows(2).all(|w| w[0] < w[1]), "오름차순");
        }
    }
    // 목록은 실제로 쓰였다 (g_all: 폴더 둘의 id 가 합쳐져 정렬)
    let c = census_of(&f.e, StructScope::Group(f.g_all), &p);
    let un = c.unclassified_ids().expect("기본 상한이면 목록 보관");
    assert_eq!(un.len() as i64, c.unclassified);
    assert!(un.windows(2).all(|w| w[0] < w[1]));
    let sql_c = sql_svc
        .census_in(StructScope::Group(f.g_all), PLUGIN, PROVIDER, &p)
        .unwrap();
    assert!(sql_c.unclassified_ids().is_none(), "상한 0 이면 SQL 경로");

    // 합계 상한 경계: 합계(= 건수)와 같으면 목록 보관, 하나 모자라면 SQL 경로 — 결과는 같다
    let n = c.unclassified as usize;
    for (cap, keeps) in [(n, true), (n - 1, false)] {
        let svc = StructService::new(
            Arc::clone(&f.e.pool),
            Arc::new(crate::common::env::AtomicClock::new()),
        )
        .with_id_list_cap(cap);
        let c2 = svc
            .census_in(StructScope::Group(f.g_all), PLUGIN, PROVIDER, &p)
            .unwrap();
        assert_eq!(c2.unclassified_ids().is_some(), keeps, "cap={cap}");
        assert_eq!(
            read_all(
                &svc,
                StructScope::Group(f.g_all),
                &p,
                &req(NodeSel::Unclassified)
            ),
            read_all(
                &f.e.svc,
                StructScope::Group(f.g_all),
                &p,
                &req(NodeSel::Unclassified)
            ),
            "cap={cap}"
        );
    }
}

#[test]
fn t_libgrp_35_group_fingerprint_changes_with_links_hiding_and_moves_but_not_with_name_or_order() {
    // Arrange
    let f = fixture();
    let p = params(&f.e);
    let fp = |g: i64| census_of(&f.e, StructScope::Group(g), &p).fingerprint;
    let base = fp(f.g0);
    let cached = census_of(&f.e, StructScope::Group(f.g0), &p);

    // Act / Assert: 이름·순서 변경은 지문에 닿지 않는다 (캐시 그대로)
    f.e.groups.update(f.g0, Some("새 이름"), None).unwrap();
    f.e.groups
        .reorder(&[f.g1, f.g0, f.g_all, f.g_none, f.g_hid])
        .unwrap();
    assert_eq!(fp(f.g0), base);
    assert!(Arc::ptr_eq(
        &cached,
        &census_of(&f.e, StructScope::Group(f.g0), &p)
    ));

    // 연결 추가·삭제
    f.e.groups
        .update(f.g0, None, Some(&[f.lib0, f.lib1]))
        .unwrap();
    let linked = fp(f.g0);
    assert_ne!(linked, base);
    f.e.groups.update(f.g0, None, Some(&[f.lib0])).unwrap();
    assert_eq!(
        fp(f.g0),
        base,
        "연결을 되돌리면 같은 지문 (같은 범위·같은 전역 상태)"
    );

    // 연결 폴더 숨김/해제
    f.e.set_hidden(f.lib0, true);
    let hidden = fp(f.g0);
    assert_ne!(hidden, base);
    f.e.set_hidden(f.lib0, false);
    assert_eq!(fp(f.g0), base);

    // 위치가 그룹 안 -> 밖으로 이동 (실제 코드는 outbox 이벤트를 남긴다)
    f.e.exec("UPDATE file_locations SET rel_path = 'elsewhere/v1.mp4', path_key = 'elsewhere/v1.mp4' WHERE rel_path = 'lib0/v1.mp4'");
    f.e.bump_outbox();
    let moved_out = fp(f.g0);
    assert_ne!(moved_out, base);
    assert!(
        !census_of(&f.e, StructScope::Group(f.g0), &p)
            .nodes
            .contains_key(&f.a1),
        "A1 의 lib0 소속은 v1 하나뿐이었다"
    );
    // 그룹 밖 -> 안으로
    f.e.exec("UPDATE file_locations SET rel_path = 'lib0/v1.mp4', path_key = 'lib0/v1.mp4' WHERE rel_path = 'elsewhere/v1.mp4'");
    f.e.bump_outbox();
    assert_ne!(fp(f.g0), moved_out);

    // 폴더 경로 이전(relocate) — path_key 가 바뀌면 범위가 바뀐다
    let before_relocate = fp(f.g0);
    f.e.exec(&format!(
        "UPDATE managed_folders SET rel_root = 'lib0x', path_key = 'lib0x' WHERE folder_id = {}",
        f.lib0
    ));
    assert_ne!(fp(f.g0), before_relocate);
    // 지문이 다르면 다른 그룹과도 다르다 (그룹 번호가 해시에 들어간다)
    assert_ne!(fp(f.g0), fp(f.g1));
}

#[test]
fn t_libgrp_36_group_work_does_not_change_global_fingerprint_census_or_pages() {
    // Arrange: 전역 상태 스냅숏
    let f = fixture();
    let p = params(&f.e);
    let snap = |f: &Fx| {
        (
            f.e.svc.fingerprint(PLUGIN, PROVIDER, &p).unwrap(),
            read_all(&f.e.svc, StructScope::All, &p, &req(NodeSel::Node(f.a))),
            read_all(&f.e.svc, StructScope::All, &p, &req(NodeSel::Unclassified)),
        )
    };
    let before = snap(&f);
    let outbox0 = f.e.count("SELECT count(*) FROM search_outbox");
    let cached = census_of(&f.e, StructScope::All, &p);

    // Act: 그룹 작업 — 생성·수정·재정렬·삭제·그룹 집계·그룹 페이지·그룹 캐시 비우기
    let extra = f.e.grp("임시", &[f.lib0]);
    let _ = census_of(&f.e, StructScope::Group(extra), &p);
    let _ = read_all(
        &f.e.svc,
        StructScope::Group(extra),
        &p,
        &req(NodeSel::Node(f.a)),
    );
    f.e.groups
        .update(extra, Some("바뀜"), Some(&[f.lib1]))
        .unwrap();
    let _ = census_of(&f.e, StructScope::Group(extra), &p);
    f.e.groups.delete(extra).unwrap();
    f.e.svc.forget_group(extra);

    // Assert: 전역 지문·집계(같은 캐시 항목)·페이지 동일, 그룹 표 외에 쓴 행 없음
    assert_eq!(snap(&f), before);
    assert!(Arc::ptr_eq(&cached, &census_of(&f.e, StructScope::All, &p)));
    assert_eq!(f.e.count("SELECT count(*) FROM search_outbox"), outbox0);
    // 삭제한 그룹은 NotFound
    assert!(matches!(
        f.e.svc
            .census_in(StructScope::Group(extra), PLUGIN, PROVIDER, &p),
        Err(IngestError::NotFound)
    ));
}

#[test]
fn t_libgrp_37_a_group_without_folders_or_with_only_hidden_folders_is_empty_without_errors() {
    // Arrange
    let f = fixture();
    let p = params(&f.e);

    for g in [f.g_none, f.g_hid] {
        let scope = StructScope::Group(g);

        // Act
        let c = census_of(&f.e, scope, &p);
        let kids =
            f.e.svc
                .children_in(scope, PLUGIN, PROVIDER, &p, None, None, 50)
                .unwrap();

        // Assert: 모든 건수 0, 트리·경로·갤러리는 비어 있다 (오류 아님)
        assert_eq!(
            (
                c.classified,
                c.unclassified,
                c.review,
                c.unprocessed,
                c.excluded
            ),
            (0, 0, 0, 0, 0)
        );
        assert!(c.nodes.is_empty() && kids.items.is_empty());
        for sel in [NodeSel::Unclassified, NodeSel::Review] {
            let page =
                f.e.svc
                    .page_in(scope, PLUGIN, PROVIDER, &p, &req(sel))
                    .unwrap();
            assert!(page.ids.is_empty() && page.total == 0);
        }
        assert!(matches!(
            f.e.svc
                .page_in(scope, PLUGIN, PROVIDER, &p, &req(NodeSel::Node(f.a))),
            Err(IngestError::NotFound)
        ));
    }
}

#[test]
fn t_libgrp_38_group_cache_keeps_16_entries_and_never_evicts_the_global_entry() {
    // Arrange: 그룹 17 개 (연결 폴더는 달라도 같아도 된다 — 그룹 번호가 키)
    let f = fixture();
    let p = params(&f.e);
    let global = census_of(&f.e, StructScope::All, &p);
    let groups: Vec<i64> = (0..17)
        .map(|i| f.e.grp(&format!("캐시{i}"), &[f.lib0]))
        .collect();
    let first: Vec<_> = groups
        .iter()
        .map(|g| census_of(&f.e, StructScope::Group(*g), &p))
        .collect();

    // Act / Assert: 가장 최근 16 개는 적중 (같은 Arc), 전역 항목은 그대로
    for (g, c) in groups.iter().zip(&first).skip(1) {
        assert!(
            Arc::ptr_eq(c, &census_of(&f.e, StructScope::Group(*g), &p)),
            "g={g}"
        );
    }
    assert!(
        Arc::ptr_eq(&global, &census_of(&f.e, StructScope::All, &p)),
        "그룹이 전역을 밀어내지 않는다"
    );
    // 가장 오래된 그룹은 밀려나 다시 계산된다 (결과는 같다)
    let again = census_of(&f.e, StructScope::Group(groups[0]), &p);
    assert!(!Arc::ptr_eq(&first[0], &again));
    assert_eq!(again.classified, first[0].classified);
    // 그룹 삭제 + 비우기: 비운 항목은 다시 계산되지 않고 NotFound
    f.e.groups.delete(groups[5]).unwrap();
    f.e.svc.forget_group(groups[5]);
    assert!(matches!(
        f.e.svc
            .census_in(StructScope::Group(groups[5]), PLUGIN, PROVIDER, &p),
        Err(IngestError::NotFound)
    ));
}

#[test]
fn t_libgrp_39_a_group_with_every_folder_aggregates_exactly_like_the_global_census() {
    // Arrange: 제외 슬롯·minMembers 가 걸린 구성 (G100 == 전역)
    let f = fixture();
    let q = f.e.provider("q");
    let qa = f.e.node_in(q, &["QA"]);
    let some_asset: i64 =
        f.e.pool
            .read(|c| {
                Ok(c.query_row(
                    "SELECT asset_id FROM file_locations WHERE rel_path = 'lib1/v9.mp4'",
                    [],
                    |r| r.get(0),
                ))
            })
            .unwrap()
            .unwrap();
    f.e.member_in(q, some_asset, Some(qa), "1", 1.0);
    for p in [
        f.e.params(1, 0.6),
        f.e.params(2, 0.6),
        f.e.params_ex(
            1,
            0.6,
            vec![ExcludeRef {
                provider_id: "q".into(),
                asset_kinds: vec![],
                min_confidence: 0.6,
            }],
        ),
    ] {
        // Act
        let all = census_of(&f.e, StructScope::All, &p);
        let g = census_of(&f.e, StructScope::Group(f.g_all), &p);

        // Assert
        assert_eq!(
            (
                all.classified,
                all.unclassified,
                all.review,
                all.unprocessed,
                all.excluded
            ),
            (
                g.classified,
                g.unclassified,
                g.review,
                g.unprocessed,
                g.excluded
            ),
            "minMembers={}",
            p.min_members
        );
        assert_eq!(all.children, g.children);
        assert_eq!(all.small_roots, g.small_roots);
        assert_eq!(all.unclassified_ids(), g.unclassified_ids());
        assert_eq!(all.review_ids(), g.review_ids());
        for (id, n) in all.nodes.iter().filter(|(_, n)| n.total > 0) {
            assert_eq!(g.nodes.get(id), Some(n), "node {id}");
        }
        assert!(
            g.nodes.values().all(|n| n.total > 0),
            "그룹 집계는 합계 0 노드를 담지 않는다"
        );
    }
}

/// 전역 SQL 문자열의 FNV-1a 64 해시 — 그룹 기능 이전(HEAD ea550e7)의 값이다. 바뀌면 전역 질의·문 캐시 키·EXPLAIN 이 바뀐 것이다.
fn fnv(s: &str) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

#[test]
fn t_libgrp_40_existing_global_sql_strings_and_the_global_fingerprint_are_byte_identical() {
    // Arrange: 그룹 기능을 넣기 전(HEAD ea550e7) 코드에서 캡처한 값
    let list: Vec<(&str, String, u64)> = vec![
        ("census0", census_sql(0), 0x553d_a9e6_7138_6c4e),
        ("census1", census_sql(1), 0x72f8_e76a_8adc_0c45),
        ("census2", census_sql(2), 0x36a5_3838_ed96_c2b1),
        (
            "unprocessed",
            UNPROCESSED_SQL.to_owned(),
            0x3eba_b9eb_5056_63a3,
        ),
        ("nodes", NODES_SQL.to_owned(), 0x94db_a747_5b84_1f2e),
        ("remaps", REMAPS_SQL.to_owned(), 0x428f_9175_f097_79ee),
        (
            "node_first",
            NODE_PAGE_FIRST_SQL.to_owned(),
            0x4ef1_95b0_e625_9392,
        ),
        (
            "node_after",
            NODE_PAGE_AFTER_SQL.to_owned(),
            0x6996_44e5_f268_7670,
        ),
        (
            "node_before",
            NODE_PAGE_BEFORE_SQL.to_owned(),
            0xb6bb_4243_3839_ba5f,
        ),
        (
            "node_count",
            NODE_COUNT_SQL.to_owned(),
            0x6705_f410_ac4d_bb3b,
        ),
        (
            "v_after0",
            virtual_page_after_sql(false, 0, false),
            0xeb50_091c_7a5a_276e,
        ),
        (
            "v_after1",
            virtual_page_after_sql(false, 1, false),
            0x4987_8bc7_f0f1_9521,
        ),
        (
            "v_after2",
            virtual_page_after_sql(false, 2, false),
            0x0cea_d0ea_58a7_cc25,
        ),
        (
            "v_before1",
            virtual_page_before_sql(false, 1, false),
            0x7a88_63ec_b00e_d7f8,
        ),
        (
            "v_count1",
            virtual_count_sql(false, 1, false),
            0x4bdb_e43d_38ba_7384,
        ),
        (
            "r_after",
            virtual_page_after_sql(true, 0, false),
            0x1640_b58a_164a_b5d4,
        ),
        (
            "r_before",
            virtual_page_before_sql(true, 0, false),
            0x8ac2_31ec_00ca_691a,
        ),
        (
            "r_count",
            virtual_count_sql(true, 0, false),
            0x9036_76c6_d104_6d18,
        ),
    ];

    // Act / Assert: 문자열
    for (name, sql, want) in &list {
        assert_eq!(fnv(sql), *want, "{name} 이 바뀌었다 (len={})", sql.len());
    }
    // 그룹 판은 전역과 다르다 — 그룹 JSON 은 마지막 번호 인자
    assert!(NODE_PAGE_FIRST_GROUP_SQL.contains("json_each(?11)"));
    assert!(NODE_PAGE_AFTER_GROUP_SQL.contains("json_each(?13)"));
    assert!(NODE_PAGE_BEFORE_GROUP_SQL.contains("json_each(?13)"));
    assert!(NODE_COUNT_GROUP_SQL.contains("json_each(?9)"));
    assert!(
        virtual_page_after_sql(false, 2, true).contains("json_each(?17)"),
        "?8 꼬리 3 + 슬롯 6"
    );
    assert!(
        virtual_page_before_sql(false, 1, true).contains("json_each(?13)"),
        "?8 꼬리 2 + 슬롯 3"
    );
    assert!(
        virtual_count_sql(false, 1, true).contains("json_each(?11)"),
        "?8 + 슬롯 3"
    );
    assert!(
        virtual_page_after_sql(true, 0, true).contains("json_each(?10)"),
        "?7 꼬리 3"
    );
    assert!(virtual_count_sql(true, 0, true).contains("json_each(?7)"));
    for (name, sql, _) in &list {
        assert!(
            !sql.contains("json_extract(g.value"),
            "{name}: 전역 SQL 에 그룹 조건이 없다"
        );
    }

    // 전역 지문: 같은 상태(폴더 2·소속 1)의 값이 그대로다
    let e = SEnv::new();
    e.folder("lib", false, true);
    e.folder("hid", true, true);
    let n = e.node(&["X"]);
    e.member(e.asset("lib/a.jpg"), Some(n), "", 1.0);
    let p = e.params(1, 0.6);
    let fp = e.svc.fingerprint(PLUGIN, PROVIDER, &p).unwrap();
    assert_eq!(fp, 0xe39f_4119_24f1_3ae6, "전역 지문 값이 바뀌었다");
}

#[test]
fn t_libgrp_42_an_unregistered_structure_with_a_group_is_not_found_without_creating_registry_rows()
{
    // Arrange
    let f = fixture();
    let p = params(&f.e);
    let rows = |f: &Fx| {
        (
            f.e.count("SELECT count(*) FROM plugins"),
            f.e.count("SELECT count(*) FROM plugin_providers"),
        )
    };
    let before = rows(&f);

    // Act / Assert: 모르는 플러그인·구성 + 있는 그룹 — 읽기 경로는 행을 만들지 않는다
    let scope = StructScope::Group(f.g0);
    assert!(matches!(
        f.e.svc.census_in(scope, "com.nope", PROVIDER, &p),
        Err(IngestError::NotFound)
    ));
    assert!(matches!(
        f.e.svc.census_in(scope, PLUGIN, "nope", &p),
        Err(IngestError::NotFound)
    ));
    assert!(matches!(
        f.e.svc
            .page_in(scope, "com.nope", PROVIDER, &p, &req(NodeSel::Unclassified)),
        Err(IngestError::NotFound)
    ));
    assert!(matches!(
        f.e.svc
            .total_in(scope, PLUGIN, "nope", &p, &req(NodeSel::Review)),
        Err(IngestError::NotFound)
    ));
    // 있는 구성 + 없는 그룹도 NotFound (행 생성 없음)
    assert!(matches!(
        f.e.svc
            .census_in(StructScope::Group(9_999), PLUGIN, PROVIDER, &p),
        Err(IngestError::NotFound)
    ));
    assert_eq!(rows(&f), before);
}
