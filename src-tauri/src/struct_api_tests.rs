//! 구성 보기 command 시험 (T-struct-*) — 실제 SQLite·실제 `PluginRuntime`(워커 없이 설치·켜기/끄기)·실제 `StructService`.
//! `StructApi` 는 Tauri command 본문이며 command 함수는 `spawn_blocking` + `struct_error` 만 더한다.
//! 분류: Happy / Boundary(인자 상한) / Validation(id·cursor) / Business rule(숨김·합치기·reset) / Gate(플러그인 켜짐·꺼짐)
#![allow(dead_code)]

use std::fmt::Debug;

use super::*;
use crate::error::ErrorCode;
use crate::struct_dto::struct_error;
use crate::struct_test_env::{MANIFEST_XS, MOVIES, PLUGIN, SEnv, TV};

fn code<T: Debug>(r: Result<T, StructFail>) -> ErrorCode {
    struct_error(r.expect_err("expected an error")).code()
}

fn titles(items: &[NodeInfo]) -> Vec<&str> {
    items.iter().map(|i| i.title.as_str()).collect()
}

fn events(env: &SEnv) -> Vec<(String, serde_json::Value)> {
    env.sink.take()
}

#[test]
fn t_struct_01_trees_have_translated_titles_sorted_with_hidden_excluded_counts() {
    // Arrange
    let env = SEnv::new();
    env.seed();

    // Act
    let en = env.api.trees("en").unwrap();
    let ko = env.api.trees("ko").unwrap();

    // Assert: 제목 순(영문 소문자), 구성 제목·플러그인 이름 번역
    assert_eq!(
        en.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(),
        ["Movie series", "TV series"]
    );
    assert!(en.iter().all(|t| t.plugin_name == "Struct Fixture"));
    let tv = &en[1];
    assert_eq!(
        (tv.plugin_id.as_str(), tv.provider_id.as_str()),
        (PLUGIN, TV)
    );
    // 숨김 폴더의 H 는 어느 건수에도 없다. A(3)+B(1)=분류됨 4, 확인 필요 1, 분류되지 않음 1, 처리 전 1
    assert_eq!(
        (
            tv.max_depth,
            tv.classified,
            tv.unclassified,
            tv.review,
            tv.unprocessed
        ),
        (2, 4, 1, 1, 1)
    );
    // movies 는 video 만 — 이미지 자산은 건수에 들지 않는다
    let movies = &en[0];
    assert_eq!(
        (
            movies.classified,
            movies.unclassified,
            movies.review,
            movies.unprocessed
        ),
        (0, 0, 0, 0)
    );
    assert!(
        ko.iter().any(|t| t.title == "TV 시리즈") && ko.iter().any(|t| t.title == "영화 시리즈")
    );
    assert!(ko.iter().all(|t| t.plugin_name == "구성 시험"));
}

#[test]
fn t_struct_02_trees_are_empty_when_disabled_and_zero_counts_without_registry_rows() {
    // Arrange
    let env = SEnv::new();

    // Act: 레지스트리에 구성 행이 아직 없다(읽기가 행을 만들지 않는다) -> 트리는 나오되 건수 0
    env.exec("DELETE FROM plugin_providers");
    let before = env.api.trees("en").unwrap();
    let rows = env.count("SELECT count(*) FROM plugin_providers");
    env.set_enabled(false);
    let off = env.api.trees("en").unwrap();

    // Assert
    assert_eq!(before.len(), 2);
    assert!(
        before
            .iter()
            .all(|t| (t.classified, t.unprocessed) == (0, 0))
    );
    assert_eq!(rows, 0, "reading must not create registry rows");
    assert!(off.is_empty(), "a disabled plugin shows no trees");
}

