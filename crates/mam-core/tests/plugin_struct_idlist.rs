//! "분류되지 않음"·"확인 필요" id 목록 경로 (T-pstruct-f1-01 ~ 07, 명세 F1) — 기본 필터 가상 페이지는 집계가 보관한 정렬된 id 목록을
//! 이진 탐색하고, 목록이 없거나(상한 초과·작은 1단 노드 소속이 섞임) 필터가 기본이 아니면 SQL 키셋 질의를 쓴다. 두 경로는 같은 결과여야 한다.
//!
//! 분류: Happy (목록 보관·페이지) / Business rule (두 경로 동일 — 커서 정·역방향·`at`·`start_offset`) / Boundary (상한 N·N-1, 빈 목록) /
//! Time (지문 — 구성 쓰기 뒤 목록 갱신) / Validation (기본이 아닌 필터는 SQL). 실제 SQLite + 마이그레이션 — 쿼리 mock 없음.
//! SQL 경로는 같은 DB 위에 `with_id_list_cap(0)` 서비스를 따로 둬서 얻는다(비지 않은 목록은 모두 상한 초과).

use std::sync::Arc;

use crate::common::env::AtomicClock;
use crate::struct_env::{PLUGIN, PROVIDER, SEnv};

use mam_core::SharedClock;
use mam_core::plugin_struct::{
    ExcludeRef, NodeSel, PageRequest, StructPage, StructParams, StructService,
};

const Q: &str = "q";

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

/// 같은 DB 를 읽는 서비스 — 상한을 바꿔 목록 경로·SQL 경로를 고른다
fn svc_with_cap(e: &SEnv, cap: usize) -> StructService {
    let clock: SharedClock = Arc::new(AtomicClock::new());
    StructService::new(Arc::clone(&e.pool), clock).with_id_list_cap(cap)
}

struct Fx {
    e: SEnv,
    /// 분류되지 않음으로 남는 자산 (P null · Q 에 분류 없음) — 오름차순
    keep: Vec<i64>,
    /// 확인 필요 (P 신뢰도 0.3) — 오름차순
    review: Vec<i64>,
    /// P null 이지만 Q 에 분류돼 제외된 자산
    excluded: Vec<i64>,
    q: i64,
    qa: i64,
}

fn excl_params(e: &SEnv, min_members: u32) -> StructParams {
    e.params_ex(
        min_members,
        0.6,
        vec![ExcludeRef {
            provider_id: Q.into(),
            asset_kinds: vec![],
            min_confidence: 0.6,
        }],
    )
}

/// 종류가 섞이고(이미지·비디오) 범주가 id 순서로 뒤섞인 자산 — 큰 노드 3(키 3종)·단독 노드 2·확인 필요 3·제외 4·남는 분류되지 않음 11
fn fixture() -> Fx {
    let e = SEnv::new();
    e.folder("lib", false, true);
    let q = e.provider(Q);
    let qa = e.node_in(q, &["A"]);
    let big = e.node(&["Big"]);
    let (mut keep, mut review, mut excluded) = (vec![], vec![], vec![]);
    // 범주 순서를 섞어 asset_id 가 범주별로 이어지지 않게 한다
    let order = "k r x k b k s k r k x k b k s k r x k b k x k";
    for (i, c) in order.split(' ').enumerate() {
        let kind = if i % 5 == 4 { "video" } else { "image" };
        let id = e.asset_of(
            &format!("lib/a{i}.{}", if kind == "video" { "mkv" } else { "jpg" }),
            kind,
        );
        match c {
            "k" => {
                e.member(id, None, "", 1.0);
                keep.push(id);
            }
            "r" => {
                e.member(id, Some(big), &format!("r{i}"), 0.3);
                review.push(id);
            }
            "x" => {
                e.member(id, None, "", 1.0);
                e.member_in(q, id, Some(qa), "1", 1.0);
                excluded.push(id);
            }
            "b" => e.member(id, Some(big), &format!("{i:03}"), 1.0),
            _ => {
                let n = e.node_sorted(&[&format!("S{i}")], Some("1"));
                e.member(id, Some(n), "1", 1.0);
            }
        }
    }
    Fx {
        e,
        keep,
        review,
        excluded,
        q,
        qa,
    }
}

/// 정방향 전체 페이지 + 마지막에서 거슬러 읽은 이전 페이지 + 모든 `at` 점프 — 페이지 구조체째 돌려줘 두 경로를 그대로 비교한다
fn walk(svc: &StructService, params: &StructParams, base: &PageRequest) -> Vec<StructPage> {
    let mut out = Vec::new();
    let mut r = base.clone();
    let mut last;
    loop {
        last = svc.page(PLUGIN, PROVIDER, params, &r).unwrap();
        out.push(last.clone());
        match last.next_cursor.clone() {
            Some(c) => r.cursor = Some(c),
            None => break,
        }
    }
    let mut prev = last.prev_cursor.clone();
    while let Some(c) = prev {
        let mut b = base.clone();
        b.cursor = Some(c);
        b.backward = true;
        let p = svc.page(PLUGIN, PROVIDER, params, &b).unwrap();
        prev = p.prev_cursor.clone();
        out.push(p);
    }
    let total = last.total;
    for at in 0..=total + 1 {
        let mut a = base.clone();
        a.at = Some(at);
        out.push(svc.page(PLUGIN, PROVIDER, params, &a).unwrap());
    }
    out
}

