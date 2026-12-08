//! 그룹 시리즈 그리드 시험 (T-struct-series-*) — 실제 SQLite·실제 `PluginRuntime`·실제 `StructService`.
//! 분류: Happy(정렬·구간·커서) / Boundary(limit·빈 그룹) / Validation(커서·limit·그룹 id) / Business rule(그룹 범위·합쳐진 노드·수정·여러 구성) /
//! External(꺼진 플러그인) / Concurrency(캐시 재사용·무효화)
#![allow(dead_code)]

use std::collections::HashSet;
use std::fmt::Debug;

use mam_core::plugin_struct::placement::SERIES_COVER_SQL;
use mam_core::plugin_struct::{NodeSel, PageRequest, StructScope};
use mam_search::coordinator::name_initial_bounds;

use super::*;
use crate::error::ErrorCode;
use crate::struct_dto::{StructTreeInfo, struct_error};
use crate::struct_test_env::{MOVIES, PLUGIN, SEnv, TV};

fn code<T: Debug>(r: Result<T, StructFail>) -> ErrorCode {
    struct_error(r.expect_err("expected an error")).code()
}

/// `folder_dir` 아래에 자산 `n` 개를 만들고 `tv` 구성의 1단 노드 `title` 에 `sort` 순으로 소속시킨다
fn series(env: &SEnv, folder_dir: &str, title: &str, n: usize) -> (i64, Vec<i64>) {
    let node = env.node(&[title]);
    let tag = env.count("SELECT count(*) FROM media_assets");
    let assets: Vec<i64> = (0..n)
        .map(|i| {
            let a = env.asset(&format!("{folder_dir}/s{tag}/e{i}.png"));
            env.member(a, Some(node), &format!("{i:03}"), 1.0);
            a
        })
        .collect();
    (node, assets)
}

fn titles(page: &StructSeriesPage) -> Vec<&str> {
    page.items.iter().map(|i| i.title.as_str()).collect()
}

fn all(env: &SEnv, group: i64) -> StructSeriesPage {
    env.api.group_series(group, None, 200).unwrap()
}

/// 구성 갤러리가 노드를 열었을 때 첫 자산 (그룹 범위)
fn gallery_first(env: &SEnv, group: i64, provider: &str, node: i64) -> Option<i64> {
    let params = env.api.params(PLUGIN, provider).unwrap();
    let req = PageRequest {
        sel: NodeSel::Node(node),
        limit: 1,
        cursor: None,
        backward: false,
        at: None,
        include_missing: false,
        online_volumes: None,
        media_types: Vec::new(),
    };
    env.svc
        .page_in(StructScope::Group(group), PLUGIN, provider, &params, &req)
        .unwrap()
        .ids
        .first()
        .copied()
}

fn mixed_env() -> (SEnv, i64) {
    let env = SEnv::new();
    let shows = env.folder("shows", false);
    for t in [
        "banana",
        "Apple",
        "_under",
        "123",
        "나의 아저씨",
        "가문",
        "Éclair",
        "zeta",
        "Ωmega",
    ] {
        series(&env, "shows", t, 1);
    }
    let g = env.groups.create("G", &[shows]).unwrap().group_id;
    (env, g)
}

