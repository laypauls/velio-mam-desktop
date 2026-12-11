//! 필터 반영 건수 (T-pstruct-23) — 구성 보기 O1 의 세 필터(`mediaTypes`·`includeOffline`·`includeMissing`)가 기본값이 아니어도
//! 페이지 `total`·`StructService::total` 이 끝까지 읽은 목록 길이와 같다.
//!
//! 분류: Happy (기본 필터 = 집계 값) / Business rule (필터별 건수·숨김 폴더 제외·수정·합치기 반영) / Boundary (종류 교집합 없음) /
//! Validation (표시 노드가 아니면 NotFound) / Concurrency (캐시 적중도 같은 값). 실제 SQLite + 마이그레이션.

use crate::struct_env::{PLUGIN, PROVIDER, SEnv};

use mam_core::plugin_struct::{NodeSel, PageRequest};
use mam_core::scan::IngestError;

struct Fx {
    e: SEnv,
    a: i64,
    s1: i64,
    vol2: i64,
    ids: Vec<i64>,
}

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

/// 노드 A(하위 s1) — a1 이미지·a2 비디오(수정으로 s1)·a3 오프라인 볼륨·a4 파일 없음·a5(s1)·합쳐진 노드 M 의 m1·m2(파일 없음).
/// 분류되지 않음: u1·u2(비디오)·u3(오프라인)·u4(파일 없음) / 확인 필요: r1·r2(비디오)·r3(오프라인)·r4(파일 없음)
fn fixture() -> Fx {
    let e = SEnv::new();
    e.folder("lib", false, true);
    e.exec(
        "INSERT INTO volumes (kind, volume_key, label, last_mount_point, availability, last_seen_at)
         VALUES ('removable', 'vol-off', 'USB', 'E:\\', 'offline', 1);",
    );
    let vol2 = e.count("SELECT volume_id FROM volumes WHERE volume_key = 'vol-off'");
    let a = e.node(&["A"]);
    let s1 = e.node(&["A", "s1"]);
    let m = e.node(&["M"]);
    let mut ids = Vec::new();
    let mut seed = |name: &str, kind: &str, node: Option<i64>, sort: &str, conf: f64| {
        let id = e.asset_of(&format!("lib/{name}"), kind);
        e.member(id, node, sort, conf);
        ids.push(id);
        id
    };
    let _a1 = seed("a1.jpg", "image", Some(a), "1", 1.0);
    let a2 = seed("a2.mkv", "video", Some(a), "2", 1.0);
    let a3 = seed("a3.jpg", "image", Some(a), "3", 1.0);
    let a4 = seed("a4.jpg", "image", Some(a), "4", 1.0);
    let _a5 = seed("a5.jpg", "image", Some(s1), "5", 1.0);
    let _m1 = seed("m1.jpg", "image", Some(m), "6", 1.0);
    let m2 = seed("m2.jpg", "image", Some(m), "7", 1.0);
    let _u1 = seed("u1.jpg", "image", None, "", 1.0);
    let _u2 = seed("u2.mkv", "video", None, "", 1.0);
    let u3 = seed("u3.jpg", "image", None, "", 1.0);
    let u4 = seed("u4.jpg", "image", None, "", 1.0);
    let _r1 = seed("r1.jpg", "image", Some(a), "", 0.2);
    let _r2 = seed("r2.mkv", "video", Some(a), "", 0.2);
    let r3 = seed("r3.jpg", "image", Some(a), "", 0.2);
    let r4 = seed("r4.jpg", "image", Some(a), "", 0.2);
    for off in [a3, u3, r3] {
        e.exec(&format!(
            "UPDATE file_locations SET volume_id = {vol2} WHERE asset_id = {off}"
        ));
    }
    for gone in [a4, m2, u4, r4] {
        e.exec(&format!(
            "UPDATE file_locations SET presence = 'missing' WHERE asset_id = {gone}"
        ));
    }
    e.svc
        .move_assets(PLUGIN, PROVIDER, vec![a2], Some(s1))
        .unwrap();
    e.svc.merge_node(PLUGIN, PROVIDER, m, a).unwrap();
    Fx {
        e,
        a,
        s1,
        vol2,
        ids,
    }
}

