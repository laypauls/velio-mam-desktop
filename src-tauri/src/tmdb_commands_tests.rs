//! TMDB IPC 시험 (T-ipc-tmdb-01 ~ 04, 06) — 실제 SQLite·실제 `PluginRuntime`·제품과 같은 배선(`tmdb_wiring::build`), 스텁 HTTP·이미지·오프너.
//! 실제 TMDB 호출은 없다. command 함수는 `spawn_blocking` 만 더하므로 같은 본문(`TmdbApi`)을 직접 호출한다.
//!
//! 분류: Validation(DTO 계약·id·인자 검사) / Business rule(게이트 순서·동의·고정 연결·open_page URL 조립) / External(오프라인·401·5xx → 코드) /
//! Concurrency 없음(워커는 스레드 없이 `tick`). 게이트 ON(동의·키·허용)에서 실제 경로를 실행한다.

use serde_json::{Value, json};

use mam_core::tmdb::trim::Candidate;
use mam_core::tmdb::{
    ConfigKind, GateBlock, KeyState, MetaState, Network, NodeDetail, NodeMeta, ServiceError,
    TmdbError, UnavailableKind,
};
use mam_db::tmdb::MediaType;

use crate::error::{CommandError, ErrorCode};
use crate::struct_test_env::{ENRICHER, PLUGIN, TV};
use crate::tmdb_api::tmdb_error;
use crate::tmdb_dto::*;
use crate::tmdb_notify::{TMDB_CHANGED_EVENT, TmdbChanged};
use crate::tmdb_test_env::{KEY, TEnv, json as resp, png, status};

fn fixture() -> Value {
    serde_json::from_str(&include_str!("plugin_ipc_fixture.json").replace("\r\n", "\n"))
        .expect("fixture parses")
}

fn ser<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap()
}

fn wire(e: &CommandError) -> (ErrorCode, String) {
    let v = ser(e);
    (e.code(), v["message"].as_str().unwrap().to_owned())
}

fn fail<T: std::fmt::Debug>(r: Result<T, CommandError>) -> (ErrorCode, String) {
    wire(&r.expect_err("expected an error"))
}

fn meta(id: i64) -> NodeMeta {
    NodeMeta::none(id)
}

// ---------------------------------------------------------------- T-ipc-tmdb-01