#[test]
fn t_struct_series_01_mixed_titles_sort_by_codepoint_key_and_sections_are_contiguous() {
    // Arrange
    let (env, g) = mixed_env();

    // Act
    let page = all(&env, g);
    let index = env.api.group_series_index(g).unwrap();

    // Assert: 키 = NFC + 소문자, 코드포인트 순 (숫자·기호 < a..z < 악센트·그리스 < 한글)
    assert_eq!(
        titles(&page),
        [
            "123",
            "_under",
            "Apple",
            "banana",
            "zeta",
            "Éclair",
            "Ωmega",
            "가문",
            "나의 아저씨"
        ]
    );
    assert_eq!(page.total, 9);
    // 구간: name_initial_bounds 키만, 목록 순서, 빈 구간 없음, Σcount = total
    let got: Vec<(&str, i64)> = index
        .sections
        .iter()
        .map(|s| (s.key.as_str(), s.count))
        .collect();
    assert_eq!(
        got,
        [
            ("sym", 2),
            ("a", 1),
            ("b", 1),
            ("z", 1),
            ("etc", 2),
            ("ㄱ", 1),
            ("ㄴ", 1)
        ]
    );
    assert_eq!(index.kind, IndexKind::Initial);
    assert_eq!(index.total, 9);
    assert_eq!(
        index.sections.iter().map(|s| s.count).sum::<i64>(),
        index.total
    );
    assert!(
        index
            .sections
            .iter()
            .all(|s| s.label.is_none() && s.count > 0)
    );
    // 구간 키의 순서가 name_initial_bounds 의 순서와 같다 (연속성)
    let order: Vec<String> = name_initial_bounds().into_iter().map(|(k, _)| k).collect();
    let pos: Vec<usize> = index
        .sections
        .iter()
        .map(|s| order.iter().position(|k| *k == s.key).unwrap())
        .collect();
    assert!(pos.windows(2).all(|w| w[0] < w[1]));
}

#[test]
fn t_struct_series_02_cursor_continues_without_gaps_or_duplicates() {
    // Arrange
    let (env, g) = mixed_env();
    let full: Vec<String> = all(&env, g).items.into_iter().map(|i| i.title).collect();

    // Act: 4장씩
    let mut got = Vec::new();
    let mut cursor: Option<String> = None;
    let mut pages = 0;
    loop {
        let p = env.api.group_series(g, cursor.as_deref(), 4).unwrap();
        assert_eq!(p.total, 9);
        got.extend(p.items.into_iter().map(|i| i.title));
        pages += 1;
        cursor = p.next_cursor;
        if cursor.is_none() {
            break;
        }
    }

    // Assert
    assert_eq!(got, full);
    assert_eq!(pages, 3);
    assert_eq!(got.iter().collect::<HashSet<_>>().len(), got.len());
}

#[test]
fn t_struct_series_03_limit_and_cursor_are_validated() {
    // Arrange
    let (env, g) = mixed_env();

    // Act / Assert: limit 경계 1..=200
    assert_eq!(env.api.group_series(g, None, 1).unwrap().items.len(), 1);
    assert_eq!(env.api.group_series(g, None, 200).unwrap().items.len(), 9);
    for bad in [0, 201, -1, i64::MAX] {
        assert_eq!(
            code(env.api.group_series(g, None, bad)),
            ErrorCode::InvalidInput,
            "{bad}"
        );
    }
    // 커서 형식
    for bad in ["", "sr1:", "sr1:x", "sr1:-1", "c1:1", "st1:AAAA", "1"] {
        assert_eq!(
            code(env.api.group_series(g, Some(bad), 10)),
            ErrorCode::InvalidInput,
            "{bad}"
        );
    }
    // 끝을 넘은 커서는 빈 페이지
    let past = env.api.group_series(g, Some("sr1:99"), 10).unwrap();
    assert!(past.items.is_empty() && past.next_cursor.is_none() && past.total == 9);
    // 그룹 id
    for bad in [0, -3] {
        assert_eq!(
            code(env.api.group_series(bad, None, 10)),
            ErrorCode::InvalidInput
        );
        assert_eq!(
            code(env.api.group_series_index(bad)),
            ErrorCode::InvalidInput
        );
    }
}

#[test]
fn t_struct_series_04_unknown_group_is_not_found() {
    // Arrange
    let (env, g) = mixed_env();

    // Act / Assert
    assert_eq!(
        code(env.api.group_series(g + 99, None, 10)),
        ErrorCode::NotFound
    );
    assert_eq!(
        code(env.api.group_series_index(g + 99)),
        ErrorCode::NotFound
    );
}

