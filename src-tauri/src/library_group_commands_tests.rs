//! 라이브러리 그룹 IPC 시험 (T-libgrp-60..66) — 실제 SQLite(마이그레이션 적용)·실제 `PluginRuntime`·실제 `StructService`·실제 Tantivy.
//! command 함수는 `run_blocking` + `CommandError::from` / `struct_error` 만 더하므로, 같은 서비스·오류 변환을 직접 호출한다.
//! 분류: Validation(60·64) / Happy(61·62·63) / External(65 플러그인 꺼짐) / Business rule(66 회귀)
#![allow(dead_code)]

use std::fmt::Debug;
use std::sync::Arc;
use std::time::{Duration, Instant};

use mam_core::library_groups::LibraryGroupView;
use mam_core::plugin_struct::StructScope;
use mam_core::query::{
    MediaKind, SearchFilters, SearchIndexRequest, SearchRequest, SortDirection, SortField,
    SortSpec, StructNodeFilter, StructNodeSel, StructVirtualNode,
};
use mam_core::scan::IngestError;

use super::*;
use crate::error::{CommandError, ErrorCode};
use crate::search_service::{SearchFailure, SearchService};
use crate::struct_dto::{StructFail, struct_error};
use crate::struct_test_env::{D, PLUGIN, SEnv, TV};

fn wire<E: Into<CommandError>>(e: E) -> (ErrorCode, String) {
    let e: CommandError = e.into();
    let json = serde_json::to_value(&e).unwrap();
    (e.code(), json["message"].as_str().unwrap().to_owned())
}

fn ingest_fail<T: Debug>(r: Result<T, IngestError>) -> (ErrorCode, String) {
    wire(r.expect_err("expected an error"))
}

fn struct_fail<T: Debug>(r: Result<T, StructFail>) -> (ErrorCode, String) {
    let e = struct_error(r.expect_err("expected an error"));
    wire(e)
}

fn search_fail<T: Debug>(r: Result<T, SearchFailure>) -> (ErrorCode, String) {
    wire(r.expect_err("expected an error"))
}

/// 메시지는 정적 문구 — 경로 구분자·폴더 이름을 싣지 않는다
fn assert_no_path(message: &str) {
    for bad in ['\\', '/', '"'] {
        assert!(
            !message.contains(bad),
            "message leaks path chars: {message}"
        );
    }
    assert!(
        !message.contains("shows") && !message.contains("secret"),
        "{message}"
    );
}

fn titles(items: &[mam_core::plugin_struct::nav::NodeInfo]) -> Vec<(&str, i64)> {
    items.iter().map(|i| (i.title.as_str(), i.count)).collect()
}

// ---------------------------------------------------------------- T-libgrp-60