#[test]
fn t_ipc_tmdb_01_dtos_serialize_to_the_shared_fixture() {
    // Arrange
    let fx = fixture();
    let status_ok = TmdbStatus {
        consent: TmdbConsentInfo {
            given: true,
            at: Some(1_764_900_000_000),
        },
        key: "set",
        network: "ok",
        rate_limited_until: None,
        counts: TmdbCounts {
            linked: 1204,
            review: 37,
            unlinked: 112,
            queued: 3,
            deferred: 2,
            out_of_scope: 9,
            failed: 0,
        },
        budget_exceeded: false,
        cache: TmdbCacheInfo {
            entries: 2410,
            images: 1180,
            image_bytes: 39_845_888,
        },
    };
    let core_status = mam_core::tmdb::Status {
        consent_at: None,
        key: KeyState::InvalidFormat,
        network: Network::RateLimited,
        rate_limited_until: Some(1_764_900_060_000),
        counts: mam_core::tmdb::StatusCounts {
            failed: 4,
            ..Default::default()
        },
        budget_exceeded: true,
        cache: Default::default(),
    };
    let linked = NodeMeta {
        node_id: 11,
        state: MetaState::Linked,
        origin: Some("user"),
        media_type: Some("tv"),
        tmdb_id: Some(1399),
        title: Some("Game of Thrones".into()),
        original_title: Some("Game of Thrones".into()),
        year: Some(2011),
        poster_image_id: Some("0123456789abcdef0123456789abcdef".into()),
        pending: false,
        season: None,
    };
    let season_node = NodeMeta {
        node_id: 12,
        origin: Some("auto"),
        poster_image_id: None,
        pending: true,
        season: Some(2),
        ..linked.clone()
    };
    let detail = NodeDetail {
        meta: linked.clone(),
        overview: Some("Nine noble families fight for control.".into()),
        genres: vec!["Drama".into()],
        rating: Some(8.4),
        vote_count: Some(24_000),
        cast: vec!["Emilia Clarke".into()],
        seasons: vec![mam_core::tmdb::SeasonInfo {
            season: 1,
            name: "Season 1".into(),
            episode_count: 10,
        }],
        episodes: Some(vec![
            mam_core::tmdb::EpisodeInfo {
                episode: 1,
                name: "Winter Is Coming".into(),
                air_date: Some("2011-04-17".into()),
                local: true,
            },
            mam_core::tmdb::EpisodeInfo {
                episode: 2,
                name: "The Kingsroad".into(),
                air_date: None,
                local: false,
            },
        ]),
        stale: false,
    };
    let cand = |id, media, title: &str, year, country: Vec<String>| Candidate {
        id,
        media_type: media,
        title: title.into(),
        original_title: title.into(),
        original_language: "en".into(),
        year,
        origin_country: country,
        vote_count: 1,
        popularity: 1.0,
    };
    let found = vec![
        cand(
            1399,
            MediaType::Tv,
            "Game of Thrones",
            Some(2011),
            vec!["US".into()],
        ),
        cand(603, MediaType::Movie, "The Matrix", None, vec![]),
    ];

    // Act / Assert: 키 집합·camelCase·값이 공유 픽스처와 같다
    assert_eq!(ser(&status_ok), fx["tmdbStatus"]);
    assert_eq!(ser(&TmdbStatus::from(core_status)), fx["tmdbStatusLimited"]);
    assert_eq!(ser(&linked), fx["tmdbNodeMeta"]);
    assert_eq!(ser(&season_node), fx["tmdbNodeMetaSeason"]);
    assert_eq!(ser(&meta(13)), fx["tmdbNodeMetaNone"]);
    assert_eq!(ser(&detail), fx["tmdbNodeDetail"]);
    assert_eq!(ser(&TmdbSearchResult::from(found)), fx["tmdbSearchResult"]);
    assert_eq!(
        ser(&TmdbClearResult {
            deleted_entries: 5,
            deleted_images: 2
        }),
        fx["tmdbClearResult"]
    );
    assert_eq!(ser(&TmdbRetryResult { requeued: 3 }), fx["tmdbRetryResult"]);
    assert_eq!(
        ser(&TmdbChanged {
            plugin_id: "app.velio.tmdb-mapper".into()
        }),
        fx["tmdbChanged"]
    );
    assert_eq!(json!(TMDB_CHANGED_EVENT), fx["tmdbEventName"]);
    // 열거형 문자열 전체
    let keys = [
        KeyState::Set,
        KeyState::Empty,
        KeyState::InvalidFormat,
        KeyState::Rejected,
    ]
    .map(|k| ser(&TmdbStatus::from(status_with(k, Network::Ok)).key));
    assert_eq!(Value::Array(keys.to_vec()), fx["tmdbKeyStates"]);
    let nets = [
        Network::Ok,
        Network::Offline,
        Network::RateLimited,
        Network::Paused,
    ]
    .map(|n| ser(&TmdbStatus::from(status_with(KeyState::Set, n)).network));
    assert_eq!(Value::Array(nets.to_vec()), fx["tmdbNetworks"]);
    let checks = [
        "ok",
        "rejected",
        "missing",
        "invalidFormat",
        "offline",
        "unavailable",
    ]
    .map(|r| ser(&TmdbKeyCheck { result: r }));
    for (got, want) in checks.iter().zip(fx["tmdbKeyChecks"].as_array().unwrap()) {
        assert_eq!(got["result"], *want);
    }
    // 오류 코드 이름
    assert_eq!(
        json!([
            ser(&ErrorCode::MetaConsentRequired),
            ser(&ErrorCode::MetaConfig)
        ]),
        fx["tmdbErrorCodes"]
    );
    // 구성 트리 머리의 enrichments (보강 원천 목록 — metaSource 는 사라졌다)
    assert_eq!(
        fx["structTreeInfoTmdb"]["enrichments"],
        json!([{"pluginId": "app.velio.tmdb", "source": "tmdb"}])
    );
    assert_eq!(fx["structTreeInfo"]["enrichments"], json!([]));
    assert!(fx["structTreeInfoTmdb"].get("metaSource").is_none());
    // 요청 인자: 알 수 없는 키는 거부, 종류는 문자열
    let target: TmdbLinkTarget =
        serde_json::from_value(json!({"mediaType": "movie", "tmdbId": 603})).unwrap();
    assert_eq!((target.media_type.as_str(), target.tmdb_id), ("movie", 603));
    assert!(
        serde_json::from_value::<TmdbLinkTarget>(json!({"mediaType":"tv","tmdbId":1,"x":1}))
            .is_err()
    );
}

fn status_with(key: KeyState, network: Network) -> mam_core::tmdb::Status {
    mam_core::tmdb::Status {
        consent_at: None,
        key,
        network,
        rate_limited_until: None,
        counts: Default::default(),
        budget_exceeded: false,
        cache: Default::default(),
    }
}

#[test]
fn t_ipc_tmdb_01b_command_names_registered_with_tauri_match_the_fixture_list() {
    // Arrange: lib.rs 의 invoke_handler 목록 (소스 정적 확인 — CRLF 정규화)
    let lib = include_str!("lib.rs").replace("\r\n", "\n");
    let fx = fixture();

    // Act / Assert: 픽스처의 모든 command 가 `tmdb_commands::<이름>` 으로 등록돼 있다
    let names = fx["tmdbCommands"].as_array().unwrap();
    assert_eq!(names.len(), 11);
    for n in names {
        let name = n.as_str().unwrap();
        assert!(
            lib.contains(&format!("tmdb_commands::{name},")),
            "{name} is not registered"
        );
    }
}

// ---------------------------------------------------------------- T-ipc-tmdb-02