#[test]
fn t_struct_series_05_group_scope_excludes_nodes_that_only_exist_in_other_folders() {
    // Arrange: X 는 other 에만, Y 는 두 폴더에 걸침
    let env = SEnv::new();
    let shows = env.folder("shows", false);
    env.folder("other", false);
    series(&env, "shows", "Only in group", 2);
    let (y, _) = series(&env, "shows", "Both", 2);
    series(&env, "other", "Only elsewhere", 5);
    let extra = env.asset("other/both-extra.png");
    env.member(extra, Some(y), "009", 1.0);
    let g = env.groups.create("G", &[shows]).unwrap().group_id;

    // Act
    let page = all(&env, g);
    let tree = env.api.trees_in("en", Some(g)).unwrap();

    // Assert: 다른 폴더에만 있는 노드는 없고, 건수는 그룹 안 자산만
    assert_eq!(titles(&page), ["Both", "Only in group"]);
    assert_eq!(
        page.items.iter().map(|i| i.count).collect::<Vec<_>>(),
        [2, 2]
    );
    let tv = tree.iter().find(|t| t.provider_id == TV).unwrap();
    assert_eq!(tv.root_count, 2);
}

#[test]
fn t_struct_series_06_root_count_differs_between_global_and_group_scope() {
    // Arrange
    let env = SEnv::new();
    let shows = env.folder("shows", false);
    env.folder("other", false);
    series(&env, "shows", "A", 1);
    series(&env, "shows", "B", 1);
    series(&env, "other", "C", 1);
    let g = env.groups.create("G", &[shows]).unwrap().group_id;

    // Act
    let root = |v: Vec<StructTreeInfo>, p: &str| {
        v.into_iter()
            .find(|t| t.provider_id == p)
            .unwrap()
            .root_count
    };
    let global = env.api.trees("en").unwrap();
    let scoped = env.api.trees_in("en", Some(g)).unwrap();

    // Assert: 구성에 노드가 없는 movies 는 0
    assert_eq!(root(global.clone(), TV), 3);
    assert_eq!(root(scoped.clone(), TV), 2);
    assert_eq!(root(global, MOVIES), 0);
    assert_eq!(root(scoped, MOVIES), 0);
}

#[test]
fn t_struct_series_07_trees_are_merged_into_one_sorted_list() {
    // Arrange: tv 의 "Gamma"·"alpha" + movies(영상 2건 이상이어야 표시) 의 "Beta"
    let env = SEnv::new();
    let shows = env.folder("shows", false);
    series(&env, "shows", "Gamma", 1);
    series(&env, "shows", "alpha", 1);
    let beta = env.node_in(env.vm, &["Beta"]);
    for i in 0..2 {
        let a = env.asset_of(&format!("shows/beta/e{i}.mkv"), "video");
        env.member_in(env.vm, a, Some(beta), &format!("{i:03}"), 1.0);
    }
    let g = env.groups.create("G", &[shows]).unwrap().group_id;

    // Act
    let page = all(&env, g);

    // Assert
    assert_eq!(titles(&page), ["alpha", "Beta", "Gamma"]);
    let providers: Vec<&str> = page.items.iter().map(|i| i.provider_id.as_str()).collect();
    assert_eq!(providers, [TV, MOVIES, TV]);
    assert!(
        page.items
            .iter()
            .all(|i| i.plugin_id == PLUGIN && i.cover_asset_id.is_some())
    );
    assert_eq!(env.api.group_series_index(g).unwrap().total, 3);
}

#[test]
fn t_struct_series_08_tie_break_is_title_then_provider_then_node() {
    // Arrange: 같은 정렬 키("abc")를 가진 서로 다른 제목·같은 제목 두 노드
    let env = SEnv::new();
    let shows = env.folder("shows", false);
    let (n1, _) = series(&env, "shows", "ABC", 1);
    let (n2, _) = series(&env, "shows", "abc", 1);
    let g = env.groups.create("G", &[shows]).unwrap().group_id;

    // Act
    let page = all(&env, g);

    // Assert: 키가 같으면 제목(코드포인트: 대문자 먼저)
    assert_eq!(titles(&page), ["ABC", "abc"]);
    assert_eq!(
        page.items.iter().map(|i| i.node_id).collect::<Vec<_>>(),
        [n1, n2]
    );
}