#[test]
fn t_libgrp_60_errors_carry_the_field_name_and_no_path_for_every_group_command_and_gate() {
    // Arrange: 폴더 이름이 오류에 새지 않는지 보려고 눈에 띄는 경로의 폴더를 둔다
    let env = SEnv::new();
    let shows = env.folder("shows/secret-archive", false);
    env.groups.create("TV", &[shows]).unwrap();
    let too_many: Vec<i64> = (1..=501).collect();

    // Act
    let cases: Vec<(&str, (ErrorCode, String), &str)> = vec![
        (
            "create blank name",
            ingest_fail(env.groups.create("   ", &[])),
            "name",
        ),
        (
            "create 65 chars",
            ingest_fail(env.groups.create(&"가".repeat(65), &[])),
            "name",
        ),
        (
            "create control char",
            ingest_fail(env.groups.create("a\u{7}b", &[])),
            "name",
        ),
        (
            "create unknown folder",
            ingest_fail(env.groups.create("New", &[999_999])),
            "folderIds",
        ),
        (
            "create folder id 0",
            ingest_fail(env.groups.create("New", &[0])),
            "folderIds",
        ),
        (
            "create 501 folders",
            ingest_fail(env.groups.create("New", &too_many)),
            "folderIds",
        ),
        (
            "update unknown folder",
            ingest_fail(env.groups.update(1, None, Some(&[999_999]))),
            "folderIds",
        ),
        (
            "update blank name",
            ingest_fail(env.groups.update(1, Some(" "), None)),
            "name",
        ),
        (
            "reorder not a permutation",
            ingest_fail(env.groups.reorder(&[1, 2])),
            "groupIds",
        ),
        (
            "update group id 0",
            ingest_fail(check_group_id(0)),
            "groupId",
        ),
        (
            "update group id -3",
            ingest_fail(check_group_id(-3)),
            "groupId",
        ),
        (
            "delete group id 0",
            ingest_fail(delete_group(&env.groups, &env.svc, 0)),
            "groupId",
        ),
        (
            "struct_children group 0",
            struct_fail(env.api.children_in(PLUGIN, TV, None, None, 10, Some(0))),
            "groupId",
        ),
        (
            "struct_node_path group -1",
            struct_fail(env.api.node_path_in(PLUGIN, TV, 1, Some(-1))),
            "groupId",
        ),
        (
            "struct_trees group 0",
            struct_fail(env.api.trees_in("en", Some(0))),
            "groupId",
        ),
    ];

    // Assert: invalid_input 이고, 메시지에 필드명이 그대로 들어 있다 (프론트 GroupDialog 가 `includes` 로 칸을 고른다)
    for (label, (code, message), field) in &cases {
        assert_eq!(*code, ErrorCode::InvalidInput, "{label}");
        assert_eq!(message, &format!("invalid input: {field}"), "{label}");
        assert_no_path(message);
    }

    // 중복 이름(대소문자) / 없는 그룹
    let dup = ingest_fail(env.groups.create("tv", &[]));
    assert_eq!(
        dup,
        (
            ErrorCode::AlreadyRegistered,
            "already registered".to_owned()
        )
    );
    let gone = [
        ingest_fail(env.groups.update(777, Some("x"), None)),
        ingest_fail(delete_group(&env.groups, &env.svc, 777)),
        struct_fail(env.api.children_in(PLUGIN, TV, None, None, 10, Some(777))),
        struct_fail(env.api.trees_in("en", Some(777))),
    ];
    for (code, message) in gone {
        assert_eq!(code, ErrorCode::NotFound);
        assert_eq!(message, "not found");
        assert_no_path(&message);
    }
}

// ---------------------------------------------------------------- T-libgrp-61

const FIXTURE: &str = include_str!("library_groups_ipc_fixture.json");

fn kind(v: &serde_json::Value) -> std::mem::Discriminant<serde_json::Value> {
    std::mem::discriminant(v)
}

#[test]
fn t_libgrp_61_group_dto_matches_the_shared_ipc_fixture() {
    // Arrange: 공유 fixture (프론트 `ipc-groups.test.ts` 와 같은 파일 — 읽기만 한다)
    let fixture: serde_json::Value = serde_json::from_str(FIXTURE).unwrap();
    let expected = &fixture["libraryGroup"];
    assert_eq!(
        fixture.as_object().unwrap().len(),
        1,
        "fixture has one top-level key"
    );
    let int = |k: &str| expected[k].as_i64().unwrap();

    // Act: fixture 값으로 DTO 를 만들어 직렬화 -> 같은 JSON (필드명 camelCase · 누락·추가 필드 없음)
    let view = LibraryGroupView {
        group_id: int("groupId"),
        name: expected["name"].as_str().unwrap().to_owned(),
        sort_order: int("sortOrder"),
        folder_ids: expected["folderIds"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_i64().unwrap())
            .collect(),
        asset_count: int("assetCount"),
    };
    let round_trip = serde_json::to_value(&view).unwrap();

    // 실제 서비스가 돌려주는 값도 같은 키·같은 JSON 형(타입)
    let env = SEnv::new();
    let folder = env.folder("tv", false);
    let created = env.groups.create("TV", &[folder]).unwrap();
    let real = serde_json::to_value(&created).unwrap();
    let listed = serde_json::to_value(env.groups.list().unwrap()).unwrap();

    // Assert
    assert_eq!(round_trip, *expected);
    let keys = |v: &serde_json::Value| -> Vec<String> {
        let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
        k.sort();
        k
    };
    assert_eq!(keys(&real), keys(expected));
    for k in keys(expected) {
        assert_eq!(kind(&real[&k]), kind(&expected[&k]), "json type of {k}");
    }
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(listed[0], real);
    assert_eq!(real["folderIds"], serde_json::json!([folder]));
    assert_eq!(real["assetCount"], 0);
}

