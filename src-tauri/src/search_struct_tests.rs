//! 구성 노드 갤러리 검색 분기 시험 (T-sstruct-*) — 실제 SQLite·실제 `PluginRuntime`·실제 `StructService`, `SearchService` 의 `search`/
//! `search_index` 공개 경로로 호출한다(Tantivy 는 열리지만 이 분기는 쓰지 않는다).
//! 분류: Happy / Validation(O1 거부·커서·limit) / Business rule(숨김·필터·세대·내림차순) / Gate(플러그인 켜짐·꺼짐·연결 전)
#![allow(dead_code)]

use std::fmt::Debug;
use std::sync::Arc;

use mam_core::query::{
    SearchFilters, SearchIndexRequest, SearchRequest, SortDirection, SortField, SortSpec,
};

use super::*;
use crate::error::{CommandError, ErrorCode};
use crate::struct_test_env::{D, MANIFEST_XS, MOVIES, PLUGIN, SEnv, TV};

struct Fx {
    env: SEnv,
    search: Arc<SearchService>,
    d: D,
}

impl Drop for Fx {
    fn drop(&mut self) {
        self.search.shutdown();
    }
}

fn fixture() -> Fx {
    let env = SEnv::new();
    let d = env.seed();
    let search = env.search();
    Fx { env, search, d }
}

fn base_filters() -> SearchFilters {
    SearchFilters {
        media_types: vec![],
        include_offline: true,
        include_missing: false,
        captured_from: None,
        captured_to: None,
        size_min: None,
        size_max: None,
        duration_min_ms: None,
        duration_max_ms: None,
        folder: None,
        favorites_only: false,
        collection_id: None,
        tag_ids: vec![],
        person_ids: vec![],
        rating_min: None,
        rating_max: None,
        user_fields: vec![],
        struct_node: None,
        group_id: None,
    }
}

fn node_filters(provider: &str, sel: StructNodeSel) -> SearchFilters {
    SearchFilters {
        struct_node: Some(StructNodeFilter {
            plugin_id: PLUGIN.to_owned(),
            provider_id: provider.to_owned(),
            node: sel,
        }),
        ..base_filters()
    }
}

fn order(direction: SortDirection) -> SortSpec {
    SortSpec {
        field: SortField::StructOrder,
        direction,
    }
}

fn req(sel: StructNodeSel, limit: i64) -> SearchRequest {
    SearchRequest {
        query: String::new(),
        filters: node_filters(TV, sel),
        sort: order(SortDirection::Asc),
        limit,
        cursor: None,
        mode: None,
        direction: None,
        at: None,
    }
}

fn idx(r: &SearchRequest) -> SearchIndexRequest {
    SearchIndexRequest {
        query: r.query.clone(),
        filters: r.filters.clone(),
        sort: r.sort,
        mode: r.mode,
    }
}

fn ids(p: &SearchPage) -> Vec<i64> {
    p.items.iter().map(|i| i.asset_id).collect()
}

/// 실패 -> `(계약 코드, 직렬화된 오류 JSON)`
fn fail<T: Debug>(r: Result<T, SearchFailure>) -> (ErrorCode, String) {
    let e = CommandError::from(r.expect_err("expected an error"));
    (e.code(), serde_json::to_string(&e).unwrap())
}

fn node(n: i64) -> StructNodeSel {
    StructNodeSel::Node(n)
}

fn virt(v: StructVirtualNode) -> StructNodeSel {
    StructNodeSel::Virtual(v)
}

#[test]
fn t_sstruct_01_index_reports_one_unsectioned_block_with_the_census_generation() {
    // Arrange
    let fx = fixture();
    let r = req(node(fx.d.a), 50);
    let params = crate::struct_dto::resolve_params(&fx.env.rt, PLUGIN, TV).unwrap();

    // Act
    let a = fx.search.search_index(&idx(&r)).unwrap();
    let un = fx
        .search
        .search_index(&idx(&req(virt(StructVirtualNode::Unclassified), 1)))
        .unwrap();
    let review = fx
        .search
        .search_index(&idx(&req(virt(StructVirtualNode::Review), 1)))
        .unwrap();
    let census = fx.env.svc.census(PLUGIN, TV, &params).unwrap();

    // Assert
    assert_eq!(a.total, 3);
    assert_eq!(a.kind, IndexKind::None);
    assert_eq!(a.sections.len(), 1);
    let s = &a.sections[0];
    assert_eq!((s.key.as_str(), s.label.clone(), s.count), ("all", None, 3));
    assert_eq!(a.generation, census.generation());
    assert!(a.generation < (1 << 53), "JS-safe integer");
    assert_eq!((un.total, review.total), (1, 1));
}