#[test]
fn t_ipc_tmdb_02_error_mapping_table_has_static_messages_without_query_key_or_url() {
    // Arrange
    let cases: Vec<(ServiceError, ErrorCode)> = vec![
        (
            ServiceError::Gate(GateBlock::ConsentMissing),
            ErrorCode::MetaConsentRequired,
        ),
        (
            ServiceError::Gate(GateBlock::KeyMissing),
            ErrorCode::MetaConfig,
        ),
        (
            ServiceError::Gate(GateBlock::KeyInvalidFormat),
            ErrorCode::MetaConfig,
        ),
        (
            ServiceError::Gate(GateBlock::KeyRejected),
            ErrorCode::MetaConfig,
        ),
        (
            ServiceError::Gate(GateBlock::PluginInactive),
            ErrorCode::PluginDisabled,
        ),
        (
            ServiceError::Tmdb(TmdbError::Config(ConfigKind::Rejected)),
            ErrorCode::MetaConfig,
        ),
        (
            ServiceError::Tmdb(TmdbError::Config(ConfigKind::Missing)),
            ErrorCode::MetaConfig,
        ),
        (ServiceError::Tmdb(TmdbError::NotFound), ErrorCode::NotFound),
        (
            ServiceError::Tmdb(TmdbError::Unavailable(UnavailableKind::Offline)),
            ErrorCode::Offline,
        ),
        (
            ServiceError::Tmdb(TmdbError::Unavailable(UnavailableKind::Timeout)),
            ErrorCode::ProviderError,
        ),
        (
            ServiceError::Tmdb(TmdbError::Unavailable(UnavailableKind::RateLimited {
                retry_after: std::time::Duration::from_secs(5),
            })),
            ErrorCode::ProviderError,
        ),
        (
            ServiceError::Tmdb(TmdbError::Unavailable(UnavailableKind::Server(503))),
            ErrorCode::ProviderError,
        ),
        (
            ServiceError::Tmdb(TmdbError::Unavailable(UnavailableKind::InvalidResponse)),
            ErrorCode::ProviderError,
        ),
        (
            ServiceError::InvalidQuery(mam_core::tmdb::query::QueryReject::PathLike),
            ErrorCode::InvalidInput,
        ),
        (ServiceError::InvalidInput, ErrorCode::InvalidInput),
        (
            ServiceError::Db("SELECT secret FROM x WHERE key = 'SECRET-KEY'".into()),
            ErrorCode::Internal,
        ),
    ];

    for (err, code) in cases {
        // Act
        let label = format!("{err:?}");
        let (got, message) = wire(&tmdb_error(err));

        // Assert: 코드가 표와 같고, 메시지는 고정 문구 — 쿼리·키·URL·SQL 이 없다
        assert_eq!(got, code, "{label}");
        for bad in ["SECRET", "SELECT", "http", "api_key", "query=", "/3/"] {
            assert!(!message.contains(bad), "{label}: {message}");
        }
    }
    let (_, q) = wire(&tmdb_error(ServiceError::InvalidQuery(
        mam_core::tmdb::query::QueryReject::FileName,
    )));
    assert_eq!(q, "invalid input: query");
}

#[test]
fn t_ipc_tmdb_02b_responses_and_errors_never_carry_the_key_urls_or_the_query_with_the_gate_open() {
    // Arrange: 게이트 ON — 동의 + 설정 파일의 키. 모든 경로가 실제로 실행된다
    let t = TEnv::new();
    t.open_gate();
    let (node, _) = t.member("k1", "A/x.mkv");
    let secret_query = "SECRET-QUERY-WORD";
    t.http.set(
        "/3/search/multi",
        resp(200, &json!({"results": [{"media_type":"tv","id":1399,"name":secret_query,"original_name":secret_query,
            "first_air_date":"2011-04-17","origin_country":["US"],"original_language":"en","vote_count":1,"popularity":1.0}]})),
    );
    t.http
        .set("/3/configuration", resp(200, &json!({"images": {}})));
    t.http.set(
        "/3/tv/1399",
        resp(200, &json!({"id":1399,"name":"Show","original_name":"Show","first_air_date":"2011-04-17","overview":"o",
            "genres":[],"vote_average":8.0,"vote_count":10,"number_of_seasons":1,
            "seasons":[{"season_number":1,"episode_count":2,"name":"S1"}],"poster_path":"/p.jpg","credits":{"cast":[]}})),
    );
    t.fetcher.set(Ok(png()));
    let api = &t.stack.api;

    // Act
    let mut out: Vec<Value> = vec![
        ser(&api.status(PLUGIN).unwrap()),
        ser(&api.check_key(PLUGIN).unwrap()),
        ser(&api.search(PLUGIN, secret_query).unwrap()),
        ser(&api
            .set_link(
                PLUGIN,
                TV,
                node,
                Some(TmdbLinkTarget {
                    media_type: "tv".into(),
                    tmdb_id: 1399,
                }),
            )
            .unwrap()),
    ];
    t.core().tick();
    out.push(ser(&api.node_meta(PLUGIN, TV, vec![node]).unwrap()));
    out.push(ser(&api.node_detail(PLUGIN, TV, node).unwrap()));
    out.push(ser(&api.clear_cache(PLUGIN).unwrap()));
    // 키가 거부되면(401) 값으로 돌아오고, 이후 검색은 meta_config 오류다 — 둘 다 키·URL 이 없다
    t.http.set("/3/configuration", status(401));
    out.push(ser(&api.check_key(PLUGIN).unwrap()));
    let rejected = fail(api.search(PLUGIN, "another query"));
    let rejected_json = format!("{rejected:?}");

    // Assert: 응답 JSON 어디에도 키·URL·쿼리 원문이 없다
    let all = serde_json::to_string(&out).unwrap();
    for bad in [
        KEY,
        "api_key",
        "themoviedb.org",
        "image.tmdb.org",
        "http://",
        "https://",
        "settings.json",
    ] {
        assert!(!all.contains(bad), "response leaks `{bad}`: {all}");
    }
    assert!(!rejected_json.contains(KEY));
    // 검색 응답은 제목으로만 돌아온다 (쿼리 문자열이 응답 키로 새지 않는다)
    assert!(
        all.contains(secret_query),
        "a result title is data, not a leak"
    );
    assert_eq!(out[1]["result"], "ok");
    assert_eq!(out[3]["state"], "linked");
    assert_eq!(out[7]["result"], "rejected");
    assert_eq!(rejected.0, ErrorCode::MetaConfig);
}