// ---------------------------------------------------------------- T-libgrp-62

struct Sfx {
    env: SEnv,
    search: Arc<SearchService>,
    tv: i64,
    film: i64,
    vault: i64,
    g_tv: i64,
    g_film: i64,
    g_both: i64,
    g_empty: i64,
    g_vault: i64,
}

impl Drop for Sfx {
    fn drop(&mut self) {
        self.search.shutdown();
    }
}

fn filters(group: Option<i64>) -> SearchFilters {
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
        group_id: group,
    }
}

fn request(query: &str, filters: SearchFilters, field: SortField) -> SearchRequest {
    SearchRequest {
        query: query.to_owned(),
        filters,
        sort: SortSpec {
            field,
            direction: SortDirection::Asc,
        },
        limit: 50,
        cursor: None,
        mode: None,
        direction: None,
        at: None,
    }
}

fn index_request(r: &SearchRequest) -> SearchIndexRequest {
    SearchIndexRequest {
        query: r.query.clone(),
        filters: r.filters.clone(),
        sort: r.sort,
        mode: r.mode,
    }
}

fn names(p: &mam_core::query::SearchPage) -> Vec<String> {
    let mut v: Vec<String> = p.items.iter().map(|i| i.file_name.clone()).collect();
    v.sort();
    v
}

/// 숨김 폴더 `vault` 의 자산도 색인된다(숨김은 질의 시점에 제외)
fn search_fixture() -> Sfx {
    let env = SEnv::new();
    let tv = env.folder("tv", false);
    let film = env.folder("film", false);
    let vault = env.folder("vault", true);
    for rel in [
        "tv/sunrise lake.png",
        "tv/forest.png",
        "tv/city.png",
        "film/sunrise lake.png",
        "film/desert.png",
        "vault/sunrise lake.png",
    ] {
        env.asset(rel);
    }
    env.exec(
        "INSERT INTO search_outbox (asset_id, revision, event_type, priority, created_at)
         SELECT asset_id, 1, 'upsert', 0, 0 FROM media_assets",
    );
    let search = env.search();
    let g_tv = env.groups.create("TV", &[tv]).unwrap().group_id;
    let g_film = env.groups.create("Film", &[film]).unwrap().group_id;
    let g_both = env.groups.create("Both", &[tv, film]).unwrap().group_id;
    let g_empty = env.groups.create("Empty", &[]).unwrap().group_id;
    let g_vault = env.groups.create("Vault", &[vault]).unwrap().group_id;
    let fx = Sfx {
        env,
        search,
        tv,
        film,
        vault,
        g_tv,
        g_film,
        g_both,
        g_empty,
        g_vault,
    };
    // 색인이 따라잡을 때까지 (숨김 폴더 자산 제외 5건) — 기존 검색 시험과 같은 방식
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Ok(p) = fx
            .search
            .search(&request("", filters(None), SortField::Name))
            && p.total == 5
        {
            break;
        }
        assert!(Instant::now() < deadline, "index was not ready in time");
        std::thread::sleep(Duration::from_millis(50));
    }
    fx
}

