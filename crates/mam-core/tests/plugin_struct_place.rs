//! 구성 배치·집계 (T-pstruct-10 ~ 12) — 우선순위 override > remap > review > path > null, minMembers, 하위 포함 합계·분류 전·트리 탐색.
//!
//! 분류: Happy (합계·트리) / Boundary (minMembers 경계 1·2, 숨김 해제 뒤 복귀) / Business rule (배치 우선순위·종류·삭제·파일 없음 제외) /
//! Validation (잘못된 자식 커서·한도). 실제 SQLite + 마이그레이션 — 쿼리 mock 없음.

use crate::struct_env::{PLUGIN, PROVIDER, SEnv};

use mam_core::plugin_struct::{NodeSel, PageRequest, StructParams};
use mam_core::scan::IngestError;

fn svc_move(e: &SEnv, asset: i64, node: Option<i64>) {
    assert_eq!(
        e.svc
            .move_assets(PLUGIN, PROVIDER, vec![asset], node)
            .unwrap(),
        1
    );
}

#[test]
fn t_pstruct_10_placement_priority_is_override_then_remap_then_review_then_path_then_null() {
    // Arrange: A 는 B 로 합쳐져 있다
    let e = SEnv::new();
    e.folder("lib", false, true);
    let (a, b, c) = (e.node(&["A"]), e.node(&["B"]), e.node(&["C"]));
    e.svc.merge_node(PLUGIN, PROVIDER, a, b).unwrap();
    let f = |n: &str| e.asset(&format!("lib/{n}.jpg"));
    let (over, remap, review, null, excluded, review_over, plain, over_remapped) = (
        f("over"),
        f("remap"),
        f("review"),
        f("null"),
        f("excluded"),
        f("review_over"),
        f("plain"),
        f("over_remapped"),
    );
    e.member(over, Some(c), "", 1.0);
    e.member(remap, Some(a), "", 1.0);
    e.member(review, Some(c), "", 0.3);
    e.member(null, None, "", 1.0);
    e.member(excluded, Some(c), "", 1.0);
    e.member(review_over, Some(c), "", 0.3);
    e.member(plain, Some(c), "", 1.0);
    e.member(over_remapped, Some(c), "", 1.0);
    svc_move(&e, over, Some(b)); //                ① 수정이 원래 노드를 이긴다
    svc_move(&e, excluded, None); //               ① 구성에서 제외
    svc_move(&e, review_over, Some(c)); //         ① 수정이 확인 필요보다 앞선다
    svc_move(&e, over_remapped, Some(a)); //       ① 수정도 재매핑을 따라간다 (A -> B)

    // Act
    let census = e.census(&e.params(1, 0.6));

    // Assert
    assert_eq!(
        census.nodes[&b].total, 3,
        "over + remap(A->B) + over_remapped"
    );
    assert_eq!(census.nodes[&c].total, 2, "review_over + plain");
    assert_eq!(census.review, 1, "신뢰도 미만 + 수정 없음 = 확인 필요");
    assert_eq!(census.unclassified, 2, "null 소속 + 구성에서 제외한 수정");
    assert_eq!(census.classified, 5);
    assert_eq!(census.unprocessed, 0);
    assert!(
        !census.nodes[&a].visible,
        "합쳐진 원래 노드는 표시하지 않는다"
    );
    assert_eq!(census.nodes[&b].merged_from, vec![a]);
    let roots = census.children.get(&None).unwrap();
    assert_eq!(roots, &vec![b, c]);
}

#[test]
fn t_pstruct_11_min_members_applies_after_hidden_exclusion_and_folds_small_trees_into_unclassified()
{
    // Arrange: Big 은 3개지만 2개가 숨김 폴더에 있다 — 숨김 제외 뒤 1개
    let e = SEnv::new();
    e.folder("lib", false, true);
    let hid = e.folder("hid", true, true);
    let (big, s, s_x, ok) = (
        e.node(&["Big"]),
        e.node(&["S"]),
        e.node(&["S", "x"]),
        e.node(&["Ok"]),
    );
    e.member(e.asset("lib/b1.jpg"), Some(big), "", 1.0);
    e.member(e.asset("hid/b2.jpg"), Some(big), "", 1.0);
    e.member(e.asset("hid/b3.jpg"), Some(big), "", 1.0);
    e.member(e.asset("lib/s1.jpg"), Some(s_x), "", 1.0);
    for i in 0..3 {
        e.member(e.asset(&format!("lib/ok{i}.jpg")), Some(ok), "", 1.0);
    }

    // Act
    let census = e.census(&e.params(2, 0.6));

    // Assert: 작은 1단 노드는 하위 트리째 숨기고 건수는 분류되지 않음으로
    assert_eq!(census.small_roots, vec![big.min(s), big.max(s)]);
    assert_eq!(census.unclassified, 2);
    assert!(
        !census.nodes[&big].visible && !census.nodes[&s].visible && !census.nodes[&s_x].visible
    );
    assert!(census.nodes[&ok].visible);
    assert_eq!(census.children.get(&None).unwrap(), &vec![ok]);
    assert_eq!(census.classified, 3);
    assert!(
        census.small_nodes.contains(&s_x),
        "하위 노드도 가상 노드 질의 대상"
    );

    // Act: 숨김 해제 — 재처리 없이 Big 이 3개로 돌아와 minMembers 를 넘는다
    e.set_hidden(hid, false);
    let census = e.census(&e.params(2, 0.6));

    // Assert
    assert_eq!(census.small_roots, vec![s]);
    assert_eq!(census.unclassified, 1);
    assert_eq!(census.nodes[&big].total, 3);
    assert!(census.nodes[&big].visible);

    // Boundary: minMembers = 1 이면 작은 노드가 없다
    let census = e.census(&e.params(1, 0.6));
    assert!(census.small_roots.is_empty());
    assert_eq!(census.unclassified, 0);
}

