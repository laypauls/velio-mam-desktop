//! 보강(enrichment) IPC 시험 (T-ipc-enrich-*) — 트리 머리·시리즈 카드의 `enrichments` 계산, 시리즈 그리드 shape 필터, 캐시 무효화,
//! 노드 command 의 메타 소유자(E) 선택, `tmdb://changed` 대상 알림. 실제 SQLite·실제 `PluginRuntime`(보강 플러그인 설치)·제품과 같은 배선.
//! 분류: Business rule(게이트 OFF/ON·보강 우선) / Boundary(shape 없음 폴백·보강 꺼짐) / Concurrency(캐시 세대) / Validation(없는 보강 → not_found)

use serde_json::json;

use crate::error::ErrorCode;
use crate::struct_dto::{EnrichmentRef, StructSeriesPage};
use crate::struct_test_env::{ENRICHER, MANIFEST_SHAPED, PLUGIN, SEnv, TV};
use crate::tmdb_dto::TmdbLinkTarget;
use crate::tmdb_test_env::{TEnv, json as resp};
use mam_core::tmdb::MetaState;

/// 레거시 자기 보강(`meta.tmdb` 선언) + `tv` 가 shape `series` — 같은 원천을 보강이 이미 내면 레거시 항목이 빠지는지 보는 구성
const MANIFEST_SHAPED_TMDB: &str = r#"{
  "apiVersion": 1,
  "id": "com.example.structfix",
  "version": "1.0.0",
  "engines": { "mam": ">=0.1.0" },
  "main": "main.js",
  "displayName": "plugin.name",
  "permissions": ["asset.read.metadata", "meta.tmdb"],
  "settings": "settings.json",
  "secrets": ["tmdbApiKey"],
  "contributes": {
    "providers": {
      "structure": [
        { "id": "tv", "title": "provider.tv", "assetKinds": ["image", "video"], "maxDepth": 2, "minMembers": 1, "minConfidence": 0.6, "shape": "series" },
        { "id": "movies", "title": "provider.movies", "assetKinds": ["video"], "maxDepth": 1, "minMembers": 2, "minConfidence": 0.6 }
      ]
    }
  }
}"#;

fn enr(plugin: &str) -> EnrichmentRef {
    EnrichmentRef {
        plugin_id: plugin.to_owned(),
        source: "tmdb",
    }
}

fn of_provider(env: &SEnv, provider: &str) -> Vec<EnrichmentRef> {
    env.api
        .trees("en")
        .unwrap()
        .into_iter()
        .find(|t| t.provider_id == provider)
        .unwrap_or_else(|| panic!("tree {provider}"))
        .enrichments
}

/// 지정 구성의 1단 노드 `title` 아래에 자산 `n` 개
fn series_in(env: &SEnv, vr: i64, folder_dir: &str, title: &str, n: usize) {
    let node = env.node_in(vr, &[title]);
    let tag = env.count("SELECT count(*) FROM media_assets");
    for i in 0..n {
        let a = env.asset_of(&format!("{folder_dir}/s{tag}/e{i}.mkv"), "video");
        env.member_in(vr, a, Some(node), &format!("{i:03}"), 1.0);
    }
}

fn page(env: &SEnv, group: i64) -> StructSeriesPage {
    env.api.group_series(group, None, 200).unwrap()
}

fn titles(p: &StructSeriesPage) -> Vec<&str> {
    p.items.iter().map(|i| i.title.as_str()).collect()
}

// ---------------------------------------------------------------- T-ipc-enrich-02 (게이트 OFF/ON)

#[test]
fn t_ipc_enrich_02_enrichments_are_empty_before_consent_and_present_after_for_shape_matching_trees_only()
 {
    // Arrange: 보강 플러그인 설치(켜짐) — 아직 동의(meta.tmdb 허용) 없음
    let env = SEnv::new_with(MANIFEST_SHAPED);
    env.install_enricher(ENRICHER);

    // Act / Assert 1: 게이트 OFF — 두 구성 모두 빈 배열
    assert!(of_provider(&env, TV).is_empty());
    assert!(of_provider(&env, "movies").is_empty());

    // 2: 게이트 ON — shape 가 같은 `tv` 만 보강 플러그인을 단다 (shape 없는 movies 는 대상이 아니다)
    env.grant_meta_tmdb(ENRICHER);
    assert_eq!(of_provider(&env, TV), vec![enr(ENRICHER)]);
    assert!(of_provider(&env, "movies").is_empty());
    let json = serde_json::to_value(&env.api.trees("en").unwrap()[1]).unwrap();
    assert!(json.get("metaSource").is_none());
    assert!(json["enrichments"].is_array());

    // 3: 보강 플러그인을 끄면 다시 빈 배열
    env.rt.set_enabled(ENRICHER, false, "en").unwrap();
    assert!(of_provider(&env, TV).is_empty());
}