// ---------------------------------------------------------------- T-ipc-tmdb-03

#[test]
fn t_ipc_tmdb_03_node_meta_validates_the_id_list_and_keeps_request_order_without_duplicates() {
    // Arrange
    let t = TEnv::new();
    let (n1, _) = t.member("k1", "A/1.mkv");
    let (n2, _) = t.member("k2", "A/2.mkv");
    let api = &t.stack.api;

    // Act / Assert: 501개·빈 목록·0·음수 → invalid_input (필드 이름만)
    let too_many: Vec<i64> = (1..=501).collect();
    for bad in [too_many, vec![], vec![n1, 0], vec![n1, -3]] {
        let (code, msg) = fail(api.node_meta(PLUGIN, TV, bad));
        assert_eq!(
            (code, msg.as_str()),
            (ErrorCode::InvalidInput, "invalid input: nodeIds")
        );
    }
    // 중복 제거·첫 등장 순서 유지 (없는 노드는 none)
    let got = api
        .node_meta(PLUGIN, TV, vec![n2, n1, n2, 9_999, n1])
        .unwrap();
    assert_eq!(
        got.iter().map(|m| m.node_id).collect::<Vec<_>>(),
        [n2, n1, 9_999]
    );
    // 정확히 500개는 통과
    let max: Vec<i64> = (1..=500).collect();
    assert_eq!(api.node_meta(PLUGIN, TV, max).unwrap().len(), 500);
}

// ---------------------------------------------------------------- T-ipc-tmdb-04

#[test]
fn t_ipc_tmdb_04_open_page_assembles_the_url_on_the_host_and_maps_missing_links_and_opener_failures()
 {
    // Arrange
    let t = TEnv::new();
    t.open_gate();
    let (tv, _) = t.member("k1", "A/1.mkv");
    let (movie, _) = t.member("k2", "A/2.mkv");
    let (blank, _) = t.member("k3", "A/3.mkv");
    let api = &t.stack.api;
    let target = |m: &str, id| {
        Some(TmdbLinkTarget {
            media_type: m.into(),
            tmdb_id: id,
        })
    };
    api.set_link(PLUGIN, TV, tv, target("tv", 1399)).unwrap();
    api.set_link(PLUGIN, TV, movie, target("movie", 603))
        .unwrap();
    api.set_link(PLUGIN, TV, blank, None).unwrap();

    // Act
    api.open_page(PLUGIN, TV, tv).unwrap();
    api.open_page(PLUGIN, TV, movie).unwrap();
    let unlinked = fail(api.open_page(PLUGIN, TV, blank));
    let no_row = fail(api.open_page(PLUGIN, TV, 777_777));
    t.opener
        .fail
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let broken = fail(api.open_page(PLUGIN, TV, tv));

    // Assert: 호스트가 조립한 URL 만, 연결 없음은 not_found, 오프너 실패는 open_failed (경로·URL 비노출)
    assert_eq!(
        *t.opener.urls.lock().unwrap(),
        [
            "https://www.themoviedb.org/tv/1399",
            "https://www.themoviedb.org/movie/603"
        ]
    );
    assert_eq!(unlinked.0, ErrorCode::NotFound);
    assert_eq!(no_row.0, ErrorCode::NotFound);
    assert_eq!(
        broken,
        (ErrorCode::OpenFailed, "cannot open the page".to_owned())
    );
}

// ---------------------------------------------------------------- T-ipc-tmdb-06