/// minMembers 판정 후 가상 노드·노드 조회 결과를 한 번에 모은다
fn unclassified_ids(e: &SEnv, p: &StructParams, media_types: Vec<String>) -> (Vec<i64>, i64) {
    let req = PageRequest {
        sel: NodeSel::Unclassified,
        limit: 100,
        cursor: None,
        backward: false,
        at: None,
        include_missing: false,
        online_volumes: None,
        media_types,
    };
    let page = e.svc.page(PLUGIN, PROVIDER, p, &req).unwrap();
    assert_eq!(e.svc.total(PLUGIN, PROVIDER, p, &req).unwrap(), page.total);
    (page.ids, page.total)
}

#[test]
fn t_pstruct_11b_min_members_counts_distinct_sort_keys_so_duplicates_do_not_form_a_group() {
    // Arrange: 같은 영화의 중복 릴리스 2개(같은 정렬 키) / 서로 다른 정렬 키 2개 / 빈 정렬 키 2개
    let e = SEnv::new();
    e.folder("lib", false, true);
    let (dup, diff, empty) = (e.node(&["Dup"]), e.node(&["Diff"]), e.node(&["Empty"]));
    let (d1, d2) = (e.asset("lib/d1.jpg"), e.asset("lib/d2.jpg"));
    e.member(d1, Some(dup), "0010000", 1.0);
    e.member(d2, Some(dup), "0010000", 1.0);
    for (i, key) in ["0010000", "0020000"].iter().enumerate() {
        e.member(e.asset(&format!("lib/f{i}.jpg")), Some(diff), key, 1.0);
    }
    for i in 0..2 {
        e.member(e.asset(&format!("lib/e{i}.jpg")), Some(empty), "", 1.0);
    }
    let p = e.params(2, 0.6);

    // Act
    let census = e.census(&p);

    // Assert: 중복(파일 2개·키 1개)은 숨김 -> 두 파일 모두 분류되지 않음. 나머지는 표시. 표시 건수는 파일 수
    assert_eq!(census.small_roots, vec![dup]);
    assert!(!census.nodes[&dup].visible && census.nodes[&diff].visible);
    assert!(census.nodes[&empty].visible, "빈 정렬 키는 각각 다른 키");
    assert_eq!(census.nodes[&dup].total, 2, "건수는 파일 수 그대로");
    assert_eq!(
        (census.nodes[&diff].total, census.nodes[&empty].total),
        (2, 2)
    );
    assert_eq!((census.unclassified, census.classified), (2, 4));
    assert_eq!(unclassified_ids(&e, &p, vec![]), (vec![d1, d2], 2));
    assert_eq!(
        unclassified_ids(&e, &p, vec!["video".into()]),
        (vec![], 0),
        "필터 반영 총량 = 목록 길이"
    );
    assert!(matches!(
        e.svc.node_path(PLUGIN, PROVIDER, &p, dup),
        Err(IngestError::NotFound)
    ));
    assert!(
        e.svc
            .find_nodes(PLUGIN, PROVIDER, &p, "dup", 10)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        e.svc
            .find_nodes(PLUGIN, PROVIDER, &p, "diff", 10)
            .unwrap()
            .len(),
        1
    );

    // Boundary: minMembers 1 은 영향이 없다 (중복도 표시)
    let census = e.census(&e.params(1, 0.6));
    assert!(census.small_roots.is_empty() && census.nodes[&dup].visible);
    assert_eq!(census.unclassified, 0);

    // Boundary: minMembers 3 — 서로 다른 키 2개짜리도 숨김, 빈 키 2개도 숨김
    let census = e.census(&e.params(3, 0.6));
    assert_eq!(census.small_roots.len(), 3);
    assert_eq!(census.unclassified, 6);
}