// ---------------------------------------------------------------- T-ipc-enrich-03 (레거시 자기 보강 · 보강 우선)

#[test]
fn t_ipc_enrich_03_legacy_self_enrichment_is_listed_and_an_enrichment_for_the_same_source_replaces_it()
 {
    // Arrange: 구성 플러그인이 `meta.tmdb` 를 직접 선언·허용(레거시) + 같은 shape 의 보강 플러그인
    let env = SEnv::build(
        MANIFEST_SHAPED_TMDB,
        &["asset.read.metadata", "meta.tmdb"],
        true,
    );

    // Act / Assert 1: 보강 플러그인이 없으면 레거시 자기 보강 항목 (movies 도 선언 플러그인이라 자기 자신)
    assert_eq!(of_provider(&env, TV), vec![enr(PLUGIN)]);
    assert_eq!(of_provider(&env, "movies"), vec![enr(PLUGIN)]);

    // 2: 켜진·동의된 보강 플러그인이 생기면 `tv` 는 보강이 이긴다 (같은 원천의 레거시 항목은 뺀다). shape 없는 movies 는 레거시 그대로
    env.install_enricher(ENRICHER);
    env.grant_meta_tmdb(ENRICHER);
    assert_eq!(of_provider(&env, TV), vec![enr(ENRICHER)]);
    assert_eq!(of_provider(&env, "movies"), vec![enr(PLUGIN)]);

    // 3: 보강이 꺼지면 레거시 항목으로 돌아간다
    env.rt.set_enabled(ENRICHER, false, "en").unwrap();
    assert_eq!(of_provider(&env, TV), vec![enr(PLUGIN)]);
}

// ---------------------------------------------------------------- T-ipc-enrich-04 (시리즈 그리드 shape 필터)

#[test]
fn t_ipc_enrich_04_series_grid_keeps_series_shaped_trees_only_and_falls_back_to_all_trees_when_none_has_the_shape()
 {
    // Arrange: tv(shape series)·movies(shape 없음)에 각각 시리즈 1개
    let env = SEnv::new_with(MANIFEST_SHAPED);
    let shows = env.folder("shows", false);
    series_in(&env, env.vr, "shows", "Show", 1);
    series_in(&env, env.vm, "shows", "Film", 2);
    let g = env.groups.create("G", &[shows]).unwrap().group_id;

    // Act / Assert 1: shape 가 series 인 트리만 합친다 — movies 의 카드는 빠진다
    assert_eq!(titles(&page(&env, g)), ["Show"]);

    // Arrange 2: shape 를 선언한 구성이 하나도 없는 환경 (기본 manifest)
    let plain = SEnv::new();
    let shows = plain.folder("shows", false);
    series_in(&plain, plain.vr, "shows", "Show", 1);
    series_in(&plain, plain.vm, "shows", "Film", 2);
    let g2 = plain.groups.create("G", &[shows]).unwrap().group_id;

    // Act / Assert 2: 폴백 — 전부 합친다 (지금 동작)
    assert_eq!(titles(&page(&plain, g2)), ["Film", "Show"]);
}

// ---------------------------------------------------------------- T-ipc-enrich-05 (캐시 지문)