#[test]
fn t_sstruct_02_page_is_sorted_by_plugin_sort_key_hydrated_and_pages_with_cursors() {
    // Arrange
    let fx = fixture();
    let d = &fx.d;
    let mut r = req(node(d.a), 2);

    // Act
    let p1 = fx.search.search(&r).unwrap();
    r.cursor = p1.next_cursor.clone();
    let p2 = fx.search.search(&r).unwrap();
    let mut back = req(node(d.a), 2);
    back.cursor = p2.prev_cursor.clone();
    back.direction = Some(PageDirection::Backward);
    let b = fx.search.search(&back).unwrap();

    // Assert: 하위 노드 순서(S1 -> S2) 안에서 sort_key 순 = e1(S1·001) e2(S1·002) e3(S2·001), 확인 필요 제외
    assert_eq!(ids(&p1), [d.e1, d.e2]);
    assert_eq!(ids(&p2), [d.e3]);
    assert_eq!((p1.total, p2.total), (3, 3));
    assert_eq!((p1.start_offset, p2.start_offset), (0, 2));
    assert!(
        p1.next_cursor
            .as_deref()
            .is_some_and(|c| c.starts_with("st1:"))
    );
    assert!(p2.next_cursor.is_none() && p1.prev_cursor.is_none() && p2.prev_cursor.is_some());
    assert!(!p1.total_is_estimate && p1.degraded.is_none());
    assert_eq!(p1.items[0].file_name, "e1.png", "hydrated summary");
    assert_eq!(ids(&b), [d.e1, d.e2], "backward from the second page");
    assert_eq!(
        p1.generation,
        fx.search.search_index(&idx(&r)).unwrap().generation
    );
}

#[test]
fn t_sstruct_03_requests_the_structure_view_cannot_honor_are_rejected() {
    // Arrange
    let fx = fixture();
    let ok = req(node(fx.d.a), 10);
    let mut cases: Vec<(&str, SearchRequest)> = Vec::new();
    let mut with = |name: &'static str, f: &dyn Fn(&mut SearchRequest)| {
        let mut r = ok.clone();
        f(&mut r);
        cases.push((name, r));
    };
    with("query", &|r| r.query = "bad".into());
    with("favorites", &|r| r.filters.favorites_only = true);
    with("tags", &|r| r.filters.tag_ids = vec![1]);
    with("persons", &|r| r.filters.person_ids = vec![1]);
    with("size", &|r| r.filters.size_min = Some(1));
    with("rating", &|r| r.filters.rating_min = Some(1));
    with("captured", &|r| r.filters.captured_from = Some(1));
    with("collection", &|r| r.filters.collection_id = Some(1));
    with("sort name", &|r| r.sort.field = SortField::Name);
    with("sort relevance", &|r| r.sort.field = SortField::Relevance);

    // Act / Assert: 검색·색인 모두 invalid_input("structNode")
    for (name, r) in &cases {
        for (code, text) in [
            fail(fx.search.search(r)),
            fail(fx.search.search_index(&idx(r))),
        ] {
            assert_eq!(code, ErrorCode::InvalidInput, "{name}");
            assert!(text.contains("structNode"), "{name}: {text}");
        }
    }
    // 반영하는 필터는 거부하지 않는다
    let mut honored = ok.clone();
    honored.filters.media_types = vec![MediaKind::Video];
    honored.filters.include_offline = false;
    honored.filters.include_missing = true;
    assert!(fx.search.search(&honored).is_ok());
    assert!(fx.search.search_index(&idx(&honored)).is_ok());
}