#[test]
fn t_pstruct_11c_distinct_keys_are_counted_over_the_whole_subtree_after_hidden_override_and_merge()
{
    // Arrange: R(own "1") / c("1" 같은 키, "2") — 하위 전체로 서로 다른 키 2개
    let e = SEnv::new();
    e.folder("lib", false, true);
    let hid = e.folder("hid", true, true);
    let (r, c) = (e.node(&["R"]), e.node(&["R", "c"]));
    let (a, b, h) = (
        e.asset("lib/a.jpg"),
        e.asset("lib/b.jpg"),
        e.asset("hid/h.jpg"),
    );
    e.member(a, Some(r), "1", 1.0);
    e.member(b, Some(c), "1", 1.0);
    e.member(h, Some(c), "2", 1.0);
    let p = e.params(2, 0.6);

    // Act / Assert: 숨김 폴더의 "2" 를 빼면 서로 다른 키 1개 -> 하위 트리째 숨김
    assert_eq!(e.census(&p).small_roots, vec![r]);
    assert_eq!(unclassified_ids(&e, &p, vec![]), (vec![a, b], 2));
    assert!(!e.census(&p).nodes[&c].visible);

    // 숨김 해제 -> 키 {"1","2"} 2개라 표시
    e.set_hidden(hid, false);
    assert!(e.census(&p).small_roots.is_empty());
    assert_eq!(e.census(&p).nodes[&r].total, 3);
    assert!(unclassified_ids(&e, &p, vec![]).0.is_empty());

    // 수정으로 h 를 구성에서 빼면 다시 키 1개 -> 숨김
    svc_move(&e, h, None);
    assert_eq!(e.census(&p).small_roots, vec![r]);
    assert_eq!(
        unclassified_ids(&e, &p, vec![]).1,
        3,
        "a, b + 수정으로 제외된 h"
    );

    // 수정으로 h 를 다른 1단 노드 X 로 옮기면 R 은 키 1개(숨김), X 도 키 1개(숨김)
    let x = e.node(&["X"]);
    svc_move(&e, h, Some(x));
    let census = e.census(&p);
    assert_eq!(census.small_roots, vec![r.min(x), r.max(x)]);

    // 합치기: X 를 R 로 합치면 R 의 키가 {"1","2"} 가 된다
    e.svc.merge_node(PLUGIN, PROVIDER, x, r).unwrap();
    let census = e.census(&p);
    assert!(census.small_roots.is_empty());
    assert_eq!(census.nodes[&r].total, 3);
}

#[test]
fn t_pstruct_12_totals_include_descendants_and_unprocessed_counts_only_displayable_assets_without_members()
 {
    // Arrange: A(own 1) / s1(2) / s2(1), 정렬 키로 자식 순서 확인
    let e = SEnv::new();
    e.folder("lib", false, true);
    e.folder("hid", true, true);
    let a = e.node(&["A"]);
    let s1 = e.node_sorted(&["A", "s1"], Some("02"));
    let s2 = e.node_sorted(&["A", "s2"], Some("01"));
    let s3 = e.node(&["A", "s3"]);
    let s3b = e.node(&["A", "s3b"]);
    e.member(e.asset("lib/a0.jpg"), Some(a), "", 1.0);
    for i in 0..2 {
        e.member(e.asset(&format!("lib/s1_{i}.jpg")), Some(s1), "", 1.0);
    }
    e.member(e.asset("lib/s2_0.jpg"), Some(s2), "", 1.0);
    e.member(e.asset("lib/s3_0.jpg"), Some(s3), "", 1.0);
    e.member(e.asset("lib/s3b_0.jpg"), Some(s3b), "", 1.0);
    // 분류 전(소속 행 없음): 표시 대상 2개 + 제외 대상(종류 다름·삭제·파일 없음·숨김 폴더)
    e.asset("lib/new1.jpg");
    e.asset("lib/new2.jpg");
    e.asset_of("lib/clip.mp4", "video");
    let deleted = e.asset("lib/deleted.jpg");
    e.exec(&format!(
        "UPDATE media_assets SET status = 'deleted' WHERE asset_id = {deleted}"
    ));
    let missing = e.asset("lib/missing.jpg");
    e.exec(&format!(
        "UPDATE file_locations SET presence = 'missing' WHERE asset_id = {missing}"
    ));
    e.asset("hid/hidden.jpg");
    let params = StructParams {
        asset_kinds: vec!["image".into()],
        min_members: 1,
        min_confidence: 0.6,
        exclude_by: vec![],
    };

    // Act
    let census = e.census(&params);

    // Assert: 하위 포함 합계
    assert_eq!(census.nodes[&s1].total, 2);
    assert_eq!(census.nodes[&a].total, 1 + 2 + 1 + 1 + 1);
    assert_eq!(census.classified, 6);
    assert_eq!(
        census.unprocessed, 2,
        "image 만, 활성·present·숨김 밖, 소속 없음"
    );
    // 자식 순서: sort_key(NULL 은 뒤) -> 제목 -> id
    assert_eq!(census.children[&Some(a)], vec![s2, s1, s3, s3b]);

    // Act: 같은 지문이면 캐시를 쓴다 (같은 Arc)
    let again = e.census(&params);
    assert!(std::sync::Arc::ptr_eq(&census, &again));
}