#[test]
fn t_struct_03_children_page_with_counts_and_reject_bad_arguments() {
    // Arrange
    let env = SEnv::new();
    let d = env.seed();

    // Act
    let roots = env.api.children(PLUGIN, TV, None, None, 100).unwrap();
    let kids = env.api.children(PLUGIN, TV, Some(d.a), None, 100).unwrap();
    let first = env.api.children(PLUGIN, TV, None, None, 1).unwrap();
    let second = env
        .api
        .children(PLUGIN, TV, None, first.next_cursor.as_deref(), 1)
        .unwrap();

    // Assert
    assert_eq!(titles(&roots.items), ["A", "B"]);
    assert_eq!(
        roots
            .items
            .iter()
            .map(|i| (i.count, i.has_children))
            .collect::<Vec<_>>(),
        [(3, true), (1, false)]
    );
    assert_eq!(titles(&kids.items), ["S1", "S2"]);
    assert_eq!((first.items.len(), second.items.len()), (1, 1));
    assert!(first.next_cursor.is_some() && second.next_cursor.is_none());
    assert_eq!(second.items[0].title, "B");
    // 경계·검증
    for bad in [0, 501, -1] {
        assert_eq!(
            code(env.api.children(PLUGIN, TV, None, None, bad)),
            ErrorCode::InvalidInput
        );
    }
    assert_eq!(
        code(env.api.children(PLUGIN, TV, Some(0), None, 10)),
        ErrorCode::InvalidInput
    );
    assert_eq!(
        code(env.api.children(PLUGIN, TV, None, Some("zzz"), 10)),
        ErrorCode::InvalidInput
    );
    assert_eq!(
        code(env.api.children(PLUGIN, TV, Some(99_999), None, 10)),
        ErrorCode::NotFound
    );
    assert_eq!(
        code(env.api.children(PLUGIN, TV, Some(d.hidden_node), None, 10)),
        ErrorCode::NotFound,
        "a node that only has hidden-folder members is not shown"
    );
}

#[test]
fn t_struct_04_node_path_is_not_found_for_hidden_and_merged_away_nodes() {
    // Arrange
    let env = SEnv::new();
    let d = env.seed();

    // Act / Assert: 정상
    let p = env.api.node_path(PLUGIN, TV, d.s1).unwrap();
    assert_eq!(
        p.path.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(),
        ["A", "S1"]
    );
    assert_eq!(p.count, 2);
    // 프론트 보기 보호 계약: 비표시·합쳐 사라진 노드는 not_found
    assert_eq!(
        code(env.api.node_path(PLUGIN, TV, d.hidden_node)),
        ErrorCode::NotFound
    );
    env.api.merge_node(PLUGIN, TV, d.a, d.b).unwrap();
    assert_eq!(
        code(env.api.node_path(PLUGIN, TV, d.a)),
        ErrorCode::NotFound
    );
    assert_eq!(
        code(env.api.node_path(PLUGIN, TV, -3)),
        ErrorCode::InvalidInput
    );
}

#[test]
fn t_struct_05_find_nodes_filters_by_title_and_lists_everything_for_an_empty_query() {
    // Arrange
    let env = SEnv::new();
    let d = env.seed();

    // Act
    let one = env.api.find_nodes(PLUGIN, TV, "s1", 10).unwrap();
    let all = env.api.find_nodes(PLUGIN, TV, "", 50).unwrap();
    let blank = env.api.find_nodes(PLUGIN, TV, "   ", 2).unwrap();
    let hidden = env.api.find_nodes(PLUGIN, TV, "h", 10).unwrap();

    // Assert
    assert_eq!(one.len(), 1);
    assert_eq!(one[0].info.node_id, d.s1);
    assert_eq!(
        one[0]
            .path
            .iter()
            .map(|e| e.title.as_str())
            .collect::<Vec<_>>(),
        ["A", "S1"]
    );
    // 빈 질의 = 표시 노드 전체(제목 순) — 숨김 폴더에만 있는 H 와 분류 안 된 노드는 없다
    assert_eq!(
        all.iter()
            .map(|m| m.info.title.as_str())
            .collect::<Vec<_>>(),
        ["A", "B", "S1", "S2"]
    );
    assert_eq!(all[0].info.count, 3);
    assert!(all[0].info.has_children && !all[1].info.has_children);
    assert_eq!(blank.len(), 2, "limit applies to the empty query too");
    assert!(hidden.is_empty());
    // 경계
    assert_eq!(
        code(env.api.find_nodes(PLUGIN, TV, &"x".repeat(101), 10)),
        ErrorCode::InvalidInput
    );
    assert!(env.api.find_nodes(PLUGIN, TV, &"x".repeat(100), 10).is_ok());
    for bad in [0, 51, -1] {
        assert_eq!(
            code(env.api.find_nodes(PLUGIN, TV, "a", bad)),
            ErrorCode::InvalidInput
        );
    }
}