#[test]
fn t_libgrp_62_search_assets_with_group_id_browses_and_keywords_only_group_members() {
    // Arrange
    let fx = search_fixture();
    let search = |q: &str, g: Option<i64>| {
        fx.search
            .search(&request(q, filters(g), SortField::Name))
            .unwrap()
    };

    // Act / Assert: 탐색(빈 질의)
    assert_eq!(search("", None).total, 5);
    assert_eq!(
        names(&search("", Some(fx.g_tv))),
        ["city.png", "forest.png", "sunrise lake.png"]
    );
    assert_eq!(
        names(&search("", Some(fx.g_film))),
        ["desert.png", "sunrise lake.png"]
    );
    assert_eq!(
        search("", Some(fx.g_both)).total,
        5,
        "union of both folders"
    );
    // 연결 0개 · 숨김 폴더만 연결 -> 빈 결과 (오류 아님)
    assert_eq!(search("", Some(fx.g_empty)).total, 0);
    assert_eq!(search("", Some(fx.g_vault)).total, 0);

    // 키워드: 같은 이름의 파일이 세 폴더에 있어도 그룹 안의 것만
    assert_eq!(
        search("sunrise", None).total,
        2,
        "hidden folder is excluded"
    );
    let tv_hit = search("sunrise", Some(fx.g_tv));
    let film_hit = search("sunrise", Some(fx.g_film));
    assert_eq!((tv_hit.total, film_hit.total), (1, 1));
    assert_ne!(
        tv_hit.items[0].asset_id, film_hit.items[0].asset_id,
        "each group sees its own copy"
    );
    assert_eq!(search("sunrise", Some(fx.g_vault)).total, 0);

    // 그룹 지정 + 존재하지 않는 그룹/잘못된 번호
    assert_eq!(
        search_fail(
            fx.search
                .search(&request("", filters(Some(99_999)), SortField::Name))
        )
        .0,
        ErrorCode::NotFound
    );
    let (code, message) = search_fail(fx.search.search(&request(
        "",
        filters(Some(0)),
        SortField::Name,
    )));
    assert_eq!(
        (code, message.as_str()),
        (ErrorCode::InvalidInput, "invalid input: groupId")
    );
    // 폴더 연결 변경이 다음 질의에 바로 반영된다 (재색인 없음)
    fx.env
        .groups
        .update(fx.g_tv, None, Some(&[fx.film]))
        .unwrap();
    assert_eq!(
        names(&search("", Some(fx.g_tv))),
        ["desert.png", "sunrise lake.png"]
    );
}

#[test]
fn t_libgrp_62b_search_index_total_and_asset_count_equal_the_group_gallery_total() {
    // Arrange
    let fx = search_fixture();

    // Act / Assert: 모든 그룹에서 assetCount == 갤러리 total == search_index total
    for g in [fx.g_tv, fx.g_film, fx.g_both, fx.g_empty, fx.g_vault] {
        let req = request("", filters(Some(g)), SortField::Name);
        let page = fx.search.search(&req).unwrap();
        let index = fx.search.search_index(&index_request(&req)).unwrap();
        let count = fx.env.groups.get(g).unwrap().asset_count;
        assert_eq!(page.total, count, "group {g}: gallery total vs assetCount");
        assert_eq!(
            index.total, count,
            "group {g}: search_index total vs assetCount"
        );
    }
    // 숨김 폴더만 연결해도 연결(folderIds)은 유지된다
    assert_eq!(
        fx.env.groups.get(fx.g_vault).unwrap().folder_ids,
        [fx.vault]
    );
    assert_eq!(
        fx.env.groups.get(fx.g_both).unwrap().folder_ids,
        [fx.tv, fx.film]
    );
}

// ---------------------------------------------------------------- T-libgrp-63

struct Gfx {
    env: SEnv,
    search: Arc<SearchService>,
    d: D,
    shows: i64,
    other: i64,
    /// `other` 폴더의 자산 — S1 소속
    x1: i64,
    g_shows: i64,
    g_other: i64,
    g_both: i64,
}

impl Drop for Gfx {
    fn drop(&mut self) {
        self.search.shutdown();
    }
}

/// `seed()`(폴더 `shows`·숨김 `secret`) + 폴더 `other` 의 자산 x1(S1, 정렬 키 010) + 그룹 3개
fn struct_fixture() -> Gfx {
    let env = SEnv::new();
    let d = env.seed();
    let shows = env.count("SELECT folder_id FROM managed_folders WHERE rel_root = 'shows'");
    let other = env.folder("other", false);
    let x1 = env.asset("other/e1.png");
    env.member(x1, Some(d.s1), "010", 1.0);
    let search = env.search();
    let g_shows = env.groups.create("Shows", &[shows]).unwrap().group_id;
    let g_other = env.groups.create("Other", &[other]).unwrap().group_id;
    let g_both = env
        .groups
        .create("Both", &[shows, other, d.secret])
        .unwrap()
        .group_id;
    Gfx {
        env,
        search,
        d,
        shows,
        other,
        x1,
        g_shows,
        g_other,
        g_both,
    }
}

