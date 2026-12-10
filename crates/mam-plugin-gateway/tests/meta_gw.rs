//! `meta.search`·`meta.details` (T-tmdb-gw-01 ~ 07) — 실제 SQLite(V38 포함), 게이트 ON/OFF 둘 다 검증한다. TMDB 스텁은 호출 수만 센다(항상 0 이어야 함).
//!
//! 분류: Validation(권한·params·쿼리 가드) / Happy(히트 형태) / Business rule(미스 기록·게이트·키 정규화) / Time(stale·만료) / External(서비스 없음)

use crate::common::*;
use crate::meta_support::*;
use mam_db::tmdb::MediaType;
use mam_plugin_gateway::ALLOWED_MESSAGES;
use mam_plugin_manifest::Permission as Perm;
use serde_json::{Value, json};

struct S {
    m: MetaFx,
    plugin: mam_plugin_manifest::PluginId,
    asset: i64,
}

fn setup() -> S {
    let m = MetaFx::new();
    let plugin = m.plugin();
    m.open_gate();
    m.fx.add_folder("Shows");
    let asset = m.fx.add_asset("video", "Shows/The Forest/E01.mkv");
    S { m, plugin, asset }
}

impl S {
    fn search(&self, params: Value) -> Result<Value, mam_plugin_host::HostError> {
        self.m
            .fx
            .call(&self.plugin, &[self.asset], "meta.search", params)
    }

    fn details(&self, params: Value) -> Result<Value, mam_plugin_host::HostError> {
        self.m
            .fx
            .call(&self.plugin, &[self.asset], "meta.details", params)
    }

    fn q(&self, query: &str) -> Value {
        json!({"assetId": self.asset, "query": query})
    }
}

fn err(r: Result<Value, mam_plugin_host::HostError>) -> (String, String) {
    let e = r.expect_err("expected an error");
    (e.code, e.message)
}

#[test]
fn t_tmdb_gw_01_both_methods_require_meta_tmdb() {
    // Arrange — 허용(granted)에서 빠짐 / manifest 에서 빠짐 / 비활성. 게이트(동의·키)는 ON
    let m = MetaFx::new();
    m.open_gate();
    m.fx.add_folder("Shows");
    let asset = m.fx.add_asset("video", "Shows/The Forest/E01.mkv");
    let without: Vec<Perm> = ALL_PERMS
        .into_iter()
        .filter(|p| *p != Perm::MetaTmdb)
        .collect();
    let cases = [
        m.fx.plugin(P, &ALL_PERMS, Some(&granted_json(&without)), Some("true")),
        m.fx.plugin(P, &without, Some(&granted_json(&ALL_PERMS)), Some("true")),
        m.fx.plugin(
            P,
            &ALL_PERMS,
            Some(&granted_json(&ALL_PERMS)),
            Some("false"),
        ),
    ];
    for plugin in cases {
        for (method, params) in [
            ("meta.search", json!({"assetId": asset, "query": "forest"})),
            (
                "meta.details",
                json!({"assetId": asset, "type": "tv", "id": 1}),
            ),
        ] {
            // Act
            let (code, msg) = err(m.fx.call(&plugin, &[asset], method, params));

            // Assert
            assert_eq!(code, "permission_denied", "{method}");
            assert_eq!(msg, "permission denied: meta.tmdb", "{method}");
        }
    }
    assert!(
        m.svc.miss().is_empty(),
        "denied calls must not record a miss"
    );
    assert_eq!(m.calls(), 0);
}