#[test]
fn t_sstruct_04_cursors_and_paging_arguments_are_validated() {
    // Arrange
    let fx = fixture();
    let d = &fx.d;
    let p1 = fx.search.search(&req(node(d.a), 1)).unwrap();
    let st1 = p1.next_cursor.clone().unwrap();

    // Act / Assert: Tantivy 형식·손상 커서는 invalid_input (프론트는 색인부터 다시)
    for bad in ["garbage", "st1:", "st1:***", "AAAA", "st2:eyJzIjoiIn0"] {
        let mut r = req(node(d.a), 10);
        r.cursor = Some(bad.to_owned());
        assert_eq!(
            fail(fx.search.search(&r)).0,
            ErrorCode::InvalidInput,
            "{bad}"
        );
    }
    for limit in [0, -1, 100_000] {
        assert_eq!(
            fail(fx.search.search(&req(node(d.a), limit))).0,
            ErrorCode::InvalidInput,
            "{limit}"
        );
    }
    let mut neg = req(node(d.a), 10);
    neg.at = Some(-1);
    assert_eq!(fail(fx.search.search(&neg)).0, ErrorCode::InvalidInput);
    let mut back = req(node(d.a), 10);
    back.direction = Some(PageDirection::Backward);
    assert_eq!(
        fail(fx.search.search(&back)).0,
        ErrorCode::InvalidInput,
        "backward needs a cursor"
    );
    let mut both = req(node(d.a), 10);
    both.cursor = Some(st1);
    both.at = Some(1);
    assert_eq!(
        fail(fx.search.search(&both)).0,
        ErrorCode::InvalidInput,
        "cursor and at together"
    );
}

#[test]
fn t_sstruct_05_hidden_folder_members_never_appear_and_unhiding_changes_the_generation() {
    // Arrange: 숨김 폴더 secret 에 S1 소속 자산 1건
    let fx = fixture();
    let d = &fx.d;
    let x = fx.env.asset("secret/x.png");
    fx.env.member(x, Some(d.s1), "009", 1.0);
    let r = req(node(d.a), 50);

    // Act
    let hidden = (
        fx.search.search(&r).unwrap(),
        fx.search.search_index(&idx(&r)).unwrap(),
    );
    let only_hidden = fail(fx.search.search(&req(node(d.hidden_node), 10)));
    let only_hidden_index = fail(fx.search.search_index(&idx(&req(node(d.hidden_node), 1))));
    fx.env.set_hidden(d.secret, false);
    let shown = (
        fx.search.search(&r).unwrap(),
        fx.search.search_index(&idx(&r)).unwrap(),
    );
    fx.env.set_hidden(d.secret, true);
    let again = fx.search.search(&r).unwrap();

    // Assert
    assert!(!ids(&hidden.0).contains(&x) && hidden.1.total == 3);
    assert_eq!(
        (only_hidden.0, only_hidden_index.0),
        (ErrorCode::NotFound, ErrorCode::NotFound)
    );
    assert!(ids(&shown.0).contains(&x) && shown.1.total == 4);
    assert_ne!(
        hidden.1.generation, shown.1.generation,
        "hiding changes the fingerprint"
    );
    assert_eq!(ids(&again), ids(&hidden.0));
}

#[test]
fn t_sstruct_06_generation_changes_after_an_edit_and_the_page_agrees_with_the_index() {
    // Arrange
    let fx = fixture();
    let d = &fx.d;
    let r = req(node(d.a), 50);
    let before = fx.search.search_index(&idx(&r)).unwrap();

    // Act
    fx.env
        .api
        .move_assets(PLUGIN, TV, vec![d.e1], Some(d.b), false)
        .unwrap();
    let after = fx.search.search_index(&idx(&r)).unwrap();
    let page = fx.search.search(&r).unwrap();

    // Assert
    assert_eq!((before.total, after.total), (3, 2));
    assert_ne!(before.generation, after.generation);
    assert_eq!(page.generation, after.generation);
    assert_eq!(ids(&page), [d.e2, d.e3]);
}