fn node_request(fx: &Gfx, sel: StructNodeSel, group: Option<i64>) -> SearchRequest {
    let mut f = filters(group);
    f.struct_node = Some(StructNodeFilter {
        plugin_id: PLUGIN.to_owned(),
        provider_id: TV.to_owned(),
        node: sel,
    });
    let _ = fx;
    request("", f, SortField::StructOrder)
}

fn gallery(fx: &Gfx, sel: StructNodeSel, group: Option<i64>) -> (Vec<i64>, i64) {
    let r = node_request(fx, sel, group);
    let page = fx.search.search(&r).unwrap();
    let total = fx.search.search_index(&index_request(&r)).unwrap().total;
    assert_eq!(page.total, total, "page total == search_index total");
    (page.items.iter().map(|i| i.asset_id).collect(), page.total)
}

fn tv_info(fx: &Gfx, group: Option<i64>) -> (i64, i64, i64, i64) {
    let trees = fx.env.api.trees_in("en", group).unwrap();
    let t = trees.iter().find(|t| t.provider_id == TV).unwrap();
    (t.classified, t.unclassified, t.review, t.unprocessed)
}

#[test]
fn t_libgrp_63_struct_commands_and_node_gallery_are_scoped_to_the_group() {
    // Arrange
    let fx = struct_fixture();
    let (api, d) = (&fx.env.api, &fx.d);
    let node = StructNodeSel::Node;

    // Act / Assert: struct_trees — 그룹 건수 (전역 = 그룹 합집합: 숨김 폴더 연결은 건수에 안 든다)
    assert_eq!(tv_info(&fx, None), (5, 1, 1, 1));
    assert_eq!(tv_info(&fx, Some(fx.g_shows)), (4, 1, 1, 1));
    assert_eq!(tv_info(&fx, Some(fx.g_other)), (1, 0, 0, 0));
    assert_eq!(tv_info(&fx, Some(fx.g_both)), (5, 1, 1, 1));

    // struct_children — 그룹 건수 > 0 인 노드만
    let kids = |g: Option<i64>, parent: Option<i64>| {
        api.children_in(PLUGIN, TV, parent, None, 50, g).unwrap()
    };
    assert_eq!(titles(&kids(None, None).items), [("A", 4), ("B", 1)]);
    assert_eq!(
        titles(&kids(Some(fx.g_shows), None).items),
        [("A", 3), ("B", 1)]
    );
    assert_eq!(titles(&kids(Some(fx.g_other), None).items), [("A", 1)]);
    assert_eq!(
        titles(&kids(Some(fx.g_shows), Some(d.a)).items),
        [("S1", 2), ("S2", 1)]
    );
    assert_eq!(
        titles(&kids(Some(fx.g_other), Some(d.a)).items),
        [("S1", 1)]
    );
    // 그룹에서 안 보이는 노드의 자식은 not_found
    assert_eq!(
        struct_fail(api.children_in(PLUGIN, TV, Some(d.b), None, 50, Some(fx.g_other))).0,
        ErrorCode::NotFound
    );

    // struct_node_path — 건수는 그룹 건수, 안 보이는 노드는 not_found
    let count = |g: Option<i64>, n: i64| api.node_path_in(PLUGIN, TV, n, g).map(|p| p.count);
    assert_eq!(count(None, d.s1).unwrap(), 3);
    assert_eq!(count(Some(fx.g_shows), d.s1).unwrap(), 2);
    assert_eq!(count(Some(fx.g_other), d.s1).unwrap(), 1);
    assert_eq!(
        struct_fail(count(Some(fx.g_other), d.s2)).0,
        ErrorCode::NotFound
    );
    let path = api
        .node_path_in(PLUGIN, TV, d.s1, Some(fx.g_other))
        .unwrap();
    assert_eq!(
        path.path
            .iter()
            .map(|p| p.title.as_str())
            .collect::<Vec<_>>(),
        ["A", "S1"]
    );

    // 그룹 ∩ 노드 search_assets / search_index
    assert_eq!(gallery(&fx, node(d.s1), None), (vec![d.e1, d.e2, fx.x1], 3));
    assert_eq!(
        gallery(&fx, node(d.s1), Some(fx.g_shows)),
        (vec![d.e1, d.e2], 2)
    );
    assert_eq!(gallery(&fx, node(d.s1), Some(fx.g_other)), (vec![fx.x1], 1));
    assert_eq!(
        gallery(&fx, node(d.a), Some(fx.g_shows)),
        (vec![d.e1, d.e2, d.e3], 3)
    );
    // 그룹에서 안 보이는 노드의 갤러리는 not_found
    let invisible = node_request(&fx, node(d.b), Some(fx.g_other));
    assert_eq!(
        search_fail(fx.search.search(&invisible)).0,
        ErrorCode::NotFound
    );
}