#[test]
fn t_struct_series_09_cover_is_the_first_gallery_asset_including_descendants() {
    // Arrange: A = 자기 소속(sort 009) + 하위 S1(001) — 갤러리는 열린 노드 자신의 소속이 먼저. B = 하위에만 (002, 001)
    let env = SEnv::new();
    let shows = env.folder("shows", false);
    let a = env.node(&["A"]);
    let s1 = env.node(&["A", "S1"]);
    let own = env.asset("shows/a/own.png");
    let child = env.asset("shows/a/s1/c.png");
    env.member(own, Some(a), "009", 1.0);
    env.member(child, Some(s1), "001", 1.0);
    let b = env.node(&["B"]);
    let bs = env.node(&["B", "S"]);
    let b2 = env.asset("shows/b/2.png");
    let b1 = env.asset("shows/b/1.png");
    env.member(b2, Some(bs), "002", 1.0);
    env.member(b1, Some(bs), "001", 1.0);
    let g = env.groups.create("G", &[shows]).unwrap().group_id;

    // Act
    let page = all(&env, g);

    // Assert: 정렬 키 순서(자산 id 순서와 다르다)와 하위 포함
    let cover = |t: &str| {
        page.items
            .iter()
            .find(|i| i.title == t)
            .unwrap()
            .cover_asset_id
    };
    assert_eq!(cover("A"), Some(own));
    assert_eq!(cover("B"), Some(b1));
    for item in &page.items {
        assert_eq!(
            item.cover_asset_id,
            gallery_first(&env, g, TV, item.node_id),
            "{}",
            item.title
        );
    }
    assert_eq!(page.items.iter().find(|i| i.title == "A").unwrap().count, 2);
    let _ = (b, s1);
}

#[test]
fn t_struct_series_10_cover_skips_hidden_missing_and_other_group_assets() {
    // Arrange: 첫 소속(sort 000)이 숨김 폴더·파일 없음·다른 폴더에 있어도 보이는 첫 소속을 고른다
    let env = SEnv::new();
    let shows = env.folder("shows", false);
    env.folder("other", false);
    let secret = env.folder("secret", true);
    let node = env.node(&["Show"]);
    let outside = env.asset("other/x/0.png");
    let hidden = env.asset("secret/x/1.png");
    let missing = env.asset("shows/x/2.png");
    let visible = env.asset("shows/x/3.png");
    let later = env.asset("shows/x/4.png");
    for (a, sort) in [
        (outside, "000"),
        (hidden, "001"),
        (missing, "002"),
        (visible, "003"),
        (later, "004"),
    ] {
        env.member(a, Some(node), sort, 1.0);
    }
    env.exec(&format!(
        "UPDATE file_locations SET presence = 'missing' WHERE asset_id = {missing}"
    ));
    let g = env.groups.create("G", &[shows]).unwrap().group_id;

    // Act
    let page = all(&env, g);

    // Assert
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].cover_asset_id, Some(visible));
    assert_eq!(page.items[0].count, 2);
    assert_eq!(
        page.items[0].cover_asset_id,
        gallery_first(&env, g, TV, node)
    );
    let _ = secret;
}

#[test]
fn t_struct_series_11_cover_follows_merged_nodes_and_overrides() {
    // Arrange: from 의 소속(sort 000)이 to 로 합쳐지면 to 갤러리의 첫 자산이 된다. N 은 수정으로만 채워진 노드
    let env = SEnv::new();
    let shows = env.folder("shows", false);
    let to = env.node(&["Target"]);
    let from = env.node(&["Source"]);
    let t1 = env.asset("shows/t/1.png");
    let f1 = env.asset("shows/f/1.png");
    env.member(t1, Some(to), "005", 1.0);
    env.member(f1, Some(from), "000", 1.0);
    let moved_to = env.node(&["Moved here"]);
    let seed = env.node(&["Seed"]);
    let m1 = env.asset("shows/m/1.png");
    let s1 = env.asset("shows/s/1.png");
    env.member(m1, Some(seed), "001", 1.0);
    env.member(s1, Some(seed), "002", 1.0);
    env.svc.merge_node(PLUGIN, TV, from, to).unwrap();
    env.api
        .move_assets(PLUGIN, TV, vec![m1], Some(moved_to), false)
        .unwrap();
    let g = env.groups.create("G", &[shows]).unwrap().group_id;

    // Act
    let page = all(&env, g);

    // Assert: 합쳐진 Source 는 목록에서 사라지고 Target 이 원래 소속을 포함한다. 수정으로 옮겨진 자산이 Moved here 의 대표
    assert_eq!(titles(&page), ["Moved here", "Seed", "Target"]);
    let cover = |t: &str| {
        page.items
            .iter()
            .find(|i| i.title == t)
            .unwrap()
            .cover_asset_id
    };
    assert_eq!(cover("Target"), Some(f1));
    assert_eq!(cover("Moved here"), Some(m1));
    assert_eq!(cover("Seed"), Some(s1));
    for item in &page.items {
        assert_eq!(
            item.cover_asset_id,
            gallery_first(&env, g, TV, item.node_id),
            "{}",
            item.title
        );
    }
}