fn ids(pages: &[StructPage]) -> Vec<i64> {
    // 앞쪽 정방향 구간만 — 정방향 걷기는 `next_cursor` 가 끝날 때까지
    let mut v = Vec::new();
    for p in pages {
        v.extend(p.ids.iter().copied());
        if p.next_cursor.is_none() {
            break;
        }
    }
    v
}

#[test]
fn t_pstruct_f1_01_list_path_and_sql_path_return_identical_pages_for_unclassified_and_review() {
    // Arrange: 제외 선언 구성
    let fx = fixture();
    let e = &fx.e;
    let params = excl_params(e, 1);
    let sql_svc = svc_with_cap(e, 0);
    assert_eq!(fx.excluded.len(), 4);

    // Act / Assert: 목록은 default 서비스에만 있다
    let list_census = e.svc.census(PLUGIN, PROVIDER, &params).unwrap();
    let sql_census = sql_svc.census(PLUGIN, PROVIDER, &params).unwrap();
    assert_eq!(list_census.unclassified_ids(), Some(fx.keep.as_slice()));
    assert_eq!(list_census.review_ids(), Some(fx.review.as_slice()));
    assert!(sql_census.unclassified_ids().is_none() && sql_census.review_ids().is_none());
    assert_eq!(list_census.unclassified, fx.keep.len() as i64);

    for (sel, expected) in [
        (NodeSel::Unclassified, &fx.keep),
        (NodeSel::Review, &fx.review),
    ] {
        for limit in [1, 3, 100] {
            let base = req(sel, limit);
            let via_list = walk(&e.svc, &params, &base);
            let via_sql = walk(&sql_svc, &params, &base);
            assert_eq!(via_list, via_sql, "{sel:?} limit {limit}");
            assert_eq!(&ids(&via_list), expected, "{sel:?} limit {limit}");
        }
    }
}

#[test]
fn t_pstruct_f1_02_cap_boundary_n_keeps_the_list_and_n_minus_1_falls_back_to_sql_with_same_pages() {
    // Arrange
    let fx = fixture();
    let e = &fx.e;
    let params = excl_params(e, 1);
    let n = fx.keep.len();

    // Act
    let at_cap = svc_with_cap(e, n);
    let over_cap = svc_with_cap(e, n - 1);
    let (c_at, c_over) = (
        at_cap.census(PLUGIN, PROVIDER, &params).unwrap(),
        over_cap.census(PLUGIN, PROVIDER, &params).unwrap(),
    );

    // Assert: 상한 N 은 보관, N-1 은 목록 없음 — 페이지는 같고, 확인 필요(3건)는 상한 N-1 에서도 보관
    assert_eq!(c_at.unclassified_ids().map(<[i64]>::len), Some(n));
    assert!(c_over.unclassified_ids().is_none());
    assert_eq!(c_over.review_ids().map(<[i64]>::len), Some(3));
    let base = req(NodeSel::Unclassified, 3);
    assert_eq!(
        walk(&at_cap, &params, &base),
        walk(&over_cap, &params, &base)
    );
}

#[test]
fn t_pstruct_f1_03_list_is_rebuilt_when_the_fingerprint_changes() {
    // Arrange: 목록이 만들어진 상태
    let fx = fixture();
    let e = &fx.e;
    let params = excl_params(e, 1);
    let before = e.svc.census(PLUGIN, PROVIDER, &params).unwrap();
    assert_eq!(before.unclassified_ids().unwrap(), fx.keep.as_slice());

    // Act 1: P 에 분류되지 않은 새 자산을 쓴다 — 지문(P 세대)이 바뀐다
    let fresh = e.asset("lib/fresh.jpg");
    e.member(fresh, None, "", 1.0);
    let after_add = e.svc.census(PLUGIN, PROVIDER, &params).unwrap();
    let page = e
        .svc
        .page(PLUGIN, PROVIDER, &params, &req(NodeSel::Unclassified, 100))
        .unwrap();

    // Assert 1: 목록·페이지·건수 모두 새 자산을 포함
    let mut want = fx.keep.clone();
    want.push(fresh);
    assert_eq!(after_add.unclassified_ids().unwrap(), want.as_slice());
    assert_eq!(
        (page.ids.clone(), page.total),
        (want.clone(), want.len() as i64)
    );

    // Act 2: Q 쪽이 그 자산을 분류한다 — 제외 대상 구성의 세대가 지문에 들어 있어 목록에서 빠진다
    e.member_in(fx.q, fresh, Some(fx.qa), "9", 1.0);
    let after_excl = e.svc.census(PLUGIN, PROVIDER, &params).unwrap();
    let page2 = e
        .svc
        .page(PLUGIN, PROVIDER, &params, &req(NodeSel::Unclassified, 100))
        .unwrap();

    // Assert 2
    assert_eq!(after_excl.unclassified_ids().unwrap(), fx.keep.as_slice());
    assert_eq!(
        (page2.ids, page2.total),
        (fx.keep.clone(), fx.keep.len() as i64)
    );
}