#[test]
fn t_sstruct_07_the_branch_needs_an_enabled_plugin_with_that_structure() {
    // Arrange
    let fx = fixture();
    let d = &fx.d;
    let r = req(node(d.a), 10);
    let other_plugin = SearchRequest {
        filters: SearchFilters {
            struct_node: Some(StructNodeFilter {
                plugin_id: "com.nope".into(),
                provider_id: TV.into(),
                node: node(d.a),
            }),
            ..base_filters()
        },
        ..r.clone()
    };
    let other_provider = SearchRequest {
        filters: node_filters("nope", node(d.a)),
        ..r.clone()
    };
    let unknown_node = req(node(99_999), 10);
    assert!(fx.search.search(&r).is_ok(), "gate open: enabled plugin");

    // Act / Assert: 켜짐 -> 꺼짐 -> 켜짐
    fx.env.set_enabled(false);
    assert_eq!(fail(fx.search.search(&r)).0, ErrorCode::NotFound);
    assert_eq!(
        fail(fx.search.search_index(&idx(&r))).0,
        ErrorCode::NotFound
    );
    fx.env.set_enabled(true);
    assert!(fx.search.search(&r).is_ok());
    for bad in [&other_plugin, &other_provider, &unknown_node] {
        assert_eq!(fail(fx.search.search(bad)).0, ErrorCode::NotFound);
        assert_eq!(
            fail(fx.search.search_index(&idx(bad))).0,
            ErrorCode::NotFound
        );
    }
}

#[test]
fn t_sstruct_08_view_is_not_found_until_it_is_wired() {
    // Arrange: 연결(`set_struct_view`) 전의 서비스
    let env = SEnv::new();
    let d = env.seed();
    let clock: mam_core::SharedClock = Arc::new(mam_db::SystemClock);
    let query = Arc::new(mam_core::query::QueryService::new(
        Arc::clone(&env.pool),
        Arc::clone(&clock),
    ));
    let search = SearchService::start(
        Arc::clone(&env.pool),
        clock,
        env.dir.path().join("indexes2").join("tantivy"),
        query,
    );

    // Act
    let out = fail(search.search(&req(node(d.a), 10)));
    search.shutdown();

    // Assert
    assert_eq!(out.0, ErrorCode::NotFound);
}

#[test]
fn t_sstruct_09_media_type_offline_and_missing_filters_apply_with_the_manifest_kinds() {
    // Arrange: 노드 B 에 이미지 b1 + 비디오 v + 오프라인 볼륨 자산 off + 파일 없음 miss + 오디오(manifest 밖)
    let fx = fixture();
    let (env, d) = (&fx.env, &fx.d);
    let v = env.asset_of("shows/b/v.mkv", "video");
    let miss = env.asset("shows/b/miss.png");
    let au = env.asset_of("shows/b/a.mp3", "audio");
    env.exec(
        "INSERT INTO volumes (kind, volume_key, label, last_mount_point, availability, last_seen_at)
         VALUES ('removable', 'vol-off', 'USB', 'E:\\', 'offline', 1);",
    );
    let off_vol = env.count("SELECT volume_id FROM volumes WHERE volume_key = 'vol-off'");
    let off = env.asset("usb/off.png");
    env.exec(&format!(
        "UPDATE file_locations SET volume_id = {off_vol} WHERE asset_id = {off};
         UPDATE file_locations SET presence = 'missing' WHERE asset_id = {miss};"
    ));
    for (a, s) in [(v, "002"), (miss, "003"), (off, "004"), (au, "005")] {
        env.member(a, Some(d.b), s, 1.0);
    }
    let mut r = req(node(d.b), 50);

    // Act
    let default = ids(&fx.search.search(&r).unwrap());
    r.filters.media_types = vec![MediaKind::Video];
    let video = ids(&fx.search.search(&r).unwrap());
    r.filters.media_types = vec![MediaKind::Audio];
    let audio = fx.search.search(&r).unwrap(); // manifest(tv)는 audio 를 다루지 않는다
    r.filters.media_types = vec![];
    r.filters.include_offline = false;
    let online = ids(&fx.search.search(&r).unwrap());
    r.filters.include_offline = true;
    r.filters.include_missing = true;
    let with_missing = ids(&fx.search.search(&r).unwrap());

    // Assert
    assert_eq!(
        default,
        [d.b1, v, off],
        "missing files hidden by default; offline kept"
    );
    assert_eq!(video, [v]);
    assert!(
        audio.items.is_empty(),
        "requested kinds ∩ manifest kinds is empty"
    );
    assert_eq!(online, [d.b1, v]);
    assert_eq!(with_missing, [d.b1, v, miss, off]);
}