#[test]
fn t_libgrp_63b_virtual_nodes_filters_and_descending_order_honour_the_group() {
    // Arrange
    let fx = struct_fixture();
    let d = &fx.d;
    let un = StructNodeSel::Virtual(StructVirtualNode::Unclassified);
    let review = StructNodeSel::Virtual(StructVirtualNode::Review);

    // Act / Assert: 가상 노드(확인 필요·분류되지 않음)도 그룹 기준
    assert_eq!(gallery(&fx, un, Some(fx.g_shows)), (vec![d.un], 1));
    assert_eq!(gallery(&fx, review, Some(fx.g_shows)), (vec![d.rev], 1));
    assert_eq!(gallery(&fx, un, Some(fx.g_other)), (vec![], 0));
    assert_eq!(gallery(&fx, review, Some(fx.g_other)), (vec![], 0));

    // 내림차순 = 오름차순의 반대
    let mut desc = node_request(&fx, StructNodeSel::Node(d.a), Some(fx.g_shows));
    desc.sort.direction = SortDirection::Desc;
    let page = fx.search.search(&desc).unwrap();
    assert_eq!(
        page.items.iter().map(|i| i.asset_id).collect::<Vec<_>>(),
        [d.e3, d.e2, d.e1]
    );

    // 기본이 아닌 필터(SQL 건수·거름 경로)와 그룹의 조합 — total 이 목록 길이와 같다
    let mut online = node_request(&fx, StructNodeSel::Node(d.s1), Some(fx.g_other));
    online.filters.include_offline = false;
    let page = fx.search.search(&online).unwrap();
    assert_eq!((page.items.len() as i64, page.total), (1, 1));
    let mut video = online.clone();
    video.filters.media_types = vec![MediaKind::Video];
    let page = fx.search.search(&video).unwrap();
    assert_eq!(
        (page.items.len(), page.total),
        (0, 0),
        "images only in this group"
    );
    let mut online_un = node_request(&fx, un, Some(fx.g_shows));
    online_un.filters.include_offline = false;
    let page = fx.search.search(&online_un).unwrap();
    assert_eq!(
        page.items.iter().map(|i| i.asset_id).collect::<Vec<_>>(),
        [d.un]
    );

    // 없는 그룹 · 잘못된 번호
    let missing = node_request(&fx, StructNodeSel::Node(d.a), Some(99_999));
    assert_eq!(
        search_fail(fx.search.search(&missing)).0,
        ErrorCode::NotFound
    );
    assert_eq!(
        search_fail(fx.search.search_index(&index_request(&missing))).0,
        ErrorCode::NotFound
    );
    let bad = node_request(&fx, StructNodeSel::Node(d.a), Some(0));
    let (code, message) = search_fail(fx.search.search(&bad));
    assert_eq!(
        (code, message.as_str()),
        (ErrorCode::InvalidInput, "invalid input: groupId")
    );
    let _ = (fx.shows, fx.other);
}

