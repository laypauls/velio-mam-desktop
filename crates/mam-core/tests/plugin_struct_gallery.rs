//! 구성 노드 갤러리 (T-pstruct-13 ~ 16) — 키셋·정/역 커서·`at`, 가상 노드(asset_id 순), 관리 폴더를 가로지르는 같은 노드, 범위(V34).
//!
//! 분류: Happy (정·역 페이지·위치 이동) / Boundary (마지막·빈 페이지, `at >= total`) / Validation (커서·`at`·방향·한도) /
//! Business rule (하위 포함·종류 교집합·파일 없음·오프라인·범위 제외 후 복귀) / Concurrency (같은 요청 반복 = 같은 결과).
//! 실제 SQLite + 마이그레이션.

use crate::struct_env::{PLUGIN, PROVIDER, SEnv};

use mam_core::plugin_struct::{NodeSel, PageRequest, StructPage};
use mam_core::scan::IngestError;
use mam_db::Priority;
use mam_db::plugin_scope::{Scope, set_scope};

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

fn page(e: &SEnv, r: &PageRequest) -> Result<StructPage, IngestError> {
    e.svc.page(PLUGIN, PROVIDER, &e.params(1, 0.6), r)
}

fn ids(p: &StructPage) -> Vec<i64> {
    p.ids.clone()
}

/// A(own a1,a2,a3,a4,a5) / s1(a6) — 정렬 키 a1 "0003", a2 "0001", a3 "0002", a4 "0001", a5 "", a6 "0002"
fn series(e: &SEnv) -> (i64, i64, [i64; 6]) {
    let a = e.node(&["A"]);
    let s1 = e.node(&["A", "s1"]);
    let asset: Vec<i64> = (1..=6).map(|i| e.asset(&format!("lib/f{i}.jpg"))).collect();
    let keys = ["0003", "0001", "0002", "0001", "", "0002"];
    for (i, id) in asset.iter().enumerate() {
        e.member(*id, Some(if i == 5 { s1 } else { a }), keys[i], 1.0);
    }
    (
        a,
        s1,
        [asset[0], asset[1], asset[2], asset[3], asset[4], asset[5]],
    )
}

#[test]
fn t_pstruct_13_node_gallery_orders_by_sort_key_then_asset_id_and_pages_both_directions() {
    // Arrange
    let e = SEnv::new();
    e.folder("lib", false, true);
    let (a, s1, [a1, a2, a3, a4, a5, a6]) = series(&e);
    // 열린 노드 자신의 소속(정렬 키 순)이 먼저, 하위 노드 s1 의 소속이 그 뒤 (T-pstruct-24 가 시즌 단위로 더 확인)
    let expected = vec![a5, a2, a4, a3, a1, a6];

    // Act: 정방향으로 끝까지
    let p1 = page(&e, &req(NodeSel::Node(a), 2)).unwrap();
    let mut r = req(NodeSel::Node(a), 2);
    r.cursor = p1.next_cursor.clone();
    let p2 = page(&e, &r).unwrap();
    r.cursor = p2.next_cursor.clone();
    let p3 = page(&e, &r).unwrap();

    // Assert: 하위 노드(s1)의 자산 포함, 정렬 (sort_key, asset_id), 위치·총량
    assert_eq!([ids(&p1), ids(&p2), ids(&p3)].concat(), expected);
    assert_eq!(
        (p1.start_offset, p2.start_offset, p3.start_offset),
        (0, 2, 4)
    );
    assert!([&p1, &p2, &p3].iter().all(|p| p.total == 6));
    assert!(p1.prev_cursor.is_none() && p1.next_cursor.is_some());
    assert!(p3.next_cursor.is_none(), "마지막 페이지");
    assert_eq!(p3.generation, p1.generation);

    // Act: 역방향 — 마지막 페이지의 prev_cursor 로 앞 페이지를 읽는다
    let mut back = req(NodeSel::Node(a), 2);
    back.cursor = p3.prev_cursor.clone();
    back.backward = true;
    let b2 = page(&e, &back).unwrap();
    back.cursor = b2.prev_cursor.clone();
    let b1 = page(&e, &back).unwrap();

    // Assert
    assert_eq!(ids(&b2), ids(&p2));
    assert_eq!(b2.start_offset, 2);
    assert_eq!(ids(&b1), ids(&p1));
    assert_eq!((b1.start_offset, b1.prev_cursor.is_none()), (0, true));
    assert!(b1.next_cursor.is_some(), "뒤쪽에 더 있다");

    // Act: 위치 이동(at)
    let mut jump = req(NodeSel::Node(a), 2);
    jump.at = Some(3);
    let j = page(&e, &jump).unwrap();
    assert_eq!((ids(&j), j.start_offset), (vec![a3, a1], 3));
    assert!(j.prev_cursor.is_some() && j.next_cursor.is_some());
    jump.at = Some(6);
    let past = page(&e, &jump).unwrap();
    assert!(
        past.ids.is_empty() && past.next_cursor.is_none() && past.total == 6,
        "at >= total 은 빈 페이지"
    );

    // 하위 노드만 고르면 그 노드의 자산만
    let only = page(&e, &req(NodeSel::Node(s1), 10)).unwrap();
    assert_eq!((ids(&only), only.total), (vec![a6], 1));
    // 같은 요청은 같은 결과 (멱등)
    assert_eq!(
        ids(&page(&e, &req(NodeSel::Node(a), 100)).unwrap()),
        expected
    );
    assert_eq!(
        ids(&page(&e, &req(NodeSel::Node(a), 100)).unwrap()),
        expected
    );
}