#[test]
fn t_sstruct_14_total_and_index_count_follow_the_honored_filters_in_both_directions() {
    // Arrange: t_sstruct_09 와 같은 노드 B (이미지 b1 + 비디오 v + 오프라인 off + 파일 없음 miss)
    let fx = fixture();
    let (env, d) = (&fx.env, &fx.d);
    let v = env.asset_of("shows/b/v.mkv", "video");
    let miss = env.asset("shows/b/miss.png");
    env.exec(
        "INSERT INTO volumes (kind, volume_key, label, last_mount_point, availability, last_seen_at)
         VALUES ('removable', 'vol-off', 'USB', 'E:\\', 'offline', 1);",
    );
    let off_vol = env.count("SELECT volume_id FROM volumes WHERE volume_key = 'vol-off'");
    let off = env.asset("usb/off.png");
    env.exec(&format!(
        "UPDATE file_locations SET volume_id = {off_vol} WHERE asset_id = {off};
         UPDATE file_locations SET presence = 'missing' WHERE asset_id = {miss};"
    ));
    for (a, s) in [(v, "002"), (miss, "003"), (off, "004")] {
        env.member(a, Some(d.b), s, 1.0);
    }
    type Case = (&'static str, fn(&mut SearchFilters), i64);
    let cases: [Case; 4] = [
        ("default", |_| {}, 3),
        ("video", |f| f.media_types = vec![MediaKind::Video], 1),
        ("online", |f| f.include_offline = false, 2),
        ("missing", |f| f.include_missing = true, 4),
    ];

    for (name, tweak, expected) in cases {
        for direction in [SortDirection::Asc, SortDirection::Desc] {
            let mut r = req(node(d.b), 2);
            r.sort = order(direction);
            tweak(&mut r.filters);

            // Act: 끝까지 읽는다 + 색인
            let mut seen = Vec::new();
            let mut totals = Vec::new();
            loop {
                let p = fx.search.search(&r).unwrap();
                seen.extend(ids(&p));
                totals.push(p.total);
                match p.next_cursor {
                    Some(c) => r.cursor = Some(c),
                    None => break,
                }
            }
            let index = fx.search.search_index(&idx(&r)).unwrap();

            // Assert: 합계 = 구간 건수 = 읽은 길이
            let label = format!("{name} {direction:?}");
            assert_eq!(seen.len() as i64, expected, "{label}");
            assert!(totals.iter().all(|t| *t == expected), "{label}: {totals:?}");
            assert_eq!(index.total, expected, "{label}");
            assert_eq!(index.sections[0].count, expected, "{label}");
        }
    }
}

#[test]
fn t_sstruct_10_descending_order_mirrors_ascending_across_pages_cursors_and_at() {
    // Arrange: 오름차순은 e1 e2 e3 (S1 -> S2, 노드 안에서 sort_key 순)
    let fx = fixture();
    let d = &fx.d;
    let desc = |limit| SearchRequest {
        sort: order(SortDirection::Desc),
        ..req(node(d.a), limit)
    };

    // Act
    let mut r = desc(2);
    let p1 = fx.search.search(&r).unwrap();
    r.cursor = p1.next_cursor.clone();
    let p2 = fx.search.search(&r).unwrap();
    let mut back = desc(2);
    back.cursor = p2.prev_cursor.clone();
    back.direction = Some(PageDirection::Backward);
    let b = fx.search.search(&back).unwrap();
    let mut at1 = desc(5);
    at1.at = Some(1);
    let at = fx.search.search(&at1).unwrap();
    let mut past = desc(5);
    past.at = Some(9);
    let empty = fx.search.search(&past).unwrap();
    let all = fx.search.search(&desc(50)).unwrap();

    // Assert
    assert_eq!(ids(&all), [d.e3, d.e2, d.e1]);
    assert_eq!((ids(&p1), p1.start_offset), (vec![d.e3, d.e2], 0));
    assert_eq!((ids(&p2), p2.start_offset), (vec![d.e1], 2));
    assert!(p1.next_cursor.is_some() && p1.prev_cursor.is_none());
    assert!(p2.next_cursor.is_none() && p2.prev_cursor.is_some());
    assert_eq!(ids(&b), [d.e3, d.e2], "desc backward");
    assert_eq!((ids(&at), at.start_offset), (vec![d.e2, d.e1], 1));
    assert!(empty.items.is_empty());
    assert_eq!(empty.start_offset, 9);
}

#[test]
fn t_sstruct_12_child_nodes_keep_their_display_order_whatever_the_member_sort_keys_are() {
    // Arrange: 제목이 S1 보다 앞서는 시즌 "S0" 의 소속은 정렬 키가 가장 커도(009) 맨 앞에 온다
    let fx = fixture();
    let d = &fx.d;
    let s0 = fx.env.node(&["A", "S0"]);
    let e0 = fx.env.asset("shows/a/s0/e1.png");
    fx.env.member(e0, Some(s0), "009", 1.0);
    let want = [e0, d.e1, d.e2, d.e3];

    // Act: 오름차순 한 번에 / 두 건씩 / 내림차순 / 위치 이동
    let all = fx.search.search(&req(node(d.a), 50)).unwrap();
    let mut r = req(node(d.a), 2);
    let p1 = fx.search.search(&r).unwrap();
    r.cursor = p1.next_cursor.clone();
    let p2 = fx.search.search(&r).unwrap();
    let mut back = req(node(d.a), 2);
    back.cursor = p2.prev_cursor.clone();
    back.direction = Some(PageDirection::Backward);
    let b = fx.search.search(&back).unwrap();
    let desc = fx
        .search
        .search(&SearchRequest {
            sort: order(SortDirection::Desc),
            ..req(node(d.a), 50)
        })
        .unwrap();
    let mut at = req(node(d.a), 2);
    at.at = Some(1);
    let jump = fx.search.search(&at).unwrap();

    // Assert
    assert_eq!(ids(&all), want);
    assert_eq!([ids(&p1), ids(&p2)].concat(), want);
    assert_eq!(ids(&b), ids(&p1));
    assert_eq!(ids(&desc), [d.e3, d.e2, d.e1, e0]);
    assert_eq!((ids(&jump), jump.total), (vec![d.e1, d.e2], 4));
}

#[test]
fn t_sstruct_11_virtual_nodes_page_in_asset_order() {
    // Arrange
    let fx = fixture();
    let d = &fx.d;

    // Act
    let un = fx
        .search
        .search(&req(virt(StructVirtualNode::Unclassified), 10))
        .unwrap();
    let review = fx
        .search
        .search(&req(virt(StructVirtualNode::Review), 10))
        .unwrap();

    // Assert
    assert_eq!((ids(&un), un.total), (vec![d.un], 1));
    assert_eq!((ids(&review), review.total), (vec![d.rev], 1));
}

#[test]
fn t_sstruct_12_structure_sort_without_a_node_filter_is_still_rejected() {
    // Arrange: `structOrder` 는 구성 노드 보기에서만 유효하다 (일반 검색 경로의 보호)
    let fx = fixture();
    let plain = SearchRequest {
        filters: base_filters(),
        ..req(node(fx.d.a), 10)
    };

    // Act / Assert
    let (code, text) = fail(fx.search.search(&plain));
    assert_eq!(code, ErrorCode::InvalidInput);
    assert!(text.contains("sort"), "{text}");
    assert_eq!(
        fail(fx.search.search_index(&idx(&plain))).0,
        ErrorCode::InvalidInput
    );
}

#[test]
fn t_sstruct_13_second_structure_is_independent() {
    // Arrange: movies 구성에 별도 노드·소속
    let fx = fixture();
    let env = &fx.env;
    let m = env.node_in(env.vm, &["Film"]);
    let (a1, a2) = (
        env.asset_of("movies/f1.mkv", "video"),
        env.asset_of("movies/f2.mkv", "video"),
    );
    for a in [a1, a2] {
        env.member_in(env.vm, a, Some(m), "", 1.0);
    }
    let mut r = req(node(m), 10);
    r.filters = node_filters(MOVIES, node(m));

    // Act
    let page = fx.search.search(&r).unwrap();
    let wrong = fail(fx.search.search(&req(node(m), 10))); // 같은 노드 id 를 tv 구성으로 요청

    // Assert
    assert_eq!(ids(&page), [a1, a2]);
    assert_eq!(
        wrong.0,
        ErrorCode::NotFound,
        "a node of another structure is not found"
    );
}

// ---- 다른 구성 제외 (T-sstruct-17) — `MANIFEST_XS`: tv↔movies `excludeClassifiedBy`

/// movies 구성에 큰 노드 하나(Alpha: 서로 다른 sort 2개)를 만든다
struct Xs {
    env: SEnv,
    search: Arc<SearchService>,
}

impl Drop for Xs {
    fn drop(&mut self) {
        self.search.shutdown();
    }
}

fn fixture_xs() -> Xs {
    let env = SEnv::new_with(MANIFEST_XS);
    env.folder("movies", false);
    let vm = env.vm;
    let alpha = env.node_in(vm, &["Alpha"]);
    let vid = |p: &str| env.asset_of(p, "video");
    let (a1, a2) = (vid("movies/alpha1.mkv"), vid("movies/alpha2.mkv"));
    env.member_in(vm, a1, Some(alpha), "001", 1.0);
    env.member_in(vm, a2, Some(alpha), "002", 1.0);
    let search = env.search();
    Xs { env, search }
}

fn req_in(provider: &str, sel: StructNodeSel, limit: i64) -> SearchRequest {
    SearchRequest {
        filters: node_filters(provider, sel),
        ..req(sel, limit)
    }
}

#[test]
fn t_sstruct_17_a_tv_edit_moves_an_asset_in_and_out_of_the_movies_unclassified_view() {
    // 분류: Business rule(게이트 ON: excludeClassifiedBy 선언) / Time(세대)
    // Arrange: x = tv 노드 + movies 미분류, y = 어느 구성에도 없음
    let x = fixture_xs();
    let fx = &x;
    let env = &fx.env;
    let show = env.node(&["Show"]);
    let (ax, ay) = (
        env.asset_of("movies/x.mkv", "video"),
        env.asset_of("movies/y.mkv", "video"),
    );
    env.member(ax, Some(show), "001", 1.0);
    env.member_in(env.vm, ax, None, "", 1.0);
    env.member_in(env.vm, ay, None, "", 1.0);
    let r = req_in(MOVIES, virt(StructVirtualNode::Unclassified), 50);

    // Act
    let (p0, g0) = (
        fx.search.search(&r).unwrap(),
        fx.search.search_index(&idx(&r)).unwrap().generation,
    );
    env.api
        .move_assets(PLUGIN, TV, vec![ax], None, false)
        .unwrap();
    let (p1, g1) = (
        fx.search.search(&r).unwrap(),
        fx.search.search_index(&idx(&r)).unwrap().generation,
    );
    env.api
        .move_assets(PLUGIN, TV, vec![ax], Some(show), false)
        .unwrap();
    let (p2, g2) = (
        fx.search.search(&r).unwrap(),
        fx.search.search_index(&idx(&r)).unwrap().generation,
    );

    // Assert
    assert_eq!(ids(&p0), [ay], "x is classified in tv");
    assert_eq!(ids(&p1), [ax, ay], "excluded from tv -> shown here");
    assert_eq!(ids(&p2), [ay]);
    assert_eq!(p1.total, 2);
    assert!(
        g0 != g1 && g1 != g2,
        "every tv edit changes the fingerprint"
    );
    assert_eq!(p1.generation, g1);
}