#[test]
fn t_ipc_enrich_05_series_cache_is_invalidated_when_the_enrichment_is_disabled_enabled_or_consent_changes()
 {
    // Arrange: 보강 플러그인(동의 전) + 시리즈 1개
    let env = SEnv::new_with(MANIFEST_SHAPED);
    env.install_enricher(ENRICHER);
    let shows = env.folder("shows", false);
    series_in(&env, env.vr, "shows", "Show", 1);
    let g = env.groups.create("G", &[shows]).unwrap().group_id;
    let generation = || env.api.group_series_index(g).unwrap().generation;
    let first = (generation(), page(&env, g).items[0].enrichments.clone());
    assert!(first.1.is_empty());
    assert_eq!(generation(), first.0, "같은 상태에서는 캐시된 목록 그대로");

    // Act / Assert 1: 동의 → 카드에 보강이 붙고 세대가 바뀐다 (캐시된 빈 enrichments 를 재사용하지 않는다)
    env.grant_meta_tmdb(ENRICHER);
    let consented = (generation(), page(&env, g).items[0].enrichments.clone());
    assert_eq!(consented.1, vec![enr(ENRICHER)]);
    assert_ne!(consented.0, first.0);

    // 2: 보강 끄기 → 다시 비고 세대가 바뀐다
    env.rt.set_enabled(ENRICHER, false, "en").unwrap();
    let off = (generation(), page(&env, g).items[0].enrichments.clone());
    assert!(off.1.is_empty());
    assert_ne!(off.0, consented.0);

    // 3: 다시 켜기 → 보강이 돌아오고 세대는 동의 직후와 같다 (같은 지문 = 같은 세대)
    env.rt.set_enabled(ENRICHER, true, "en").unwrap();
    let on = (generation(), page(&env, g).items[0].enrichments.clone());
    assert_eq!(on, consented);
}

// ---------------------------------------------------------------- T-ipc-enrich-06 (노드 command: 보강 없음 → not_found)

#[test]
fn t_ipc_enrich_06_node_commands_without_an_enrichment_for_the_tree_are_not_found_and_send_nothing()
{
    // Arrange: 노드 소유자 ≠ E, E 는 켜져 있지만 동의가 없다 (enrichments 가 비어 있다)
    let t = TEnv::split();
    let (node, _) = t.member("k1", "A/1.mkv");
    let api = &t.stack.api;

    // Act / Assert 1: 모든 노드 command 가 not_found
    assert_eq!(
        api.node_meta(PLUGIN, TV, vec![node]).unwrap_err().code(),
        ErrorCode::NotFound
    );
    assert_eq!(
        api.node_detail(PLUGIN, TV, node).unwrap_err().code(),
        ErrorCode::NotFound
    );
    assert_eq!(
        api.set_link(PLUGIN, TV, node, None).unwrap_err().code(),
        ErrorCode::NotFound
    );
    assert_eq!(
        api.reset_link(PLUGIN, TV, node).unwrap_err().code(),
        ErrorCode::NotFound
    );
    assert_eq!(
        api.open_page(PLUGIN, TV, node).unwrap_err().code(),
        ErrorCode::NotFound
    );
    assert_eq!(t.http.count(), 0);
    assert_eq!(t.s.count("SELECT COUNT(*) FROM tmdb_links"), 0);

    // 2: shape 가 없는 구성(movies) 은 동의 후에도 대상이 아니다
    t.open_gate_of(ENRICHER);
    assert_eq!(
        api.node_meta(PLUGIN, "movies", vec![node])
            .unwrap_err()
            .code(),
        ErrorCode::NotFound
    );
    assert!(
        api.node_meta(PLUGIN, TV, vec![node]).is_ok(),
        "shape 가 같은 구성은 열린다"
    );

    // 3: 동의를 철회하면 다시 not_found
    api.set_consent(ENRICHER, false).unwrap();
    assert_eq!(
        api.node_meta(PLUGIN, TV, vec![node]).unwrap_err().code(),
        ErrorCode::NotFound
    );
}

// ---------------------------------------------------------------- T-ipc-enrich-07 (연결은 노드 소유자, 캐시는 E)