#[test]
fn t_pstruct_13b_invalid_requests_are_rejected_without_reading() {
    // Arrange
    let e = SEnv::new();
    e.folder("lib", false, true);
    let (a, _s1, _) = series(&e);
    let ok = page(&e, &req(NodeSel::Node(a), 2)).unwrap();
    let cursor = ok.next_cursor.unwrap();
    let bad = |f: &dyn Fn(&mut PageRequest)| {
        let mut r = req(NodeSel::Node(a), 2);
        f(&mut r);
        page(&e, &r).unwrap_err()
    };

    // Act / Assert
    assert!(matches!(
        bad(&|r| r.cursor = Some("nope".into())),
        IngestError::InvalidInput("cursor")
    ));
    assert!(matches!(
        bad(&|r| r.cursor = Some("st1:!!!".into())),
        IngestError::InvalidInput("cursor")
    ));
    assert!(matches!(
        bad(&|r| {
            r.cursor = Some(cursor.clone());
            r.at = Some(1);
        }),
        IngestError::InvalidInput("at")
    ));
    assert!(matches!(
        bad(&|r| r.backward = true),
        IngestError::InvalidInput("direction")
    ));
    assert!(matches!(
        bad(&|r| r.at = Some(-1)),
        IngestError::InvalidInput("at")
    ));
    assert!(matches!(
        bad(&|r| r.limit = 0),
        IngestError::InvalidInput("limit")
    ));
    assert!(matches!(
        bad(&|r| r.sel = NodeSel::Node(9_999_999)),
        IngestError::NotFound
    ));
    let missing = e.svc.page(
        "com.nope",
        PROVIDER,
        &e.params(1, 0.6),
        &req(NodeSel::Unclassified, 2),
    );
    assert!(matches!(missing, Err(IngestError::NotFound)));
}