#[test]
fn t_struct_06_asset_info_keeps_input_order_and_limits_the_batch() {
    // Arrange
    let env = SEnv::new();
    let d = env.seed();

    // Act
    let infos = env
        .api
        .asset_info(PLUGIN, TV, vec![d.rev, d.e1, 999_999, d.rev])
        .unwrap();

    // Assert
    assert_eq!(
        infos.iter().map(|i| i.asset_id).collect::<Vec<_>>(),
        [d.rev, d.e1]
    );
    let sug = infos[0]
        .suggestion
        .as_ref()
        .expect("review asset has a suggestion");
    assert_eq!(
        sug.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(),
        ["A", "S1"]
    );
    assert!(infos[1].suggestion.is_none() && !infos[1].overridden);
    assert!(env.api.asset_info(PLUGIN, TV, vec![]).unwrap().is_empty());
    assert!(env.api.asset_info(PLUGIN, TV, (1..=200).collect()).is_ok());
    assert_eq!(
        code(env.api.asset_info(PLUGIN, TV, (1..=201).collect())),
        ErrorCode::InvalidInput
    );
    assert_eq!(
        code(env.api.asset_info(PLUGIN, TV, vec![0])),
        ErrorCode::InvalidInput
    );
}

#[test]
fn t_struct_07_move_updates_counts_emits_the_event_and_rejects_foreign_nodes() {
    // Arrange
    let env = SEnv::new();
    let d = env.seed();
    let foreign = env.node_in(env.vm, &["Movie"]);

    // Act
    let moved = env
        .api
        .move_assets(PLUGIN, TV, vec![d.e1, d.e1], Some(d.b), false)
        .unwrap();
    let evs = events(&env);
    let excluded = env
        .api
        .move_assets(PLUGIN, TV, vec![d.e2], None, false)
        .unwrap();
    env.sink.take();
    let before = env.count("SELECT count(*) FROM plugin_struct_overrides");
    let to_foreign = env
        .api
        .move_assets(PLUGIN, TV, vec![d.e3], Some(foreign), false);
    let to_missing = env
        .api
        .move_assets(PLUGIN, TV, vec![d.e3], Some(99_999), false);

    // Assert
    assert_eq!(moved.updated, 1, "duplicates count once");
    assert_eq!(
        evs,
        [(
            "plugin://struct-changed".to_owned(),
            serde_json::json!({"pluginId": PLUGIN, "providerId": TV})
        )]
    );
    assert_eq!(env.api.node_path(PLUGIN, TV, d.b).unwrap().count, 2);
    assert_eq!(excluded.updated, 1);
    // e1 은 B 로, e2 는 구성에서 제외 -> S1 은 비어 표시 노드가 아니다. 제외된 e2 는 분류되지 않음으로
    assert_eq!(
        code(env.api.node_path(PLUGIN, TV, d.s1)),
        ErrorCode::NotFound
    );
    let tv = env
        .api
        .trees("en")
        .unwrap()
        .into_iter()
        .find(|t| t.provider_id == TV)
        .unwrap();
    assert_eq!(tv.unclassified, 2);
    assert_eq!(code(to_foreign), ErrorCode::NotFound);
    assert_eq!(code(to_missing), ErrorCode::NotFound);
    assert_eq!(
        env.count("SELECT count(*) FROM plugin_struct_overrides"),
        before
    );
    assert!(events(&env).is_empty(), "no event for a failed edit");
    // 한도
    assert_eq!(
        code(env.api.move_assets(PLUGIN, TV, vec![], Some(d.b), false)),
        ErrorCode::InvalidInput
    );
    assert_eq!(
        code(
            env.api
                .move_assets(PLUGIN, TV, (1..=5_001).collect(), Some(d.b), false)
        ),
        ErrorCode::InvalidInput
    );
    assert_eq!(
        code(env.api.move_assets(PLUGIN, TV, vec![-1], None, false)),
        ErrorCode::InvalidInput
    );
    assert_eq!(
        code(env.api.move_assets(PLUGIN, TV, vec![d.e3], Some(0), false)),
        ErrorCode::InvalidInput
    );
    assert!(events(&env).is_empty());
}