#[test]
fn t_libgrp_63c_deleting_a_group_forgets_its_struct_cache_and_keeps_the_global_census() {
    // Arrange: 그룹 집계를 한 번 캐시에 올린다
    let fx = struct_fixture();
    let params = crate::struct_dto::resolve_params(&fx.env.rt, PLUGIN, TV).unwrap();
    let scope = StructScope::Group(fx.g_other);
    let cached = fx.env.svc.census_in(scope, PLUGIN, TV, &params).unwrap();
    let global = fx.env.svc.census(PLUGIN, TV, &params).unwrap();

    // Act
    delete_group(&fx.env.groups, &fx.env.svc, fx.g_other).unwrap();

    // Assert: 그룹이 사라져 not_found, 전역 집계는 같은 인스턴스, 목록에서도 빠진다
    assert_eq!(cached.nodes.len(), 2, "A and S1 only");
    assert!(matches!(
        fx.env.svc.census_in(scope, PLUGIN, TV, &params),
        Err(IngestError::NotFound)
    ));
    assert!(Arc::ptr_eq(
        &global,
        &fx.env.svc.census(PLUGIN, TV, &params).unwrap()
    ));
    assert!(
        fx.env
            .groups
            .list()
            .unwrap()
            .iter()
            .all(|g| g.group_id != fx.g_other)
    );
    assert_eq!(
        ingest_fail(delete_group(&fx.env.groups, &fx.env.svc, fx.g_other)).0,
        ErrorCode::NotFound
    );
}

// ---------------------------------------------------------------- T-libgrp-64

#[test]
fn t_libgrp_64_struct_branch_shape_allows_group_id_and_still_rejects_other_filters() {
    // Arrange
    let fx = struct_fixture();
    let d = &fx.d;
    let ok = node_request(&fx, StructNodeSel::Node(d.s1), Some(fx.g_shows));
    assert!(fx.search.search(&ok).is_ok(), "groupId alone is allowed");
    assert!(fx.search.search_index(&index_request(&ok)).is_ok());

    // Act / Assert: groupId 가 있어도 다른 필터·질의·정렬은 여전히 structNode 오류
    let mut cases: Vec<(&str, SearchRequest)> = Vec::new();
    let mut r = ok.clone();
    r.filters.tag_ids = vec![1];
    cases.push(("tag", r));
    let mut r = ok.clone();
    r.filters.favorites_only = true;
    cases.push(("favorites", r));
    let mut r = ok.clone();
    r.filters.size_min = Some(1);
    cases.push(("size", r));
    let mut r = ok.clone();
    r.query = "e1".into();
    cases.push(("query", r));
    let mut r = ok.clone();
    r.sort.field = SortField::Name;
    cases.push(("sort", r));
    for (label, r) in &cases {
        let (code, message) = search_fail(fx.search.search(r));
        assert_eq!(code, ErrorCode::InvalidInput, "{label}");
        assert_eq!(message, "invalid input: structNode", "{label}");
        let (code, _) = search_fail(fx.search.search_index(&index_request(r)));
        assert_eq!(code, ErrorCode::InvalidInput, "{label} (index)");
    }
    // 같은 요청에서 groupId 를 빼도 거부는 그대로 (groupId 가 거부 사유를 가리지 않는다)
    let mut r = cases[0].1.clone();
    r.filters.group_id = None;
    assert_eq!(search_fail(fx.search.search(&r)).0, ErrorCode::InvalidInput);

    // 없는 그룹은 not_found
    let missing = node_request(&fx, StructNodeSel::Node(d.s1), Some(424_242));
    assert_eq!(
        search_fail(fx.search.search(&missing)).0,
        ErrorCode::NotFound
    );
}

// ---------------------------------------------------------------- T-libgrp-65