#[test]
fn t_pstruct_13c_gallery_filters_missing_offline_and_media_types() {
    // Arrange: 정상 1 + 파일 없음 1
    let e = SEnv::new();
    e.folder("lib", false, true);
    let n = e.node(&["A"]);
    let good = e.asset("lib/good.jpg");
    let gone = e.asset("lib/gone.jpg");
    e.exec(&format!(
        "UPDATE file_locations SET presence = 'missing' WHERE asset_id = {gone}"
    ));
    e.member(good, Some(n), "1", 1.0);
    e.member(gone, Some(n), "2", 1.0);
    let base = || req(NodeSel::Node(n), 10);

    // Act / Assert: 파일 없음은 요청할 때만 (총량은 집계 기준 = 파일 없음 제외)
    let normal = page(&e, &base()).unwrap();
    assert_eq!((ids(&normal), normal.total), (vec![good], 1));
    let mut with_missing = base();
    with_missing.include_missing = true;
    assert_eq!(ids(&page(&e, &with_missing).unwrap()), vec![good, gone]);

    // 오프라인 제외: 온라인 볼륨 목록에 없으면 빠진다
    let mut online = base();
    online.online_volumes = Some(vec![e.vol]);
    assert_eq!(ids(&page(&e, &online).unwrap()), vec![good]);
    online.online_volumes = Some(vec![]);
    assert!(page(&e, &online).unwrap().ids.is_empty());

    // 종류: 요청 종류와 manifest 종류의 교집합 — 겹치지 않으면 빈 페이지
    let mut kinds = base();
    kinds.media_types = vec!["audio".into()];
    let none = page(&e, &kinds).unwrap();
    assert!(none.ids.is_empty());
    kinds.media_types = vec!["image".into(), "audio".into()];
    assert_eq!(ids(&page(&e, &kinds).unwrap()), vec![good]);
}

#[test]
fn t_pstruct_14_virtual_nodes_page_in_asset_id_order() {
    // Arrange: 분류되지 않음(구성 밖·수정으로 제외·작은 1단 노드), 확인 필요(낮은 신뢰도)
    let e = SEnv::new();
    e.folder("lib", false, true);
    let big = e.node(&["Big"]);
    let tiny = e.node(&["Tiny"]);
    let tiny_child = e.node(&["Tiny", "c"]);
    let (x1, x2, x3, x4, r1, r2, kept) = (
        e.asset("lib/x1.jpg"),
        e.asset("lib/x2.jpg"),
        e.asset("lib/x3.jpg"),
        e.asset("lib/x4.jpg"),
        e.asset("lib/r1.jpg"),
        e.asset("lib/r2.jpg"),
        e.asset("lib/k.jpg"),
    );
    e.member(x1, None, "", 1.0);
    e.member(x2, Some(big), "", 1.0);
    e.svc.move_assets(PLUGIN, PROVIDER, vec![x2], None).unwrap();
    e.member(x3, Some(tiny), "", 1.0);
    e.member(x4, Some(tiny_child), "", 1.0);
    e.member(r1, Some(big), "", 0.2);
    e.member(r2, Some(big), "", 0.5);
    e.member(kept, Some(big), "", 1.0);
    e.member(e.asset("lib/k2.jpg"), Some(big), "", 1.0);
    e.member(e.asset("lib/k3.jpg"), Some(big), "", 1.0);
    // minMembers 3: Tiny(x3 + x4 = 2) 는 작은 1단 노드, Big(3) 은 남는다
    let params = e.params(3, 0.6);

    // Act
    let census = e.svc.census(PLUGIN, PROVIDER, &params).unwrap();
    let unclassified = e
        .svc
        .page(PLUGIN, PROVIDER, &params, &req(NodeSel::Unclassified, 10))
        .unwrap();
    let review = e
        .svc
        .page(PLUGIN, PROVIDER, &params, &req(NodeSel::Review, 10))
        .unwrap();

    // Assert: Tiny(합계 2 < 3) 하위 자산이 분류되지 않음으로 — asset_id 순
    assert_eq!(census.small_roots, vec![tiny]);
    assert_eq!(ids(&unclassified), vec![x1, x2, x3, x4]);
    assert_eq!(unclassified.total, 4);
    assert_eq!(ids(&review), vec![r1, r2]);
    assert_eq!(review.total, 2);

    // Act: 가상 노드 페이지 이동 (정·역·at)
    let mut r = req(NodeSel::Unclassified, 3);
    let first = e.svc.page(PLUGIN, PROVIDER, &params, &r).unwrap();
    r.cursor = first.next_cursor.clone();
    let second = e.svc.page(PLUGIN, PROVIDER, &params, &r).unwrap();
    assert_eq!(
        (ids(&first), ids(&second), second.start_offset),
        (vec![x1, x2, x3], vec![x4], 3)
    );
    r.cursor = second.prev_cursor.clone();
    r.backward = true;
    let back = e.svc.page(PLUGIN, PROVIDER, &params, &r).unwrap();
    assert_eq!((ids(&back), back.start_offset), (vec![x1, x2, x3], 0));
    let mut jump = req(NodeSel::Unclassified, 2);
    jump.at = Some(2);
    assert_eq!(
        ids(&e.svc.page(PLUGIN, PROVIDER, &params, &jump).unwrap()),
        vec![x3, x4]
    );

    // small root 자체는 일반 노드로 열 수 없다 (not_found — UI 가 "전체" 로 되돌린다)
    let tiny_page = e
        .svc
        .page(PLUGIN, PROVIDER, &params, &req(NodeSel::Node(tiny), 5));
    assert!(matches!(tiny_page, Err(IngestError::NotFound)));
}