#[test]
fn t_struct_08_reset_restores_the_original_placement_and_ignores_the_node() {
    // Arrange
    let env = SEnv::new();
    let d = env.seed();
    env.api
        .move_assets(PLUGIN, TV, vec![d.e1], Some(d.b), false)
        .unwrap();
    env.sink.take();

    // Act: nodeId 는 무시된다(존재하지 않는 값이어도 reset 은 성공)
    let reset = env
        .api
        .move_assets(PLUGIN, TV, vec![d.e1], Some(99_999), true)
        .unwrap();
    let again = env
        .api
        .move_assets(PLUGIN, TV, vec![d.e1], None, true)
        .unwrap();

    // Assert
    assert_eq!((reset.updated, again.updated), (1, 0));
    assert_eq!(env.api.node_path(PLUGIN, TV, d.s1).unwrap().count, 2);
    assert_eq!(env.api.node_path(PLUGIN, TV, d.b).unwrap().count, 1);
    assert_eq!(env.count("SELECT count(*) FROM plugin_struct_overrides"), 0);
    assert_eq!(events(&env).len(), 2);
    assert_eq!(
        code(env.api.move_assets(PLUGIN, TV, vec![], None, true)),
        ErrorCode::InvalidInput
    );
}

#[test]
fn t_struct_09_accept_suggestion_only_touches_review_assets() {
    // Arrange
    let env = SEnv::new();
    let d = env.seed();
    env.sink.take();

    // Act: e1 은 확인 필요가 아니라 건너뛴다
    let out = env
        .api
        .accept_suggestions(PLUGIN, TV, vec![d.rev, d.e1])
        .unwrap();

    // Assert
    assert_eq!(out.updated, 1);
    assert_eq!(env.api.node_path(PLUGIN, TV, d.s1).unwrap().count, 3);
    let tv = env
        .api
        .trees("en")
        .unwrap()
        .into_iter()
        .find(|t| t.provider_id == TV)
        .unwrap();
    assert_eq!(tv.review, 0);
    assert_eq!(events(&env).len(), 1);
    assert_eq!(
        code(env.api.accept_suggestions(PLUGIN, TV, vec![])),
        ErrorCode::InvalidInput
    );
}

#[test]
fn t_struct_10_merge_unmerge_and_merges_follow_the_contract_errors() {
    // Arrange
    let env = SEnv::new();
    let d = env.seed();
    env.sink.take();

    // Act
    let merged = env.api.merge_node(PLUGIN, TV, d.a, d.b).unwrap();
    let merges = env.api.node_merges(PLUGIN, TV, d.b).unwrap();
    let merged_events = events(&env).len();
    let same = env.api.merge_node(PLUGIN, TV, d.b, d.b);
    let depth = env.api.merge_node(PLUGIN, TV, d.s2, d.b);
    let missing = env.api.merge_node(PLUGIN, TV, 99_999, d.b);
    let after_failures = events(&env).len();
    env.api.unmerge_node(PLUGIN, TV, d.a).unwrap();
    let unmerged_events = events(&env).len();
    let twice = env.api.unmerge_node(PLUGIN, TV, d.a);

    // Assert: 최종 대상 경로·건수 = B 에 A(3)가 더해진다
    assert_eq!(
        merged
            .path
            .iter()
            .map(|e| e.title.as_str())
            .collect::<Vec<_>>(),
        ["B"]
    );
    assert_eq!(merged.count, 4);
    assert_eq!(
        merges
            .iter()
            .map(|m| (m.node_id, m.title.as_str()))
            .collect::<Vec<_>>(),
        [(d.a, "A")]
    );
    assert_eq!(merged_events, 1);
    assert_eq!(code(same), ErrorCode::InvalidInput);
    assert_eq!(code(depth), ErrorCode::InvalidInput, "different depth");
    assert_eq!(code(missing), ErrorCode::NotFound);
    assert_eq!(after_failures, 0);
    assert_eq!(unmerged_events, 1);
    assert_eq!(code(twice), ErrorCode::NotFound, "nothing to unmerge");
    assert!(env.api.node_merges(PLUGIN, TV, d.b).unwrap().is_empty());
    assert_eq!(
        env.api.node_path(PLUGIN, TV, d.a).unwrap().count,
        3,
        "unmerge restores A"
    );
    assert_eq!(
        code(env.api.node_merges(PLUGIN, TV, 99_999)),
        ErrorCode::NotFound
    );
    assert_eq!(
        code(env.api.node_merges(PLUGIN, TV, 0)),
        ErrorCode::InvalidInput
    );
}