#[test]
fn t_pstruct_f1_04_non_default_filters_bypass_the_list_and_agree_with_their_counts() {
    // Arrange: 목록이 있는 기본 서비스. 남는 자산 중 이미지·비디오가 섞여 있고 하나는 파일 없음
    let fx = fixture();
    let e = &fx.e;
    let missing = fx.keep[1];
    e.exec(&format!(
        "UPDATE file_locations SET presence = 'missing' WHERE asset_id = {missing}"
    ));
    let params = excl_params(e, 1);
    let census = e.svc.census(PLUGIN, PROVIDER, &params).unwrap();
    assert!(census.unclassified_ids().is_some());
    assert!(!census.unclassified_ids().unwrap().contains(&missing));

    // Act
    let mut with_missing = req(NodeSel::Unclassified, 100);
    with_missing.include_missing = true;
    let mut videos = req(NodeSel::Unclassified, 100);
    videos.media_types = vec!["video".into()];
    let all = e
        .svc
        .page(PLUGIN, PROVIDER, &params, &with_missing)
        .unwrap();
    let only_video = e.svc.page(PLUGIN, PROVIDER, &params, &videos).unwrap();

    // Assert: 필터 페이지는 필터 건수와 같고(`total`), 기본 목록에 없던 파일 없음 자산이 나온다
    assert!(all.ids.contains(&missing));
    assert_eq!(all.total, all.ids.len() as i64);
    assert_eq!(all.ids.len(), census.unclassified as usize + 1);
    assert!(!only_video.ids.is_empty() && only_video.ids.iter().all(|id| fx.keep.contains(id)));
    assert_eq!(only_video.total, only_video.ids.len() as i64);
}

#[test]
fn t_pstruct_f1_05_small_node_assets_keep_the_page_on_the_sql_path() {
    // Arrange: minMembers 2 — 작은 1단 노드(단독 노드 2개)의 자산이 "분류되지 않음"에 섞인다
    let fx = fixture();
    let e = &fx.e;
    let params = excl_params(e, 2);

    // Act
    let census = e.svc.census(PLUGIN, PROVIDER, &params).unwrap();
    let pages = walk(&e.svc, &params, &req(NodeSel::Unclassified, 4));

    // Assert: 목록은 만들지 않지만(없는 id 가 생김) 확인 필요 목록은 그대로, 페이지는 작은 노드 자산을 포함한 전체
    assert!(census.unclassified_ids().is_none());
    assert!(census.review_ids().is_some());
    assert_eq!(census.unclassified, fx.keep.len() as i64 + 2);
    let got = ids(&pages);
    assert_eq!(got.len() as i64, census.unclassified);
    assert!(fx.keep.iter().all(|k| got.contains(k)));
    assert!(got.windows(2).all(|w| w[0] < w[1]), "asset_id 오름차순");
}

#[test]
fn t_pstruct_f1_06_review_list_is_independent_of_exclusion_and_cap_of_unclassified() {
    // Arrange: 확인 필요 자산 중 하나가 Q 에서도 분류돼 있다 — 제외는 "분류되지 않음"에만 적용
    let fx = fixture();
    let e = &fx.e;
    e.member_in(fx.q, fx.review[0], Some(fx.qa), "5", 1.0);
    let params = excl_params(e, 1);

    // Act
    let census = e.svc.census(PLUGIN, PROVIDER, &params).unwrap();
    let page = e
        .svc
        .page(PLUGIN, PROVIDER, &params, &req(NodeSel::Review, 100))
        .unwrap();

    // Assert
    assert_eq!(census.review_ids().unwrap(), fx.review.as_slice());
    assert_eq!((page.ids, page.total), (fx.review.clone(), 3));
}

#[test]
fn t_pstruct_f1_07_zero_unclassified_gives_an_empty_list_and_empty_pages() {
    // Arrange: 모두 큰 노드에 배치 — 분류되지 않음 0
    let e = SEnv::new();
    e.folder("lib", false, true);
    let big = e.node(&["Big"]);
    for i in 0..3 {
        let id = e.asset(&format!("lib/b{i}.jpg"));
        e.member(id, Some(big), &format!("{i}"), 1.0);
    }
    let params = e.params(1, 0.6);

    // Act
    let census = e.svc.census(PLUGIN, PROVIDER, &params).unwrap();
    let mut r = req(NodeSel::Unclassified, 10);
    let first = e.svc.page(PLUGIN, PROVIDER, &params, &r).unwrap();
    r.at = Some(5);
    let far = e.svc.page(PLUGIN, PROVIDER, &params, &r).unwrap();

    // Assert
    assert_eq!(census.unclassified_ids(), Some(&[][..]));
    assert!(first.ids.is_empty() && first.total == 0 && first.next_cursor.is_none());
    assert!(far.ids.is_empty());
}