#[test]
fn t_pstruct_15_the_same_key_path_in_two_managed_folders_is_one_node() {
    // Arrange: 서로 다른 두 관리 폴더에서 같은 key 경로 (V12)
    let e = SEnv::new();
    e.folder("lib1", false, true);
    e.folder("lib2", false, true);
    let n1 = e.node(&["Show", "s1"]);
    let n2 = e.node(&["Show", "s1"]);
    let (a, b) = (e.asset("lib1/e1.mkv"), e.asset("lib2/e2.mkv"));
    e.member(a, Some(n1), "0002", 1.0);
    e.member(b, Some(n2), "0001", 1.0);

    // Act
    let show = e.node(&["Show"]);
    let p = page(&e, &req(NodeSel::Node(show), 10)).unwrap();

    // Assert: 한 노드, 두 폴더의 자산이 sort_key 순으로 한 목록
    assert_eq!(n1, n2);
    assert_eq!(e.count("SELECT count(*) FROM plugin_struct_nodes"), 2);
    assert_eq!((ids(&p), p.total), (vec![b, a], 2));
}

#[test]
fn t_pstruct_16_folder_scope_excludes_other_folders_without_deleting_rows_and_restores_on_all() {
    // Arrange
    let e = SEnv::new();
    let f1 = e.folder("lib1", false, true);
    e.folder("lib2", false, true);
    let n = e.node(&["A"]);
    let (a, b) = (e.asset("lib1/a.jpg"), e.asset("lib2/b.jpg"));
    e.member(a, Some(n), "1", 1.0);
    e.member(b, Some(n), "2", 1.0);
    let both = ids(&page(&e, &req(NodeSel::Node(n), 10)).unwrap());
    assert_eq!(both, vec![a, b]);
    let set = |scope: Scope| {
        e.pool
            .write(Priority::High, move |c| {
                let tx = c.transaction()?;
                set_scope(&tx, PLUGIN, &scope, 10).unwrap();
                tx.commit()?;
                Ok(())
            })
            .unwrap();
    };

    // Act: 폴더 범위
    set(Scope::Folders(vec![f1]));
    let scoped = page(&e, &req(NodeSel::Node(n), 10)).unwrap();
    let census = e.census(&e.params(1, 0.6));

    // Assert: 범위 밖 행은 유지, 조회에서만 빠진다
    assert_eq!((ids(&scoped), scoped.total), (vec![a], 1));
    assert_eq!(census.nodes[&n].total, 1);
    assert_eq!(e.count("SELECT count(*) FROM plugin_struct_members"), 2);

    // Act: 전체로 되돌리면 재처리 없이 복귀
    set(Scope::All);
    assert_eq!(ids(&page(&e, &req(NodeSel::Node(n), 10)).unwrap()), both);
    assert_eq!(e.census(&e.params(1, 0.6)).nodes[&n].total, 2);
}
