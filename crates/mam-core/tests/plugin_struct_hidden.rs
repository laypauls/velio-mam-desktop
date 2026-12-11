//! 구성 보기와 숨김 폴더 (T-pstruct-hidden-01 ~ 06) — **숨김 ON 상태**로 실행한다 (V13 · V13-1(a)).
//!
//! 분류: Business rule (숨김 폴더 자산은 건수·갤러리·가상 노드·분류 전·노드 검색 어디에도 나오지 않는다) /
//! Boundary (일부만 숨김, 폴더 이름 접두어 경계, `enabled = 0`) / Concurrency·Time (해제하면 재처리 없이 복귀 — 소속 행 불변).
//! 숨김 판정은 수정·재매핑을 적용한 뒤 활성 위치 기준으로 한 번이다. 실제 SQLite + 마이그레이션.

use crate::struct_env::{PLUGIN, PROVIDER, SEnv};

use mam_core::plugin_struct::{NodeSel, PageRequest, StructParams};
use mam_core::scan::IngestError;

fn req(sel: NodeSel) -> PageRequest {
    PageRequest {
        sel,
        limit: 100,
        cursor: None,
        backward: false,
        at: None,
        include_missing: false,
        online_volumes: None,
        media_types: vec![],
    }
}

fn gallery(e: &SEnv, p: &StructParams, sel: NodeSel) -> Vec<i64> {
    e.svc.page(PLUGIN, PROVIDER, p, &req(sel)).unwrap().ids
}

#[test]
fn t_pstruct_hidden_01_a_node_only_in_hidden_folders_is_invisible_everywhere_and_returns_on_unhide()
{
    // Arrange: X 는 숨김 폴더에만, Y 는 보이는 폴더에 있다
    let e = SEnv::new();
    e.folder("lib", false, true);
    let hid = e.folder("hid", true, true);
    let (x, y) = (e.node(&["X"]), e.node(&["Y"]));
    let hx = e.asset("hid/x.jpg");
    e.member(hx, Some(x), "", 1.0);
    e.member(e.asset("lib/y.jpg"), Some(y), "", 1.0);
    let p = e.params(1, 0.6);
    let members_before = e.count("SELECT count(*) FROM plugin_struct_members");

    // Act
    let census = e.census(&p);

    // Assert: 건수·트리·이동 Dialog(노드 검색)·경로·갤러리 모두 X 를 모른다 (노드 행은 남아 있다)
    assert_eq!(census.nodes[&x].total, 0);
    assert!(!census.nodes[&x].visible);
    assert_eq!(census.children[&None], vec![y]);
    assert_eq!(census.classified, 1);
    assert!(
        e.svc
            .find_nodes(PLUGIN, PROVIDER, &p, "X", 10)
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        e.svc.node_path(PLUGIN, PROVIDER, &p, x),
        Err(IngestError::NotFound)
    ));
    assert!(matches!(
        e.svc.page(PLUGIN, PROVIDER, &p, &req(NodeSel::Node(x))),
        Err(IngestError::NotFound)
    ));
    assert_eq!(
        e.count("SELECT count(*) FROM plugin_struct_nodes"),
        2,
        "노드 행은 지우지 않는다"
    );

    // Act: 숨김 해제 — 재처리 없이 (소속 행 불변) 복귀
    e.set_hidden(hid, false);
    let census = e.census(&p);

    // Assert
    assert_eq!(
        e.count("SELECT count(*) FROM plugin_struct_members"),
        members_before
    );
    assert_eq!(census.nodes[&x].total, 1);
    assert_eq!(census.children[&None], vec![x, y]);
    assert_eq!(gallery(&e, &p, NodeSel::Node(x)), vec![hx]);
}

#[test]
fn t_pstruct_hidden_02_unclassified_and_review_exclude_hidden_assets_in_counts_and_galleries() {
    // Arrange
    let e = SEnv::new();
    e.folder("lib", false, true);
    e.folder("hid", true, true);
    let n = e.node(&["N"]);
    let (null_vis, null_hid, rev_vis, rev_hid) = (
        e.asset("lib/null.jpg"),
        e.asset("hid/null.jpg"),
        e.asset("lib/rev.jpg"),
        e.asset("hid/rev.jpg"),
    );
    e.member(null_vis, None, "", 1.0);
    e.member(null_hid, None, "", 1.0);
    e.member(rev_vis, Some(n), "", 0.1);
    e.member(rev_hid, Some(n), "", 0.1);
    let p = e.params(1, 0.6);

    // Act
    let census = e.census(&p);

    // Assert
    assert_eq!((census.unclassified, census.review), (1, 1));
    assert_eq!(gallery(&e, &p, NodeSel::Unclassified), vec![null_vis]);
    assert_eq!(gallery(&e, &p, NodeSel::Review), vec![rev_vis]);
}