#[test]
fn t_struct_series_12_non_visible_nodes_have_no_cover() {
    // Arrange: 숨김 폴더에만 있는 노드·없는 노드
    let env = SEnv::new();
    let shows = env.folder("shows", false);
    env.folder("secret", true);
    let (ok, assets) = series(&env, "shows", "Ok", 1);
    let (hidden, _) = series(&env, "secret", "Hidden", 1);
    let g = env.groups.create("G", &[shows]).unwrap().group_id;
    let params = env.api.params(PLUGIN, TV).unwrap();

    // Act
    let covers = env
        .svc
        .series_covers(
            StructScope::Group(g),
            PLUGIN,
            TV,
            &params,
            &[hidden, 999_999, ok, ok],
        )
        .unwrap();
    let none = env
        .svc
        .series_covers(StructScope::Group(g), PLUGIN, TV, &params, &[])
        .unwrap();

    // Assert: 입력 순서·길이 유지, 중복 입력도 같은 답
    assert_eq!(covers, [None, None, Some(assets[0]), Some(assets[0])]);
    assert!(none.is_empty());
    assert_eq!(
        env.svc
            .series_covers(StructScope::Group(g + 99), PLUGIN, TV, &params, &[ok])
            .unwrap_err()
            .to_string(),
        IngestError::NotFound.to_string()
    );
}

#[test]
fn t_struct_series_13_group_with_only_hidden_folders_is_empty() {
    // Arrange
    let env = SEnv::new();
    env.folder("shows", false);
    let secret = env.folder("secret", true);
    series(&env, "secret", "Hidden", 2);
    series(&env, "shows", "Visible", 1);
    let g = env
        .groups
        .create("Hidden only", &[secret])
        .unwrap()
        .group_id;
    let empty_group = env.groups.create("No folders", &[]).unwrap().group_id;

    // Act / Assert
    for group in [g, empty_group] {
        let page = all(&env, group);
        assert!(page.items.is_empty() && page.next_cursor.is_none() && page.total == 0);
        let index = env.api.group_series_index(group).unwrap();
        assert_eq!((index.total, index.sections.len()), (0, 0));
    }
}

#[test]
fn t_struct_series_14_disabled_plugin_contributes_no_series() {
    // Arrange
    let (env, g) = mixed_env();
    assert_eq!(all(&env, g).total, 9);

    // Act
    env.set_enabled(false);

    // Assert: 꺼진 플러그인의 구성은 목록에서 빠진다 (트리 머리와 같은 기준)
    assert_eq!(all(&env, g).total, 0);
    assert_eq!(env.api.group_series_index(g).unwrap().total, 0);
}

#[test]
fn t_struct_series_15_list_is_cached_until_a_structure_or_group_change() {
    // Arrange
    let (env, g) = mixed_env();
    let first = env.api.series_list(g).unwrap();
    let gen1 = env.api.group_series_index(g).unwrap().generation;

    // Act / Assert: 변경이 없으면 같은 목록(재정렬 없음)·같은 세대
    let again = env.api.series_list(g).unwrap();
    assert!(Arc::ptr_eq(&first, &again));
    assert_eq!(env.api.group_series_index(g).unwrap().generation, gen1);
    let _ = env.api.group_series(g, None, 3).unwrap();
    assert!(Arc::ptr_eq(&first, &env.api.series_list(g).unwrap()));

    // 구성 변경(새 시리즈) -> 새 목록·세대 변경
    series(&env, "shows", "Brand new", 1);
    let after = env.api.series_list(g).unwrap();
    assert!(!Arc::ptr_eq(&first, &after));
    let index = env.api.group_series_index(g).unwrap();
    assert_ne!(index.generation, gen1);
    assert_eq!(index.total, 10);
    assert!(i128::from(index.generation) < (1i128 << 53));
    assert!(titles(&all(&env, g)).contains(&"Brand new"));

    // 그룹 변경(폴더 연결 해제) -> 다시 계산
    let before = env.api.group_series_index(g).unwrap().generation;
    env.groups.update(g, None, Some(&[])).unwrap();
    let emptied = env.api.group_series_index(g).unwrap();
    assert_eq!(emptied.total, 0);
    assert_ne!(emptied.generation, before);
}