#[test]
fn t_ipc_enrich_07_node_commands_store_the_link_under_the_node_owner_and_the_cache_under_the_enricher()
 {
    // Arrange: 게이트 ON(E 의 동의·키), 노드 1개
    let t = TEnv::split();
    t.open_gate_of(ENRICHER);
    let (node, _) = t.member("k1", "A/1.mkv");
    t.http.set(
        "/3/movie/603",
        resp(200, &json!({"id":603,"title":"매트릭스","original_title":"The Matrix","release_date":"1999-03-31","overview":"o",
            "genres":[],"vote_average":8.0,"vote_count":10,"poster_path":null,"credits":{"cast":[]}})),
    );
    let api = &t.stack.api;
    let _ = t.changed_events();

    // Act: 고정 → 워커가 상세를 받는다
    let pinned = api
        .set_link(
            PLUGIN,
            TV,
            node,
            Some(TmdbLinkTarget {
                media_type: "movie".into(),
                tmdb_id: 603,
            }),
        )
        .unwrap();
    t.core().tick();

    // Assert 1: 연결 행은 노드 소유자(PLUGIN), 캐시·요청은 E — 서로 다른 plugin_ref
    assert_eq!(pinned.state, MetaState::Linked);
    let owner_ref = t.s.pr;
    let e_ref = t.s.count(&format!(
        "SELECT plugin_ref FROM plugins WHERE plugin_id = '{ENRICHER}'"
    ));
    assert_ne!(owner_ref, e_ref);
    assert_eq!(
        t.s.count(&format!(
            "SELECT COUNT(*) FROM tmdb_links WHERE plugin_ref = {owner_ref}"
        )),
        1
    );
    assert_eq!(
        t.s.count(&format!(
            "SELECT COUNT(*) FROM tmdb_links WHERE plugin_ref = {e_ref}"
        )),
        0
    );
    assert!(
        t.s.count(&format!(
            "SELECT COUNT(*) FROM tmdb_cache WHERE plugin_ref = {e_ref}"
        )) >= 1
    );
    assert_eq!(
        t.s.count(&format!(
            "SELECT COUNT(*) FROM tmdb_cache WHERE plugin_ref = {owner_ref}"
        )),
        0
    );

    // 2: 화면은 소유자의 연결 + E 의 캐시를 합쳐 읽는다 (제목은 E 의 캐시에서)
    let detail = api.node_detail(PLUGIN, TV, node).unwrap();
    assert_eq!(detail.meta.title.as_deref(), Some("매트릭스"));
    assert!(!detail.meta.pending);

    // 3: 플러그인 단위 status 는 E 의 id — 연결 수는 E 의 대상 트리 합계
    assert_eq!(api.status(ENRICHER).unwrap().counts.linked, 1);

    // 4: open_page 도 같은 경로 (연결은 소유자 키, 대상 URL 은 호스트가 조립)
    api.open_page(PLUGIN, TV, node).unwrap();
    assert_eq!(
        t.opener.urls.lock().unwrap().as_slice(),
        ["https://www.themoviedb.org/movie/603"]
    );
}

// ---------------------------------------------------------------- T-ipc-enrich-08 (tmdb://changed 대상 알림)

#[test]
fn t_ipc_enrich_08_tmdb_changed_is_sent_for_the_enricher_and_each_target_structure_plugin_once() {
    // Arrange
    let t = TEnv::split();
    t.open_gate_of(ENRICHER);
    let (node, _) = t.member("k1", "A/1.mkv");
    let _ = t.changed_events();
    let api = &t.stack.api;

    // Act: 노드 command 의 변경 알림 / 플러그인 단위 command(캐시 비우기)의 알림
    api.set_link(PLUGIN, TV, node, None).unwrap();
    let after_link = t.changed_events();
    api.clear_cache(ENRICHER).unwrap();
    let after_clear = t.changed_events();

    // Assert: E 와 대상 구성 플러그인 각각 정확히 1번 (같은 페이로드 모양), 둘 다 E 먼저
    assert_eq!(after_link, [ENRICHER, PLUGIN]);
    assert_eq!(after_clear, [ENRICHER, PLUGIN]);
}

#[test]
fn t_ipc_enrich_09_legacy_notification_goes_to_the_plugin_once() {
    // Arrange: 레거시 — E 가 곧 구성 플러그인
    let t = TEnv::new();
    t.open_gate();
    let (node, _) = t.member("k1", "A/1.mkv");
    let _ = t.changed_events();

    // Act
    t.stack.api.set_link(PLUGIN, TV, node, None).unwrap();

    // Assert: 자기 자신에게 중복 알림 없음
    assert_eq!(t.changed_events(), [PLUGIN]);
}