fn params(e: &SEnv) -> mam_core::plugin_struct::StructParams {
    e.params(1, 0.6)
}

fn total(fx: &Fx, r: &PageRequest) -> Result<i64, IngestError> {
    fx.e.svc.total(PLUGIN, PROVIDER, &params(&fx.e), r)
}

/// 끝까지 읽은 id 와 각 페이지가 돌려준 `total`
fn paged(fx: &Fx, r: &PageRequest) -> (Vec<i64>, Vec<i64>) {
    let (mut ids, mut totals) = (Vec::new(), Vec::new());
    let mut r = r.clone();
    loop {
        let p = fx.e.svc.page(PLUGIN, PROVIDER, &params(&fx.e), &r).unwrap();
        ids.extend(p.ids.iter().copied());
        totals.push(p.total);
        match p.next_cursor {
            Some(c) => r.cursor = Some(c),
            None => break,
        }
    }
    (ids, totals)
}

/// 노드 선택·필터 조합마다 `total()` = 페이지 `total` = 끝까지 읽은 길이 — 합계를 돌려준다
fn check(fx: &Fx, r: &PageRequest) -> i64 {
    let (ids, totals) = paged(fx, r);
    let n = ids.len() as i64;
    assert_eq!(total(fx, r).unwrap(), n, "total(): {:?} {:?}", r.sel, r);
    assert!(
        totals.iter().all(|t| *t == n),
        "page.total {totals:?} != {n}: {:?} {:?}",
        r.sel,
        r
    );
    n
}

fn filtered(sel: NodeSel, f: impl Fn(&mut PageRequest)) -> PageRequest {
    let mut r = req(sel);
    f(&mut r);
    r
}

#[test]
fn t_pstruct_23_regular_node_total_matches_the_paged_length_under_each_filter() {
    // Arrange
    let fx = fixture();
    let node = NodeSel::Node(fx.a);
    let online = vec![fx.e.vol];

    // Act / Assert: 기본 필터 = 집계 값 (a1 a2 a3 a5 m1)
    let census = fx.e.census(&params(&fx.e));
    assert_eq!(check(&fx, &req(node)), 5);
    assert_eq!(census.nodes[&fx.a].total, 5);
    // 종류 부분집합
    assert_eq!(
        check(
            &fx,
            &filtered(node, |r| r.media_types = vec!["video".into()])
        ),
        1
    );
    assert_eq!(
        check(
            &fx,
            &filtered(node, |r| r.media_types =
                vec!["image".into(), "video".into()])
        ),
        5,
        "manifest 전체 종류와 같은 요청은 기본값"
    );
    // 오프라인 제외 (a3 빠짐)
    assert_eq!(
        check(
            &fx,
            &filtered(node, |r| r.online_volumes = Some(online.clone()))
        ),
        4
    );
    assert_eq!(
        check(&fx, &filtered(node, |r| r.online_volumes = Some(vec![]))),
        0
    );
    // 파일 없음 포함 (a4 + 합쳐진 m2)
    assert_eq!(check(&fx, &filtered(node, |r| r.include_missing = true)), 7);
    // 세 필터 조합
    assert_eq!(
        check(
            &fx,
            &filtered(node, |r| {
                r.media_types = vec!["video".into()];
                r.online_volumes = Some(online.clone());
                r.include_missing = true;
            })
        ),
        1
    );
    // 하위 노드만
    let s1 = NodeSel::Node(fx.s1);
    assert_eq!(check(&fx, &req(s1)), 2);
    assert_eq!(check(&fx, &filtered(s1, |r| r.include_missing = true)), 2);
    assert_eq!(
        check(&fx, &filtered(s1, |r| r.media_types = vec!["image".into()])),
        1
    );
    assert!(fx.vol2 != fx.e.vol);
}