#[test]
fn t_tmdb_gw_02_params_scope_query_and_language_are_validated_before_any_record() {
    // Arrange
    let s = setup();
    let long = "a".repeat(101);
    let bad_params = [
        // E3: `type` 은 meta.search 의 인자가 아니다 (multi 하나라 종류를 고르지 않는다)
        json!({"assetId": s.asset, "query": "forest", "type": "tv"}),
        json!({"assetId": s.asset, "query": "forest", "year": 2020}),
        json!({"assetId": s.asset, "query": "forest", "pluginId": "x"}),
        json!({"assetId": s.asset}),
        json!({"query": "forest"}),
        json!({"assetId": s.asset, "query": 5}),
        json!({"assetId": s.asset, "query": "forest", "language": 7}),
        json!("forest"),
        Value::Null,
    ];
    for p in bad_params {
        // Act / Assert
        assert_eq!(
            err(s.search(p.clone())),
            ("bad_request".into(), "invalid params".into()),
            "{p}"
        );
    }
    assert_eq!(
        err(s.search(json!({"assetId": 0, "query": "forest"}))),
        ("bad_request".into(), "invalid asset id".into())
    );
    // 범위 밖 자산 — 없는 자산과 같은 not_found
    let outside = s.m.fx.add_asset("video", "Shows/Other/E01.mkv");
    assert_eq!(
        err(s.search(json!({"assetId": outside, "query": "forest"}))),
        ("not_found".into(), "asset not found".into())
    );
    assert_eq!(
        err(s.details(json!({"assetId": outside, "type": "tv", "id": 5}))),
        ("not_found".into(), "asset not found".into())
    );
    // 쿼리 가드
    for q in [
        "",
        "   ",
        "a/b",
        "a\\b",
        "C:x",
        "\\\\srv\\share",
        "show.mkv",
        "SHOW.MP4",
        "bell\u{7}char",
        long.as_str(),
    ] {
        assert_eq!(
            err(s.search(s.q(q))),
            ("bad_request".into(), "invalid query".into()),
            "{q:?}"
        );
    }
    // 언어는 허용 목록만 (대소문자 구분)
    for l in ["xx-XX", "ko", "ko-kr", ""] {
        assert_eq!(
            err(s.search(json!({"assetId": s.asset, "query": "forest", "language": l}))),
            ("bad_request".into(), "invalid language".into()),
            "{l:?}"
        );
    }
    // details 의 params
    for p in [
        json!({"assetId": s.asset, "id": 1}),
        json!({"assetId": s.asset, "type": "person", "id": 1}),
        json!({"assetId": s.asset, "type": "tv", "id": 0}),
        json!({"assetId": s.asset, "type": "tv", "id": 2_147_483_648_i64}),
        json!({"assetId": s.asset, "type": "tv", "id": 1.5}),
        json!({"assetId": s.asset, "type": "tv", "id": "1"}),
        json!({"assetId": s.asset, "type": "tv", "id": 1, "extra": 1}),
    ] {
        assert_eq!(
            err(s.details(p.clone())),
            ("bad_request".into(), "invalid params".into()),
            "{p}"
        );
    }

    // Assert — 어떤 것도 기록·전송되지 않았다
    assert!(s.m.svc.miss().is_empty());
    assert_eq!(s.m.calls(), 0);
}

#[test]
fn t_tmdb_gw_03_hit_shape_has_no_poster_or_overview() {
    // Arrange
    let s = setup();
    s.m.seed_search(
        "ko-KR",
        "the forest",
        vec![
            candidate(11, MediaType::Tv, "The Forest"),
            candidate(22, MediaType::Movie, "The Forest"),
        ],
        T0,
    );
    s.m.seed_search("en-US", "the forest", vec![], T0);

    // Act — 대소문자·공백·전각 문자가 달라도 정규화되어 같은 키
    let r = s.search(s.q("  THE   Forest ")).expect("hit");
    let fullwidth = s.search(s.q("ＴＨＥ ｆｏｒｅｓｔ")).expect("nfkc hit");
    let en = s
        .search(json!({"assetId": s.asset, "query": "The Forest", "language": "en-US"}))
        .expect("en hit");

    // Assert
    assert_eq!(r, fullwidth);
    assert_eq!(r["status"], "hit");
    assert_eq!(r["stale"], false);
    assert_eq!(r["language"], "ko-KR");
    let first = &r["results"][0];
    let mut keys: Vec<&str> = first
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "id",
            "originCountry",
            "originalLanguage",
            "originalTitle",
            "popularity",
            "title",
            "type",
            "voteCount",
            "year"
        ]
    );
    assert_eq!(first["type"], "tv");
    assert_eq!(r["results"][1]["type"], "movie");
    assert_eq!(en["language"], "en-US");
    assert_eq!(en["results"], json!([]));
    assert!(!r.to_string().contains("overview") && !r.to_string().contains("poster"));
    assert!(s.m.svc.miss().is_empty(), "a fresh hit records nothing");
    assert_eq!(s.m.calls(), 0);
}