#[test]
fn t_ipc_tmdb_06_gates_run_in_order_id_syntax_then_declaration_then_enabled_provider() {
    // Arrange
    let t = TEnv::new();
    let (node, _) = t.member("k1", "A/1.mkv");
    let api = &t.stack.api;
    let unknown = "com.example.nobody";

    // Act / Assert 1: id 문법 → invalid_input (NUL·빈 값·너무 긴 값)
    for bad in ["", "a\0b", &"x".repeat(300)] {
        assert_eq!(fail(api.status(bad)).0, ErrorCode::InvalidInput, "{bad:?}");
        assert_eq!(
            fail(api.node_meta(bad, TV, vec![node])).0,
            ErrorCode::InvalidInput
        );
    }
    // 2: `meta.tmdb` 를 선언하지 않았거나 없는 플러그인 → not_found (모든 command 본문)
    assert_eq!(fail(api.status(unknown)).0, ErrorCode::NotFound);
    assert_eq!(fail(api.set_consent(unknown, true)).0, ErrorCode::NotFound);
    assert_eq!(fail(api.check_key(unknown)).0, ErrorCode::NotFound);
    assert_eq!(fail(api.search(unknown, "x")).0, ErrorCode::NotFound);
    assert_eq!(
        fail(api.node_meta(unknown, TV, vec![node])).0,
        ErrorCode::NotFound
    );
    assert_eq!(
        fail(api.node_detail(unknown, TV, node)).0,
        ErrorCode::NotFound
    );
    assert_eq!(
        fail(api.set_link(unknown, TV, node, None)).0,
        ErrorCode::NotFound
    );
    assert_eq!(
        fail(api.reset_link(unknown, TV, node)).0,
        ErrorCode::NotFound
    );
    assert_eq!(fail(api.clear_cache(unknown)).0, ErrorCode::NotFound);
    assert_eq!(fail(api.retry_failed(unknown)).0, ErrorCode::NotFound);
    assert_eq!(
        fail(api.open_page(unknown, TV, node)).0,
        ErrorCode::NotFound
    );
    assert_eq!(
        t.s.count("SELECT COUNT(*) FROM plugins WHERE plugin_id = 'com.example.nobody'"),
        0
    );
    // 3: 없는 구성 → not_found, 꺼진 플러그인 → plugin_disabled (상태·동의·키 확인은 꺼져 있어도 된다)
    assert_eq!(
        fail(api.node_meta(PLUGIN, "nope", vec![node])).0,
        ErrorCode::NotFound
    );
    t.s.set_enabled(false);
    assert_eq!(
        fail(api.node_meta(PLUGIN, TV, vec![node])).0,
        ErrorCode::PluginDisabled
    );
    assert_eq!(
        fail(api.node_detail(PLUGIN, TV, node)).0,
        ErrorCode::PluginDisabled
    );
    assert_eq!(
        fail(api.set_link(PLUGIN, TV, node, None)).0,
        ErrorCode::PluginDisabled
    );
    assert!(api.status(PLUGIN).is_ok());
    assert!(
        api.set_consent(PLUGIN, true).is_ok(),
        "동의는 켜기 전에 한다"
    );
    t.set_key(KEY);
    assert_eq!(
        fail(api.check_key(PLUGIN).map(|r| r.result)).0,
        ErrorCode::PluginDisabled
    );
    assert_eq!(fail(api.search(PLUGIN, "숲")).0, ErrorCode::PluginDisabled);
    assert_eq!(t.http.count(), 0, "꺼진 플러그인은 요청 0건");
}

#[test]
fn t_ipc_tmdb_06b_consent_key_check_and_search_map_each_state_to_the_documented_code() {
    // Arrange
    let t = TEnv::new();
    let api = &t.stack.api;
    t.http.set("/3/configuration", resp(200, &json!({})));

    // Act / Assert 1: 동의 전 — 키 확인·검색 모두 meta_consent_required, 요청 0건
    assert_eq!(
        fail(api.check_key(PLUGIN).map(|r| r.result)).0,
        ErrorCode::MetaConsentRequired
    );
    assert_eq!(
        fail(api.search(PLUGIN, "숲")).0,
        ErrorCode::MetaConsentRequired
    );
    // 2: 동의 후 키 없음 → check_key 는 값 `missing`, search 는 meta_config
    let granted = api.set_consent(PLUGIN, true).unwrap();
    assert_eq!(
        (granted.consent.given, granted.consent.at, granted.key),
        (true, Some(crate::tmdb_test_env::T0), "empty")
    );
    assert_eq!(api.check_key(PLUGIN).unwrap().result, "missing");
    assert_eq!(fail(api.search(PLUGIN, "숲")).0, ErrorCode::MetaConfig);
    // 3: 형식 오류 키
    t.set_key("not-a-key");
    assert_eq!(api.check_key(PLUGIN).unwrap().result, "invalidFormat");
    assert_eq!(api.status(PLUGIN).unwrap().key, "invalidFormat");
    // 4: 좋은 키 → ok (요청 1건), 거부(401) → rejected + 이후 호출 없이 rejected
    t.set_key(KEY);
    assert_eq!(api.check_key(PLUGIN).unwrap().result, "ok");
    assert_eq!(t.http.count(), 1);
    t.http.set("/3/configuration", status(401));
    assert_eq!(api.check_key(PLUGIN).unwrap().result, "rejected");
    let calls = t.http.count();
    assert_eq!(api.check_key(PLUGIN).unwrap().result, "rejected");
    assert_eq!(t.http.count(), calls, "거부 표지가 있으면 호출하지 않는다");
    assert_eq!(api.status(PLUGIN).unwrap().key, "rejected");
    // 키를 바꾸면 표지가 풀린다
    t.set_key(crate::tmdb_test_env::KEY.replace('0', "a").as_str());
    t.http.set("/3/configuration", status(503));
    assert_eq!(api.check_key(PLUGIN).unwrap().result, "unavailable");
    t.http.set(
        "/3/configuration",
        Err(mam_core::tmdb::TransportError::Offline),
    );
    assert_eq!(api.check_key(PLUGIN).unwrap().result, "offline");
    // 5: 검색 — 입력 검증(요청 0), 오프라인·5xx → 코드, 성공 → mediaType 항목
    let before = t.http.count();
    assert_eq!(
        fail(api.search(PLUGIN, "a/b")),
        (ErrorCode::InvalidInput, "invalid input: query".to_owned())
    );
    assert_eq!(fail(api.search(PLUGIN, "   ")).0, ErrorCode::InvalidInput);
    assert_eq!(t.http.count(), before);
    t.http.set(
        "/3/search/multi",
        Err(mam_core::tmdb::TransportError::Offline),
    );
    assert_eq!(fail(api.search(PLUGIN, "숲")).0, ErrorCode::Offline);
    t.http.set("/3/search/multi", status(500));
    assert_eq!(fail(api.search(PLUGIN, "숲")).0, ErrorCode::ProviderError);
    t.http.set(
        "/3/search/multi",
        resp(200, &json!({"results": [
            {"media_type":"person","id":1,"name":"배우"},
            {"media_type":"movie","id":603,"title":"매트릭스","original_title":"The Matrix","release_date":"1999-03-31","original_language":"en","vote_count":1,"popularity":1.0}
        ]})),
    );
    let found = api.search(PLUGIN, "매트릭스").unwrap();
    assert_eq!(found.items.len(), 1);
    assert_eq!(
        (
            found.items[0].tmdb_id,
            found.items[0].media_type,
            found.items[0].year
        ),
        (603, "movie", Some(1999))
    );
    // 동의 철회 → 다시 meta_consent_required
    api.set_consent(PLUGIN, false).unwrap();
    assert_eq!(
        fail(api.search(PLUGIN, "매트릭스")).0,
        ErrorCode::MetaConsentRequired
    );
}