#[test]
fn t_pstruct_23b_virtual_nodes_total_matches_the_paged_length_under_each_filter() {
    // Arrange
    let fx = fixture();
    let online = vec![fx.e.vol];

    // Act / Assert: 분류되지 않음 (u1 u2 u3 — u4 는 파일 없음)
    let un = NodeSel::Unclassified;
    assert_eq!(check(&fx, &req(un)), 3);
    assert_eq!(
        check(&fx, &filtered(un, |r| r.media_types = vec!["video".into()])),
        1
    );
    assert_eq!(
        check(
            &fx,
            &filtered(un, |r| r.online_volumes = Some(online.clone()))
        ),
        2
    );
    assert_eq!(check(&fx, &filtered(un, |r| r.include_missing = true)), 4);
    // 확인 필요 (r1 r2 r3 — r4 는 파일 없음). 수정 없는 소속의 신뢰도 < 0.6
    let rv = NodeSel::Review;
    assert_eq!(check(&fx, &req(rv)), 3);
    assert_eq!(
        check(&fx, &filtered(rv, |r| r.media_types = vec!["video".into()])),
        1
    );
    assert_eq!(
        check(
            &fx,
            &filtered(rv, |r| r.online_volumes = Some(online.clone()))
        ),
        2
    );
    assert_eq!(check(&fx, &filtered(rv, |r| r.include_missing = true)), 4);
    assert_eq!(
        check(
            &fx,
            &filtered(rv, |r| {
                r.media_types = vec!["image".into()];
                r.online_volumes = Some(online.clone());
                r.include_missing = true;
            })
        ),
        2
    );
}

#[test]
fn t_pstruct_23c_default_filters_return_the_census_total_and_no_overlap_returns_zero() {
    // Arrange
    let fx = fixture();
    let census = fx.e.census(&params(&fx.e));

    // Act / Assert: 기본 필터 — 집계 값 그대로
    for (sel, expected) in [
        (NodeSel::Node(fx.a), census.nodes[&fx.a].total),
        (NodeSel::Unclassified, census.unclassified),
        (NodeSel::Review, census.review),
    ] {
        assert_eq!(total(&fx, &req(sel)).unwrap(), expected);
    }
    // manifest 종류와 겹치지 않는 요청 — 0 이고 페이지는 비어 있다 (total 도 0)
    let mut tv = req(NodeSel::Node(fx.a));
    tv.media_types = vec!["audio".into()];
    let mut manifest = params(&fx.e);
    manifest.asset_kinds = vec!["image".into(), "video".into()];
    assert_eq!(fx.e.svc.total(PLUGIN, PROVIDER, &manifest, &tv).unwrap(), 0);
    let p = fx.e.svc.page(PLUGIN, PROVIDER, &manifest, &tv).unwrap();
    assert!(p.ids.is_empty() && p.total == 0);
    // 표시 노드가 아니면 NotFound
    assert!(matches!(
        total(&fx, &req(NodeSel::Node(9_999_999))),
        Err(IngestError::NotFound)
    ));
}

#[test]
fn t_pstruct_23d_filtered_total_is_cached_per_fingerprint_and_follows_edits_and_hidden_folders() {
    // Arrange
    let fx = fixture();
    let node = NodeSel::Node(fx.a);
    let miss = filtered(node, |r| r.include_missing = true);
    assert_eq!(total(&fx, &miss).unwrap(), 7);

    // Act: 같은 요청 반복 (캐시 적중) — 같은 값
    assert_eq!(total(&fx, &miss).unwrap(), 7);
    // 편집(소속 이동) -> 지문이 바뀌어 새 값
    fx.e.svc
        .move_assets(PLUGIN, PROVIDER, vec![fx.ids[0]], None)
        .unwrap();
    let after_edit = total(&fx, &miss).unwrap();
    // 숨김 폴더의 자산은 어떤 필터에서도 세지 않는다
    let hid = fx.e.folder("hid", true, true);
    let x = fx.e.asset("hid/x.jpg");
    fx.e.member(x, Some(fx.a), "9", 1.0);
    let hidden_total = total(&fx, &miss).unwrap();
    let (ids, _) = paged(&fx, &miss);
    fx.e.set_hidden(hid, false);
    let shown_total = total(&fx, &miss).unwrap();

    // Assert
    assert_eq!(after_edit, 6);
    assert_eq!(hidden_total, 6);
    assert!(!ids.contains(&x));
    assert_eq!(ids.len() as i64, hidden_total);
    assert_eq!(shown_total, 7, "숨김을 풀면 세어진다");
}