#[test]
fn t_struct_11_every_command_is_gated_on_an_enabled_ok_plugin_with_that_structure() {
    // Arrange
    let env = SEnv::new();
    let d = env.seed();
    env.sink.take();
    let overrides = env.count("SELECT count(*) FROM plugin_struct_overrides");

    // Act: 게이트 ON(켜짐) 이면 같은 호출이 성공한다
    assert!(env.api.children(PLUGIN, TV, None, None, 10).is_ok());
    env.set_enabled(false);
    let results: Vec<(&str, ErrorCode)> = vec![
        (
            "children",
            code(env.api.children(PLUGIN, TV, None, None, 10)),
        ),
        ("node_path", code(env.api.node_path(PLUGIN, TV, d.a))),
        ("find_nodes", code(env.api.find_nodes(PLUGIN, TV, "a", 10))),
        (
            "asset_info",
            code(env.api.asset_info(PLUGIN, TV, vec![d.e1])),
        ),
        (
            "move",
            code(
                env.api
                    .move_assets(PLUGIN, TV, vec![d.e1], Some(d.b), false),
            ),
        ),
        (
            "reset",
            code(env.api.move_assets(PLUGIN, TV, vec![d.e1], None, true)),
        ),
        (
            "accept",
            code(env.api.accept_suggestions(PLUGIN, TV, vec![d.rev])),
        ),
        ("merge", code(env.api.merge_node(PLUGIN, TV, d.a, d.b))),
        ("unmerge", code(env.api.unmerge_node(PLUGIN, TV, d.a))),
        ("merges", code(env.api.node_merges(PLUGIN, TV, d.a))),
    ];

    // Assert
    for (name, c) in &results {
        assert_eq!(*c, ErrorCode::PluginDisabled, "{name}");
    }
    assert_eq!(
        env.count("SELECT count(*) FROM plugin_struct_overrides"),
        overrides
    );
    assert!(events(&env).is_empty(), "denied edits emit nothing");
    env.set_enabled(true);
    assert!(
        env.api.children(PLUGIN, TV, None, None, 10).is_ok(),
        "re-enabling shows the tree again"
    );
}

#[test]
fn t_struct_12_unknown_plugin_provider_or_malformed_ids_are_rejected_before_any_work() {
    // Arrange
    let env = SEnv::new();
    env.seed();

    // Act / Assert
    assert_eq!(
        code(env.api.children("com.nope", TV, None, None, 10)),
        ErrorCode::NotFound
    );
    assert_eq!(
        code(env.api.children(PLUGIN, "nope", None, None, 10)),
        ErrorCode::NotFound
    );
    assert_eq!(
        code(env.api.children("", TV, None, None, 10)),
        ErrorCode::InvalidInput
    );
    assert_eq!(
        code(env.api.children(PLUGIN, "a\0b", None, None, 10)),
        ErrorCode::InvalidInput
    );
    assert_eq!(
        code(env.api.children(&"p".repeat(257), TV, None, None, 10)),
        ErrorCode::InvalidInput
    );
    // 두 번째 구성(movies)은 별도 트리다
    assert!(
        env.api
            .children(PLUGIN, MOVIES, None, None, 10)
            .unwrap()
            .items
            .is_empty()
    );
}

#[test]
fn t_struct_13_struct_error_maps_every_failure_to_a_contract_code_without_paths() {
    // Arrange
    let secret = "C:\\Users\\someone\\secret.js";
    let cases: Vec<(StructFail, ErrorCode)> = vec![
        (StructFail::Invalid("assetIds"), ErrorCode::InvalidInput),
        (
            StructFail::Run(RunError::Disabled),
            ErrorCode::PluginDisabled,
        ),
        (StructFail::Run(RunError::NotInstalled), ErrorCode::NotFound),
        (
            StructFail::Run(RunError::UnknownTarget),
            ErrorCode::NotFound,
        ),
        (
            StructFail::Ingest(IngestError::NotFound),
            ErrorCode::NotFound,
        ),
        (
            StructFail::Ingest(IngestError::InvalidInput("cycle")),
            ErrorCode::InvalidInput,
        ),
        (
            StructFail::Ingest(IngestError::InvalidInput("quota")),
            ErrorCode::InvalidInput,
        ),
        (
            StructFail::Ingest(IngestError::Io(std::io::Error::other(secret))),
            ErrorCode::Io,
        ),
    ];

    // Act / Assert
    for (fail, want) in cases {
        let label = format!("{fail:?}");
        let e = struct_error(fail);
        assert_eq!(e.code(), want, "{label}");
        let text = serde_json::to_string(&e).unwrap();
        assert!(
            !text.contains("Users") && !text.contains("secret"),
            "{label}: {text}"
        );
    }
}