#[test]
fn t_struct_series_16_group_caches_do_not_mix() {
    // Arrange: 같은 구성이라도 그룹마다 목록이 다르다
    let env = SEnv::new();
    let a = env.folder("a", false);
    let b = env.folder("b", false);
    series(&env, "a", "From A", 1);
    series(&env, "b", "From B", 1);
    let ga = env.groups.create("GA", &[a]).unwrap().group_id;
    let gb = env.groups.create("GB", &[b]).unwrap().group_id;

    // Act / Assert
    assert_eq!(titles(&all(&env, ga)), ["From A"]);
    assert_eq!(titles(&all(&env, gb)), ["From B"]);
    assert_eq!(titles(&all(&env, ga)), ["From A"]);
}

#[test]
fn t_struct_series_17_enrichments_follow_the_tmdb_grant() {
    // Arrange
    let granted = SEnv::new_tmdb();
    let ungranted = SEnv::new_tmdb_ungranted();
    let mut gids = Vec::new();
    for env in [&granted, &ungranted] {
        let f = env.folder("shows", false);
        series(env, "shows", "Show", 1);
        gids.push(env.groups.create("G", &[f]).unwrap().group_id);
    }

    // Act
    let on = all(&granted, gids[0]);
    let off = all(&ungranted, gids[1]);

    // Assert: 선언 ∧ 허용일 때만 레거시 자기 보강 항목 (동의 전에는 포스터 조회를 유도하지 않는다)
    assert_eq!(
        on.items[0].enrichments,
        vec![crate::struct_dto::EnrichmentRef {
            plugin_id: PLUGIN.to_owned(),
            source: "tmdb"
        }]
    );
    assert!(off.items[0].enrichments.is_empty());
}

#[test]
fn t_struct_series_18_cover_query_uses_the_node_index_and_ordered_lookups() {
    // Arrange: 실제 마이그레이션이 적용된 DB 의 질의 계획
    let env = SEnv::new();
    env.seed();
    let sql = format!("EXPLAIN QUERY PLAN {SERIES_COVER_SQL}");

    // Act
    let plan: Vec<String> = env
        .pool
        .read(|c| {
            let mut stmt = c.prepare(&sql)?;
            let rows = stmt.query_map(
                rusqlite::params![
                    env.pr,
                    env.vr,
                    0.6f64,
                    r#"["image","video"]"#,
                    0i64,
                    "[]",
                    "[]",
                    Option::<String>::None
                ],
                |r| r.get::<_, String>(3),
            )?;
            Ok(rows.collect::<Result<Vec<_>, _>>())
        })
        .unwrap()
        .unwrap();
    let text = plan.join("\n");

    // Assert: 소속은 노드 인덱스, 수정은 노드 인덱스로 찾고 소속·자산은 PK — 전체 훑기 없음
    assert!(text.contains("idx_pstruct_members_node"), "{text}");
    assert!(text.contains("idx_pstruct_overrides_node"), "{text}");
    let full_scan = |t: &str| {
        text.lines().map(str::trim).any(|l| {
            l == format!("SCAN {t}") || l.starts_with(&format!("SCAN {t} ")) && !l.contains("USING")
        })
    };
    for table in [
        "m",
        "o",
        "o2",
        "a",
        "l",
        "plugin_struct_members",
        "plugin_struct_overrides",
        "media_assets",
        "file_locations",
    ] {
        assert!(
            !full_scan(table),
            "full scan of {table}
{text}"
        );
    }
}