#[test]
fn t_ipc_tmdb_06c_set_link_and_reset_link_pin_requeue_and_notify() {
    // Arrange: 게이트 ON, 노드 하나(소속 자산 1개, 끝난 구성 작업 1개)
    let t = TEnv::new();
    t.open_gate();
    let (node, asset) = t.member("k1", "A/1.mkv");
    let child = t.s.node(&["k1", "s1"]);
    t.seed_done_task(asset);
    t.http.set(
        "/3/movie/603",
        resp(200, &json!({"id":603,"title":"매트릭스","original_title":"The Matrix","release_date":"1999-03-31","overview":"o",
            "genres":[],"vote_average":8.0,"vote_count":10,"poster_path":null,"credits":{"cast":[]}})),
    );
    let api = &t.stack.api;
    let _ = t.changed_events();
    let movie = || {
        Some(TmdbLinkTarget {
            media_type: "movie".into(),
            tmdb_id: 603,
        })
    };

    // Act / Assert 1: 검증 — 종류 문자열·2단 노드·id 범위·없는 노드
    for (label, r) in [
        (
            "kind",
            api.set_link(
                PLUGIN,
                TV,
                node,
                Some(TmdbLinkTarget {
                    media_type: "person".into(),
                    tmdb_id: 1,
                }),
            ),
        ),
        ("depth", api.set_link(PLUGIN, TV, child, movie())),
        (
            "range",
            api.set_link(
                PLUGIN,
                TV,
                node,
                Some(TmdbLinkTarget {
                    media_type: "tv".into(),
                    tmdb_id: 0,
                }),
            ),
        ),
        ("missing", api.set_link(PLUGIN, TV, 888_888, None)),
        ("node 0", api.set_link(PLUGIN, TV, 0, None)),
    ] {
        assert_eq!(fail(r).0, ErrorCode::InvalidInput, "{label}");
    }
    assert!(t.changed_events().is_empty(), "실패는 알리지 않는다");

    // 2: 고정 → 즉시 메타(linked·user), 상세 요청 대기, 이벤트 1회
    let pinned = api.set_link(PLUGIN, TV, node, movie()).unwrap();
    assert_eq!(
        (
            pinned.state,
            pinned.origin,
            pinned.media_type,
            pinned.tmdb_id
        ),
        (MetaState::Linked, Some("user"), Some("movie"), Some(603))
    );
    assert!(pinned.pending && pinned.title.is_none());
    assert_eq!(t.changed_events(), [PLUGIN]);
    t.core().tick();
    assert_eq!(
        t.changed_events().first().map(String::as_str),
        Some(PLUGIN),
        "워커가 상세를 저장하면 알린다"
    );
    let done = api.node_detail(PLUGIN, TV, node).unwrap();
    assert_eq!(done.meta.title.as_deref(), Some("매트릭스"));
    assert!(!done.meta.pending);

    // 3: 해제 → 연결이 사라지고 소속 자산의 끝난 작업이 다시 대기한다
    assert_eq!(t.pending_tasks(), 0);
    let reset = api.reset_link(PLUGIN, TV, node).unwrap();
    assert_eq!(reset.state, MetaState::None);
    assert_eq!(t.pending_tasks(), 1, "requeue_assets 가 불렸다");
    assert_eq!(t.changed_events(), [PLUGIN]);

    // 4: 대기 작업이 많아 재대기가 거부돼도 해제는 유지된다
    t.s.exec("UPDATE plugin_tasks SET status = 'done', done_revision = target_revision");
    t.jobs.set_tuning(mam_plugin_runtime::jobs::JobsTuning {
        pending_cap: 0,
        ..Default::default()
    });
    api.set_link(PLUGIN, TV, node, movie()).unwrap();
    let held = api.reset_link(PLUGIN, TV, node).unwrap();
    assert_eq!(held.state, MetaState::None);
    assert_eq!(t.pending_tasks(), 0, "백프레셔 — 재대기하지 않았다");
}