#[test]
fn t_pstruct_hidden_03_unprocessed_count_excludes_assets_in_hidden_folders() {
    // Arrange: 소속 행이 없는 자산 — 보이는 폴더 2, 숨김 폴더 3
    let e = SEnv::new();
    e.folder("lib", false, true);
    e.folder("hid", true, true);
    for i in 0..2 {
        e.asset(&format!("lib/new{i}.jpg"));
    }
    for i in 0..3 {
        e.asset(&format!("hid/new{i}.jpg"));
    }

    // Act
    let census = e.census(&e.params(1, 0.6));

    // Assert: 분류 전은 숨김 폴더를 제외한 건수
    assert_eq!(census.unprocessed, 2);
}

#[test]
fn t_pstruct_hidden_04_partially_hidden_node_counts_only_visible_assets_and_min_members_uses_that_count()
 {
    // Arrange: N 은 보이는 2 + 숨김 3
    let e = SEnv::new();
    e.folder("lib", false, true);
    let hid = e.folder("hid", true, true);
    let n = e.node(&["N"]);
    let visible: Vec<i64> = (0..2).map(|i| e.asset(&format!("lib/v{i}.jpg"))).collect();
    for (i, id) in visible.iter().enumerate() {
        e.member(*id, Some(n), &format!("0{i}"), 1.0);
    }
    for i in 0..3 {
        e.member(e.asset(&format!("hid/h{i}.jpg")), Some(n), "9", 1.0);
    }

    // Act
    let p1 = e.params(1, 0.6);
    let census = e.census(&p1);
    let listed = gallery(&e, &p1, NodeSel::Node(n));

    // Assert: 부분 집계, minMembers 3 은 숨김 제외 뒤 건수(2)로 판정해 작은 노드가 된다
    assert_eq!(census.nodes[&n].total, 2);
    assert_eq!(listed, visible);
    let p3 = e.params(3, 0.6);
    let small = e.census(&p3);
    assert_eq!(small.small_roots, vec![n]);
    assert_eq!(small.unclassified, 2);

    // Act: 숨김 해제 → 5 건, 작은 노드 아님
    e.set_hidden(hid, false);
    let census = e.census(&p3);
    assert_eq!(census.nodes[&n].total, 5);
    assert!(census.small_roots.is_empty());
}

#[test]
fn t_pstruct_hidden_05_hiding_is_judged_by_the_asset_location_after_overrides_are_applied() {
    // Arrange: 숨김 폴더의 자산을 B 로 옮겼고, 보이는 폴더의 자산도 B 로 옮겼다. 숨김 폴더의 자산은 구성에서 제외도 해 본다
    let e = SEnv::new();
    e.folder("lib", false, true);
    e.folder("hid", true, true);
    let (a, b) = (e.node(&["A"]), e.node(&["B"]));
    let (hid_moved, hid_excluded, vis_moved) = (
        e.asset("hid/m.jpg"),
        e.asset("hid/x.jpg"),
        e.asset("lib/m.jpg"),
    );
    for id in [hid_moved, hid_excluded, vis_moved] {
        e.member(id, Some(a), "", 1.0);
    }
    e.svc
        .move_assets(PLUGIN, PROVIDER, vec![hid_moved, vis_moved], Some(b))
        .unwrap();
    e.svc
        .move_assets(PLUGIN, PROVIDER, vec![hid_excluded], None)
        .unwrap();
    let p = e.params(1, 0.6);

    // Act
    let census = e.census(&p);

    // Assert: 수정이 있어도 숨김 폴더의 자산은 어느 노드·가상 노드에도 나오지 않는다
    assert_eq!(census.nodes[&b].total, 1);
    assert_eq!(census.nodes[&a].total, 0);
    assert_eq!(
        census.unclassified, 0,
        "숨김 폴더의 제외된 자산은 분류되지 않음에도 세지 않는다"
    );
    assert_eq!(gallery(&e, &p, NodeSel::Node(b)), vec![vis_moved]);
    assert!(gallery(&e, &p, NodeSel::Unclassified).is_empty());
    // 수정 정보 자체는 유지 — 해제하면 되돌아온다
    assert_eq!(e.count("SELECT count(*) FROM plugin_struct_overrides"), 3);
}

#[test]
fn t_pstruct_hidden_06_hidden_applies_regardless_of_enabled_and_prefix_siblings_are_not_hidden() {
    // Arrange: 숨김 + 등록 해제 중(enabled=0) 폴더, 이름 접두어가 같은 보이는 형제 폴더, 같은 이름 접두어의 하위 경로
    let e = SEnv::new();
    e.folder("hid", true, false);
    e.folder("hid2", false, true);
    e.folder("lib", false, true);
    let n = e.node(&["N"]);
    let (in_hidden, sibling, sub) = (
        e.asset("hid/a.jpg"),
        e.asset("hid2/a.jpg"),
        e.asset("hid/deep/b.jpg"),
    );
    for id in [in_hidden, sibling, sub] {
        e.member(id, Some(n), &format!("{id:03}"), 1.0);
    }
    let p = e.params(1, 0.6);

    // Act
    let census = e.census(&p);

    // Assert: `hid` 와 그 하위는 숨김 (enabled 무관), `hid2` 는 아니다
    assert_eq!(census.nodes[&n].total, 1);
    assert_eq!(gallery(&e, &p, NodeSel::Node(n)), vec![sibling]);
}