#[test]
fn t_pstruct_12b_tree_navigation_pages_children_finds_titles_and_rejects_hidden_nodes() {
    // Arrange
    let e = SEnv::new();
    e.folder("lib", false, true);
    e.folder("hid", true, true);
    let cafe = e.node(&["Café Show"]); // NFC
    let bb = e.node(&["Breaking Bad"]);
    let s1 = e.node(&["Breaking Bad", "Season 1"]);
    let only_hidden = e.node(&["Secret"]);
    e.member(e.asset("lib/c.jpg"), Some(cafe), "", 1.0);
    e.member(e.asset("lib/b.jpg"), Some(s1), "", 1.0);
    e.member(e.asset("hid/s.jpg"), Some(only_hidden), "", 1.0);
    let p = e.params(1, 0.6);

    // Act / Assert: 1단 — 숨김 폴더에만 있는 노드는 나오지 않는다
    let page = e.svc.children(PLUGIN, PROVIDER, &p, None, None, 1).unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].title, "Breaking Bad");
    assert!(page.items[0].has_children && !page.items[0].merged);
    assert_eq!(page.items[0].count, 1);
    let next = e
        .svc
        .children(PLUGIN, PROVIDER, &p, None, page.next_cursor.as_deref(), 5)
        .unwrap();
    assert_eq!(
        next.items.iter().map(|i| i.node_id).collect::<Vec<_>>(),
        vec![cafe]
    );
    assert!(next.next_cursor.is_none());
    let kids = e
        .svc
        .children(PLUGIN, PROVIDER, &p, Some(bb), None, 10)
        .unwrap();
    assert_eq!(kids.items[0].node_id, s1);

    // 경로·건수, 비표시 노드·잘못된 입력
    let path = e.svc.node_path(PLUGIN, PROVIDER, &p, s1).unwrap();
    assert_eq!(
        path.path
            .iter()
            .map(|x| x.title.as_str())
            .collect::<Vec<_>>(),
        vec!["Breaking Bad", "Season 1"]
    );
    assert_eq!(path.count, 1);
    assert!(matches!(
        e.svc.node_path(PLUGIN, PROVIDER, &p, only_hidden),
        Err(IngestError::NotFound)
    ));
    assert!(matches!(
        e.svc
            .children(PLUGIN, PROVIDER, &p, Some(only_hidden), None, 5),
        Err(IngestError::NotFound)
    ));
    assert!(matches!(
        e.svc.children(PLUGIN, PROVIDER, &p, None, Some("zz"), 5),
        Err(IngestError::InvalidInput("cursor"))
    ));
    assert!(matches!(
        e.svc.children(PLUGIN, PROVIDER, &p, None, None, 0),
        Err(IngestError::InvalidInput("limit"))
    ));
    assert!(matches!(
        e.svc.children(PLUGIN, PROVIDER, &p, None, None, 501),
        Err(IngestError::InvalidInput("limit"))
    ));
    assert!(matches!(
        e.svc.node_path("com.nope", PROVIDER, &p, s1),
        Err(IngestError::NotFound)
    ));

    // 노드 검색: NFC·소문자 부분 일치 (NFD 질의도), 숨김 폴더에만 있는 노드는 후보에 오르지 않는다
    let by_nfd = e
        .svc
        .find_nodes(PLUGIN, PROVIDER, &p, "CAFE\u{301}", 10)
        .unwrap();
    assert_eq!(
        by_nfd.iter().map(|m| m.info.node_id).collect::<Vec<_>>(),
        vec![cafe]
    );
    let by_part = e.svc.find_nodes(PLUGIN, PROVIDER, &p, "bad", 10).unwrap();
    assert_eq!(by_part[0].info.node_id, bb);
    assert_eq!(
        e.svc
            .find_nodes(PLUGIN, PROVIDER, &p, "season", 10)
            .unwrap()[0]
            .path
            .len(),
        2
    );
    assert!(
        e.svc
            .find_nodes(PLUGIN, PROVIDER, &p, "secret", 10)
            .unwrap()
            .is_empty()
    );
    assert!(
        e.svc
            .find_nodes(PLUGIN, PROVIDER, &p, "  ", 10)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        e.svc
            .find_nodes(PLUGIN, PROVIDER, &p, "e", 1)
            .unwrap()
            .len(),
        1,
        "limit"
    );
}