#[test]
fn t_ipc_tmdb_06e_reset_link_touches_the_enrichment_task_instead_of_requeueing_assets_when_the_tree_has_an_enricher()
 {
    // Arrange: 노드 하나(소속 자산 1개, 끝난 구성 작업 1개) + 이 구성을 맡는 실제 보강 플러그인 E(켜짐·동의 후) — 노드 소유자와 E 는 다른 플러그인
    let t = TEnv::split();
    t.open_gate_of(ENRICHER);
    let (node, asset) = t.member("k1", "A/1.mkv");
    t.seed_done_task(asset);
    let api = &t.stack.api;
    api.set_link(
        PLUGIN,
        TV,
        node,
        Some(TmdbLinkTarget {
            media_type: "movie".into(),
            tmdb_id: 603,
        }),
    )
    .unwrap();

    // Act
    let reset = api.reset_link(PLUGIN, TV, node).unwrap();

    // Assert: 해제됐고, 자산 재대기는 없고, 그 노드의 보강 작업이 우선순위 10(RESET_LINK)으로 대기한다
    assert_eq!(reset.state, MetaState::None);
    assert_eq!(
        t.pending_tasks(),
        0,
        "no asset requeue for an enriched tree"
    );
    let row: (String, i64, i64) = t.s.pool.read(|c| {
        Ok(c.query_row(
            "SELECT status, priority, target_revision FROM plugin_enrich_tasks WHERE key_path = 'k1'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?)
    }).unwrap();
    assert_eq!(row, ("pending".to_owned(), 10, 1));
}

#[test]
fn t_ipc_tmdb_06d_clear_cache_retry_failed_status_counts_and_consent_revoke_keep_pinned_links() {
    // Arrange: 고정 연결 + 상세 캐시 + 포스터, 실패한 요청 1건
    let t = TEnv::new();
    t.open_gate();
    let (node, _) = t.member("k1", "A/1.mkv");
    t.http.set(
        "/3/tv/1399",
        resp(200, &json!({"id":1399,"name":"Show","original_name":"Show","first_air_date":"2011-04-17","overview":"o",
            "genres":[],"vote_average":8.0,"vote_count":10,"number_of_seasons":1,"seasons":[],"poster_path":"/p.jpg","credits":{"cast":[]}})),
    );
    t.fetcher.set(Ok(png()));
    let api = &t.stack.api;
    api.set_link(
        PLUGIN,
        TV,
        node,
        Some(TmdbLinkTarget {
            media_type: "tv".into(),
            tmdb_id: 1399,
        }),
    )
    .unwrap();
    t.core().tick();
    let poster = api.node_meta(PLUGIN, TV, vec![node]).unwrap()[0]
        .poster_image_id
        .clone();
    assert!(poster.is_some(), "linked 노드의 포스터 이미지 id");
    t.s.exec(&format!(
        "INSERT INTO tmdb_requests (plugin_ref, request_key, kind, params, state, priority, next_at, created_at, updated_at)
         VALUES ({}, 's1:multi:ko-KR:x', 'search', '{{}}', 'failed', 30, 0, 1, 1)",
        t.s.pr
    ));

    // Act / Assert: 상태 — 연결 행 1건(linked), 실패 1건, 캐시·이미지 집계
    let st = api.status(PLUGIN).unwrap();
    assert_eq!(
        (st.counts.linked, st.counts.failed, st.cache.images),
        (1, 1, 1)
    );
    assert_eq!(st.network, "ok");
    t.paused.store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(api.status(PLUGIN).unwrap().network, "paused");
    t.paused.store(false, std::sync::atomic::Ordering::SeqCst);
    // 실패 재시도
    assert_eq!(
        api.retry_failed(PLUGIN).unwrap(),
        TmdbRetryResult { requeued: 1 }
    );
    assert_eq!(
        api.retry_failed(PLUGIN).unwrap(),
        TmdbRetryResult { requeued: 0 }
    );
    // 캐시 비우기 — 연결은 유지, 이미지·캐시가 지워진다
    let cleared = api.clear_cache(PLUGIN).unwrap();
    assert_eq!((cleared.deleted_entries, cleared.deleted_images), (1, 1));
    let after = api.node_meta(PLUGIN, TV, vec![node]).unwrap();
    assert_eq!(
        (after[0].state, after[0].poster_image_id.is_none()),
        (MetaState::Linked, true)
    );
    // 철회 — 자동 연결·캐시·요청을 지우고 사용자 고정은 유지한다
    let revoked = api.set_consent(PLUGIN, false).unwrap();
    assert!(!revoked.consent.given);
    assert_eq!(
        (
            revoked.counts.linked,
            revoked.counts.failed,
            revoked.cache.entries
        ),
        (1, 0, 0)
    );
    // 사용자 고정 연결은 DB 에 남는다. 철회 뒤에는 트리의 `enrichments` 가 비어 노드 command 는 not_found (화면도 부르지 않는다)
    assert_eq!(
        t.s.count("SELECT COUNT(*) FROM tmdb_links WHERE origin = 'user'"),
        1
    );
    assert_eq!(
        fail(api.node_meta(PLUGIN, TV, vec![node])).0,
        ErrorCode::NotFound
    );
}

// ---------------------------------------------------------------- T-ipc-tmdb-07

#[test]
fn t_ipc_tmdb_07_struct_trees_report_the_legacy_self_enrichment_only_for_plugins_declaring_meta_tmdb()
 {
    // Arrange: 같은 구성 manifest 에 `meta.tmdb` 선언이 있는 환경 / 없는 환경
    let with = crate::struct_test_env::SEnv::new_tmdb();
    let without = crate::struct_test_env::SEnv::new();

    // Act
    let declared = with.api.trees("en").unwrap();
    let plain = without.api.trees("en").unwrap();

    // Assert: 두 구성(tv·movies) 모두 선언 플러그인 자신이 보강자(레거시 자기 보강), 선언 없는 플러그인은 빈 배열 — JSON 키는 enrichments
    let own = vec![crate::struct_dto::EnrichmentRef {
        plugin_id: PLUGIN.to_owned(),
        source: "tmdb",
    }];
    assert_eq!(declared.len(), 2);
    assert!(declared.iter().all(|t| t.enrichments == own));
    assert!(plain.iter().all(|t| t.enrichments.is_empty()));
    assert_eq!(
        ser(&declared[0])["enrichments"],
        json!([{"pluginId": PLUGIN, "source": "tmdb"}])
    );
    assert_eq!(ser(&plain[0])["enrichments"], json!([]));
    assert!(ser(&plain[0]).get("metaSource").is_none());
}

// ---------------------------------------------------------------- T-ipc-tmdb-07b (ADR-1: 레거시 자기 보강 = 선언 ∧ 허용)

// 분류: Business rule / Boundary(동의 전·후·철회)
#[test]
fn t_ipc_tmdb_07b_enrichments_require_declared_and_granted_and_follow_consent() {
    // Arrange: `meta.tmdb` 를 선언했지만 허용하지 않은(동의 전) 플러그인 — 설치 요청에 meta.tmdb 를 넣어도 걸러진다
    let s = crate::struct_test_env::SEnv::new_tmdb_ungranted();

    // Act / Assert: 선언만 — null (헤더·링크 버튼 없음)
    let before = s.api.trees("en").unwrap();
    assert_eq!(before.len(), 2);
    assert!(before.iter().all(|t| t.enrichments.is_empty()));
    assert_eq!(ser(&before[0])["enrichments"], json!([]));

    // 동의 → 허용 추가 → "tmdb", 철회 → 다시 null
    let t = TEnv::new();
    t.stack.api.set_consent(PLUGIN, false).unwrap();
    assert!(
        t.s.api
            .trees("en")
            .unwrap()
            .iter()
            .all(|x| x.enrichments.is_empty())
    );
    t.stack.api.set_consent(PLUGIN, true).unwrap();
    assert!(
        t.s.api
            .trees("en")
            .unwrap()
            .iter()
            .all(|x| x.enrichments.len() == 1 && x.enrichments[0].plugin_id == PLUGIN)
    );
}

// ---------------------------------------------------------------- T-ipc-tmdb-07c (ADR-1: 동의 ↔ meta.tmdb 허용 + 재처리 표지)

// 분류: Business rule(같은 트랜잭션의 허용 추가·해제) / Concurrency(이미 허용돼 있으면 표지를 다시 쓰지 않는다 — 멱등)
#[test]
fn t_ipc_tmdb_07c_consent_adds_meta_tmdb_grant_with_reprocess_marker_and_revoke_removes_it() {
    // Arrange: 허용된 상태에서 철회해 "동의 전" 상태를 만든다
    let t = TEnv::new();
    let marker = format!("SELECT COUNT(*) FROM settings WHERE key = 'plugin_reprocess:{PLUGIN}'");
    let granted = |t: &TEnv| {
        t.s.rt
            .list("en")
            .into_iter()
            .find(|p| p.id == PLUGIN)
            .unwrap()
            .granted
    };
    let allowed = |t: &TEnv| {
        t.s.rt
            .gateway()
            .grants()
            .allows(PLUGIN, mam_plugin_runtime::Permission::MetaTmdb)
    };
    t.stack.api.set_consent(PLUGIN, false).unwrap();
    assert!(!granted(&t).contains(&mam_plugin_runtime::Permission::MetaTmdb));
    assert!(!allowed(&t), "revoke closes the runtime permission too");
    // (설치가 쓴 재처리 표지는 이 시험의 대상이 아니다 — 지우고 시작)
    t.s.exec(&format!(
        "DELETE FROM settings WHERE key = 'plugin_reprocess:{PLUGIN}'"
    ));
    assert_eq!(t.s.count(&marker), 0);

    // Act: 동의
    t.stack.api.set_consent(PLUGIN, true).unwrap();

    // Assert: 허용 추가(DB·런타임·레지스트리) + 재처리 표지
    assert!(granted(&t).contains(&mam_plugin_runtime::Permission::MetaTmdb));
    assert!(allowed(&t));
    assert_eq!(t.s.count(&marker), 1);

    // Act: 표지를 지운 뒤 같은 동의를 다시 저장
    t.s.exec(&format!(
        "DELETE FROM settings WHERE key = 'plugin_reprocess:{PLUGIN}'"
    ));
    t.stack.api.set_consent(PLUGIN, true).unwrap();

    // Assert: 이미 허용돼 있으므로 표지를 다시 쓰지 않는다
    assert_eq!(t.s.count(&marker), 0);
    assert!(allowed(&t));

    // Act / Assert: 철회는 허용을 다시 뺀다
    t.stack.api.set_consent(PLUGIN, false).unwrap();
    assert!(!allowed(&t));
    assert!(!granted(&t).contains(&mam_plugin_runtime::Permission::MetaTmdb));
}