#[test]
fn t_struct_14_trees_report_exclusions_and_the_excluded_unclassified_count() {
    // 분류: Happy / Business rule(게이트 ON: excludeClassifiedBy 선언)
    // Arrange: tv 노드에 분류된 영상 1건·movies 작은 노드 1건·movies 미분류 1건·tv 미분류 1건(둘 다 없음)
    let env = SEnv::new_with(MANIFEST_XS);
    env.folder("lib", false);
    let (tv_only, small, both_none) = (
        env.asset_of("lib/ep.mkv", "video"),
        env.asset_of("lib/solo.mkv", "video"),
        env.asset_of("lib/none.mkv", "video"),
    );
    let show = env.node(&["Show"]);
    let solo = env.node_in(env.vm, &["Solo"]);
    env.member(tv_only, Some(show), "001", 1.0);
    env.member_in(env.vm, tv_only, None, "", 1.0);
    env.member(small, None, "", 1.0);
    env.member_in(env.vm, small, Some(solo), "001", 1.0);
    env.member(both_none, None, "", 1.0);
    env.member_in(env.vm, both_none, None, "", 1.0);

    // Act
    let trees = env.api.trees("ko").unwrap();
    let find = |id: &str| trees.iter().find(|t| t.provider_id == id).unwrap();
    let (tv, movies) = (find(TV), find(MOVIES));

    // Assert
    assert_eq!(
        movies.excluded_by,
        [StructExcludedBy {
            provider_id: TV.into(),
            title: "TV 시리즈".into()
        }]
    );
    assert_eq!(
        movies.unclassified, 2,
        "tv_only is excluded; the small movies node (minMembers 2) flows back into unclassified with both_none"
    );
    assert_eq!(tv.excluded_by.len(), 1);
    assert_eq!(tv.excluded_by[0].title, "영화 시리즈");
    assert_eq!(tv.classified, 1);
    assert_eq!(
        tv.unclassified, 1,
        "solo is classified in a small movies node -> excluded; both_none stays"
    );
}

#[test]
fn t_struct_15_a_disabled_plugin_has_no_trees_or_params() {
    // 분류: Gate(꺼짐)
    // Arrange
    let env = SEnv::new_with(MANIFEST_XS);

    // Act
    let on = crate::struct_dto::resolve_params(&env.rt, PLUGIN, MOVIES).unwrap();
    env.set_enabled(false);
    let off_trees = env.api.trees("en").unwrap();
    let off_params = crate::struct_dto::resolve_params(&env.rt, PLUGIN, MOVIES);

    // Assert
    assert_eq!(on.exclude_by.len(), 1);
    assert_eq!(on.exclude_by[0].provider_id, TV);
    assert!(off_trees.is_empty());
    assert!(off_params.is_none());
    assert!(crate::struct_dto::resolve_params(&env.rt, PLUGIN, "nope").is_none());
}

#[test]
fn t_struct_02b_unregistered_providers_report_in_scope_target_assets_as_unprocessed_globally_and_per_group()
 {
    // Arrange — 레지스트리에 구성 행이 없고(업그레이드 직후 새 구성), 영상 2·이미지 1(범위 안) + 다른 폴더 영상 1
    let env = SEnv::new();
    let shows = env.folder("shows", false);
    env.folder("other", false);
    env.asset_of("shows/a.mkv", "video");
    env.asset_of("shows/b.mkv", "video");
    env.asset_of("shows/c.png", "image");
    env.asset_of("other/d.mkv", "video");
    env.exec("DELETE FROM plugin_providers");
    let group = env.groups.create("Shows", &[shows]).unwrap().group_id;

    // Act
    let global = env.api.trees("en").unwrap();
    let in_group = env.api.trees_in("en", Some(group)).unwrap();
    let rows = env.count("SELECT count(*) FROM plugin_providers");
    let missing = env.api.trees_in("en", Some(group + 99));

    // Assert — tv(이미지·영상) 4/3, movies(영상) 3/2. 읽기는 레지스트리 행을 만들지 않는다. 없는 그룹은 오류
    let un = |v: &[StructTreeInfo], id: &str| {
        v.iter().find(|t| t.provider_id == id).unwrap().unprocessed
    };
    assert_eq!((un(&global, TV), un(&global, MOVIES)), (4, 3));
    assert_eq!((un(&in_group, TV), un(&in_group, MOVIES)), (3, 2));
    assert_eq!(rows, 0);
    assert!(missing.is_err());
}