#[test]
fn t_libgrp_65_struct_group_calls_are_gated_on_an_enabled_plugin_and_recover() {
    // Arrange
    let fx = struct_fixture();
    let (api, d, g) = (&fx.env.api, &fx.d, Some(fx.g_shows));
    assert!(
        api.children_in(PLUGIN, TV, None, None, 10, g).is_ok(),
        "gate open"
    );
    let sel = StructNodeSel::Node(d.s1);

    // Act: 꺼짐
    fx.env.set_enabled(false);
    let off = [
        struct_fail(api.children_in(PLUGIN, TV, None, None, 10, g)),
        struct_fail(api.node_path_in(PLUGIN, TV, d.a, g)),
        // 게이트가 인자 검사보다 먼저다: 꺼져 있으면 groupId 0 도 plugin_disabled
        struct_fail(api.children_in(PLUGIN, TV, None, None, 10, Some(0))),
        struct_fail(api.node_path_in(PLUGIN, TV, d.a, Some(0))),
    ];
    let trees_off = api.trees_in("en", g).unwrap();
    let search_off = fx.search.search(&node_request(&fx, sel, g));

    // Assert
    for (code, _) in &off {
        assert_eq!(*code, ErrorCode::PluginDisabled);
    }
    assert!(
        trees_off.is_empty(),
        "disabled plugin shows no tree (group exists)"
    );
    assert_eq!(search_fail(search_off).0, ErrorCode::NotFound);

    // 켜면 회복 (그룹 건수 그대로) — 켜진 상태에서 groupId 0 은 invalid_input
    fx.env.set_enabled(true);
    assert_eq!(
        titles(
            &api.children_in(PLUGIN, TV, None, None, 10, g)
                .unwrap()
                .items
        ),
        [("A", 3), ("B", 1)]
    );
    assert_eq!(tv_info(&fx, g), (4, 1, 1, 1));
    assert!(fx.search.search(&node_request(&fx, sel, g)).is_ok());
    assert_eq!(
        struct_fail(api.children_in(PLUGIN, TV, None, None, 10, Some(0))).0,
        ErrorCode::InvalidInput
    );
}

// ---------------------------------------------------------------- T-libgrp-66

#[test]
fn t_libgrp_66_calls_without_group_id_are_unchanged_by_group_activity() {
    // Arrange: 그룹이 없던 시점의 전역 결과를 JSON 으로 고정한다
    let env = SEnv::new();
    let d = env.seed();
    let search = env.search();
    struct Guard(Arc<SearchService>);
    impl Drop for Guard {
        fn drop(&mut self) {
            self.0.shutdown();
        }
    }
    let _guard = Guard(Arc::clone(&search));
    let snapshot = |env: &SEnv| {
        let mut out = vec![
            serde_json::to_value(env.api.trees_in("en", None).unwrap()).unwrap(),
            serde_json::to_value(
                env.api
                    .children_in(PLUGIN, TV, None, None, 50, None)
                    .unwrap(),
            )
            .unwrap(),
            serde_json::to_value(
                env.api
                    .children_in(PLUGIN, TV, Some(d.a), None, 50, None)
                    .unwrap(),
            )
            .unwrap(),
            serde_json::to_value(env.api.node_path_in(PLUGIN, TV, d.s1, None).unwrap()).unwrap(),
        ];
        for sel in [
            StructNodeSel::Node(d.a),
            StructNodeSel::Virtual(StructVirtualNode::Unclassified),
            StructNodeSel::Virtual(StructVirtualNode::Review),
        ] {
            let mut f = filters(None);
            f.struct_node = Some(StructNodeFilter {
                plugin_id: PLUGIN.to_owned(),
                provider_id: TV.to_owned(),
                node: sel,
            });
            let page = search
                .search(&request("", f, SortField::StructOrder))
                .unwrap();
            out.push(serde_json::json!({
                "ids": page.items.iter().map(|i| i.asset_id).collect::<Vec<_>>(),
                "total": page.total,
                "generation": page.generation,
            }));
        }
        out
    };
    let params = crate::struct_dto::resolve_params(&env.rt, PLUGIN, TV).unwrap();
    let before = snapshot(&env);
    let census_before = env.svc.census(PLUGIN, TV, &params).unwrap();

    // Act: 그룹 만들기·구성 조회·삭제를 거친다
    let shows = env.count("SELECT folder_id FROM managed_folders WHERE rel_root = 'shows'");
    let g = env.groups.create("Shows", &[shows]).unwrap().group_id;
    env.api.trees_in("en", Some(g)).unwrap();
    env.api
        .children_in(PLUGIN, TV, None, None, 50, Some(g))
        .unwrap();
    delete_group(&env.groups, &env.svc, g).unwrap();
    let after = snapshot(&env);

    // Assert: 전역 결과·집계 인스턴스(캐시)·세대가 그대로다
    assert_eq!(before, after);
    assert!(Arc::ptr_eq(
        &census_before,
        &env.svc.census(PLUGIN, TV, &params).unwrap()
    ));
    assert_eq!(
        env.api.trees_in("en", None).unwrap().len(),
        env.api.trees("en").unwrap().len()
    );
}