#[test]
fn t_tmdb_gw_03b_stale_hit_queues_refresh_and_expired_is_a_miss() {
    // Arrange — 8일 전(새로 받을 때 지남, 값은 유효) / 181일 전(만료)
    let s = setup();
    s.m.seed_search(
        "ko-KR",
        "old show",
        vec![candidate(1, MediaType::Tv, "Old")],
        T0 - 8 * DAY,
    );
    s.m.seed_search(
        "ko-KR",
        "ancient",
        vec![candidate(2, MediaType::Tv, "Ancient")],
        T0 - 181 * DAY,
    );

    // Act
    let stale = s.search(s.q("old show")).expect("stale is still a hit");
    let expired = s.search(s.q("ancient"));

    // Assert
    assert_eq!(stale["stale"], true);
    assert_eq!(stale["results"][0]["id"], 1);
    assert_eq!(
        err(expired),
        ("unavailable".into(), "metadata is not cached yet".into())
    );
    let mut entries = s.m.svc.miss().drain();
    entries.sort_by(|a, b| a.key.cmp(&b.key));
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].key, "s1:multi:ko-KR:ancient");
    assert_eq!(entries[1].key, "s1:multi:ko-KR:old show");
    // 새로 받기 요청은 출처 표지 `o:"r"`, 우선순위 90 — 재처리하지 않는다
    assert!(entries[1].params.contains(r#""o":"r""#));
    assert_eq!(entries[1].priority, 90);
    assert!(!entries[0].params.contains(r#""o""#));
}

#[test]
fn t_tmdb_gw_04_miss_records_in_memory_only_and_never_writes_the_db() {
    // Arrange
    let s = setup();
    let before = s.m.write_footprint();

    // Act
    let r = s.search(s.q("Nothing Cached"));

    // Assert — 게이트 ON: 캐시 미스 문구, 버퍼 1건, DB 쓰기 흔적 없음
    assert_eq!(
        err(r),
        ("unavailable".into(), "metadata is not cached yet".into())
    );
    assert_eq!(s.m.svc.miss().len(), 1);
    assert_eq!(s.m.write_footprint(), before);
    assert_eq!(s.m.calls(), 0);
    let e = &s.m.svc.miss().drain()[0];
    assert_eq!(e.key, "s1:multi:ko-KR:nothing cached");
    assert_eq!(e.assets, vec![s.asset]);
}

#[test]
fn t_tmdb_gw_04b_closed_gate_answers_disabled_but_still_records_locally() {
    // Arrange — 동의 없음 / 키 없음 / 키 형식 오류 / 키 거부 표지
    let s = setup();
    type Close<'a> = Box<dyn Fn() + 'a>;
    let cases: [(&str, Close<'_>); 4] = [
        (
            "consent off",
            Box::new(|| {
                s.m.svc.set_consent(P, false).unwrap();
            }),
        ),
        ("key missing", Box::new(|| s.m.keys.set(P, None))),
        (
            "key format",
            Box::new(|| s.m.keys.set(P, Some("not-a-key"))),
        ),
        (
            "key rejected",
            Box::new(|| {
                s.m.keys.set(P, Some(KEY));
                s.m.svc.set_consent(P, true).unwrap();
                let auth = mam_core::tmdb::Auth::parse(KEY).unwrap();
                s.m.svc.gate().mark_rejected(P, &auth);
            }),
        ),
    ];
    for (i, (name, close)) in cases.iter().enumerate() {
        s.m.open_gate();
        s.m.svc.miss().drain();
        close();

        // Act
        let q = format!("closed gate {i}");
        let r = s.search(s.q(&q));

        // Assert
        assert_eq!(
            err(r),
            ("unavailable".into(), "metadata lookup is disabled".into()),
            "{name}"
        );
        assert_eq!(
            s.m.svc.miss().len(),
            1,
            "{name}: recorded locally for when the gate opens"
        );
        assert_eq!(s.m.calls(), 0, "{name}");
    }
}

#[test]
fn t_tmdb_gw_04c_without_a_meta_service_lookup_is_disabled() {
    // Arrange — `with_meta` 를 부르지 않은 게이트웨이 (시험·구성 안 됨)
    let fx = Fx::new();
    let plugin = fx.full_plugin(P);
    fx.add_folder("Shows");
    let asset = fx.add_asset("video", "Shows/The Forest/E01.mkv");

    // Act
    let r = fx.call(
        &plugin,
        &[asset],
        "meta.search",
        json!({"assetId": asset, "query": "forest"}),
    );
    let d = fx.call(
        &plugin,
        &[asset],
        "meta.details",
        json!({"assetId": asset, "type": "movie", "id": 3}),
    );

    // Assert
    assert_eq!(
        err(r),
        ("unavailable".into(), "metadata lookup is disabled".into())
    );
    assert_eq!(err(d).1, "metadata lookup is disabled");
}

#[test]
fn t_tmdb_gw_05_messages_are_in_the_allowed_table_and_never_echo_query_or_key() {
    // Arrange — 쿼리·키가 오류·로그에 새는지 본다
    let s = setup();
    s.m.seed_not_found("d1:tv:77:ko-KR", "tv", T0);
    let secret_q = "SecretQuery Zebra";
    let calls: Vec<Result<Value, mam_plugin_host::HostError>> = vec![
        s.search(s.q(secret_q)),
        s.search(s.q("SecretQuery/Zebra")),
        s.search(json!({"assetId": s.asset, "query": secret_q, "language": "zz-ZZ"})),
        s.search(json!({"assetId": s.asset, "query": secret_q, "type": "tv"})),
        s.details(json!({"assetId": s.asset, "type": "tv", "id": 77})),
        s.details(json!({"assetId": s.asset, "type": "movie", "id": 9})),
        s.details(json!({"assetId": s.asset, "type": "tv", "id": 0})),
    ];
    s.m.keys.set(P, None);
    let closed = s.search(s.q(secret_q));

    // Act / Assert
    for r in calls.into_iter().chain([closed]) {
        let e = r.expect_err("all are errors");
        assert!(
            ALLOWED_MESSAGES.contains(&e.message.as_str()),
            "message outside the table: {}",
            e.message
        );
        for secret in [secret_q, "Zebra", KEY, "api_key"] {
            assert!(!e.message.contains(secret) && !e.code.contains(secret));
        }
    }
    for (_, _, line) in s.m.fx.sink.lines() {
        assert!(!line.contains("Zebra") && !line.contains(KEY));
    }
}

#[test]
fn t_tmdb_gw_06_search_key_is_multi_and_equivalent_queries_collapse_to_one_request() {
    // Arrange — 같은 질의를 다른 모양으로, 서로 다른 자산에서
    let s = setup();
    let a2 = s.m.fx.add_asset("video", "Shows/The Forest/E02.mkv");
    let q = |a: i64, text: &str| json!({"assetId": a, "query": text});

    // Act
    for (a, text) in [
        (s.asset, "The Forest"),
        (a2, "  the   FOREST "),
        (s.asset, "ｔｈｅ ｆｏｒｅｓｔ"),
    ] {
        let _ =
            s.m.fx
                .call(&s.plugin, &[s.asset, a2], "meta.search", q(a, text));
    }

    // Assert — 키 `s1:multi:{lang}:{norm}` 1건, 대기 자산 2개, params 에 자산·경로·연도 없음
    let entries = s.m.svc.miss().drain();
    assert_eq!(entries.len(), 1);
    let e = &entries[0];
    assert_eq!(e.key, "s1:multi:ko-KR:the forest");
    let mut assets = e.assets.clone();
    assets.sort_unstable();
    assert_eq!(assets, vec![s.asset, a2]);
    let p: Value = serde_json::from_str(&e.params).unwrap();
    let mut pk: Vec<&str> = p.as_object().unwrap().keys().map(String::as_str).collect();
    pk.sort_unstable();
    assert_eq!(
        pk,
        ["l", "q"],
        "only the normalized query and language are carried"
    );
    assert!(!e.params.contains("Shows") && !e.params.contains("mkv"));
    // 언어가 다르면 다른 키
    let _ = s.search(json!({"assetId": s.asset, "query": "The Forest", "language": "ja-JP"}));
    assert_eq!(s.m.svc.miss().drain()[0].key, "s1:multi:ja-JP:the forest");
}

#[test]
fn t_tmdb_gw_07_details_key_keeps_the_type_namespace() {
    // Arrange — 같은 id 1399 가 tv 와 movie 에서 다른 작품이다
    let s = setup();
    s.m.seed_detail(&detail(1399, MediaType::Tv, "Show 1399"), "ko-KR", T0);

    // Act
    let tv = s
        .details(json!({"assetId": s.asset, "type": "tv", "id": 1399}))
        .expect("tv hit");
    let movie = s.details(json!({"assetId": s.asset, "type": "movie", "id": 1399}));

    // Assert — tv 는 히트, movie 는 별개 키라 미스(요청 kind movie)
    assert_eq!(tv["status"], "hit");
    assert_eq!(tv["item"]["type"], "tv");
    assert_eq!(tv["item"]["title"], "Show 1399");
    assert_eq!(
        tv["item"]["seasons"],
        json!([{"season": 1, "episodeCount": 10}, {"season": 2, "episodeCount": 8}])
    );
    let text = tv.to_string();
    assert!(!text.contains("SECRET") && !text.contains("posterPath") && !text.contains("abc123"));
    assert_eq!(
        err(movie),
        ("unavailable".into(), "metadata is not cached yet".into())
    );
    let entries = s.m.svc.miss().drain();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].key, "d1:movie:1399:ko-KR");
    assert_eq!(entries[0].kind, mam_db::tmdb::requests::ReqKind::Movie);
}

#[test]
fn t_tmdb_gw_07b_details_not_found_movie_shape_and_language() {
    // Arrange
    let s = setup();
    s.m.seed_not_found("d1:tv:404:ko-KR", "tv", T0);
    s.m.seed_detail(&detail(7, MediaType::Movie, "Solo"), "en-US", T0);

    // Act
    let nf = s.details(json!({"assetId": s.asset, "type": "tv", "id": 404}));
    let movie = s
        .details(json!({"assetId": s.asset, "type": "movie", "id": 7, "language": "en-US"}))
        .expect("movie hit");

    // Assert — 404 는 not_found(재요청 없음), 영화에는 seasons 가 없다
    assert_eq!(err(nf), ("not_found".into(), "metadata not found".into()));
    assert!(s.m.svc.miss().is_empty());
    assert!(movie["item"].get("seasons").is_none());
    assert_eq!(movie["item"]["year"], 2019);
    assert_eq!(s.m.calls(), 0);
}

#[test]
fn t_tmdb_gw_08_set_meta_connects_the_service_after_the_gateway_exists_exactly_once() {
    // Arrange — 런타임처럼 게이트웨이를 먼저 만들고(서비스 없음) 나중에 서비스를 연결한다
    let m = MetaFx::late();
    let plugin = m.plugin();
    m.open_gate();
    m.fx.add_folder("Shows");
    let asset = m.fx.add_asset("video", "Shows/The Forest/E01.mkv");
    let search = |m: &MetaFx| {
        m.fx.call(
            &plugin,
            &[asset],
            "meta.search",
            json!({"assetId": asset, "query": "forest"}),
        )
    };

    // Act 1: 연결 전 — 요청을 기록하지 않는다
    let before = search(&m);

    // Assert 1
    assert!(before.is_err());
    assert_eq!(m.svc.miss().len(), 0);

    // Act 2: 연결 — 첫 호출만 받아들이고 두 번째는 거부한다
    assert!(m.fx.gw.set_meta(m.svc.clone()));
    assert!(!m.fx.gw.set_meta(m.svc.clone()));
    let after = search(&m);

    // Assert 2: 미스가 기록되고(캐시 없음) 오류 메시지는 허용 목록 안이다
    assert_eq!(m.svc.miss().len(), 1);
    let e = after.unwrap_err();
    assert!(
        ALLOWED_MESSAGES.contains(&e.message.as_str()),
        "{}",
        e.message
    );
}
