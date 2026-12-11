//! TMDB 클라이언트 시험 (T-tmdb-client-01~06) — 스텁 `TmdbHttp`, 실제 호출 없음.
//!
//! 분류: Happy(축소·필드 매핑) / External(상태 코드·전송 오류·`Retry-After`) / Validation(키 형식) / Business rule(고정 경로·쿼리, 키 비노출)

use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mam_core::tmdb::http::{MAX_BODY, PATH_MOVIE, PATH_SEARCH_MULTI, PATH_SEASON, PATH_TV};
use mam_core::tmdb::{
    ApiKey, Auth, ConfigKind, GateBlock, TmdbClient, TmdbError, TmdbResponse, TransportError,
    UnavailableKind,
};
use mam_db::tmdb::MediaType;
use serde_json::json;

use crate::common::env::{AtomicClock, T0};
use crate::tmdb_support::{
    KEY, P, StubHttp, TmdbEnv,
    body::{self},
    ok, status,
};

fn client() -> (TmdbClient, Arc<StubHttp>, Arc<AtomicClock>) {
    let http = Arc::new(StubHttp::default());
    let clock = Arc::new(AtomicClock::new());
    (TmdbClient::new(http.clone(), clock.clone()), http, clock)
}

fn auth() -> Auth {
    Auth::parse(KEY).unwrap()
}

#[test]
fn t_tmdb_client_01_trims_search_detail_and_season_to_the_fields_the_host_keeps() {
    // Arrange
    let (c, http, _) = client();
    let long = "가".repeat(300);
    http.set(
        "/3/search/multi",
        None,
        ok(body::multi(vec![
            body::tv(1399, &long, "2011-04-17"),
            body::movie(603, "매트릭스", "1999-03-31"),
        ])),
    );
    let mut detail = body::detail_tv(
        1399,
        "왕좌의 게임",
        &"줄".repeat(3000),
        Some("/abc_DEF-1.jpg"),
    );
    detail["secret_extra"] = json!("must not survive");
    detail["seasons"] = json!(
        (0..150)
            .map(|n| json!({"season_number": n % 20, "episode_count": 1, "name": "s"}))
            .collect::<Vec<_>>()
    );
    detail["credits"] = json!({"cast": (0..30).map(|n| json!({"name": format!("배우{n}"), "profile_path": "/p.jpg"})).collect::<Vec<_>>()});
    http.set("/3/tv/1399", None, ok(detail));
    http.set(
        "/3/tv/1399/season/1",
        None,
        ok(json!({"season_number":1,"episodes":[{"episode_number":1,"name":"에피 1","air_date":"2011-04-17","still_path":"/x.jpg"}],"overview":"x"})),
    );

    // Act
    let found = c.search(&auth(), "game", "ko-KR").unwrap();
    let d = c
        .details(&auth(), MediaType::Tv, 1399, "ko-KR", true)
        .unwrap();
    let s = c.season(&auth(), 1399, 1, "ko-KR").unwrap();

    // Assert: 검색 — 이름 상한 200, 연도 매핑, 종류 보존
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].title.chars().count(), 200);
    assert_eq!(found[0].year, Some(2011));
    assert_eq!(found[0].media_type, MediaType::Tv);
    assert_eq!(found[1].year, Some(1999));
    let v = serde_json::to_value(&found[0]).unwrap();
    let mut keys: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
    keys.sort();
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
    // Assert: 상세 — 줄거리 2000자, 시즌 100개, 출연 10명, 포스터는 파일명만
    assert_eq!(d.overview.chars().count(), 2000);
    assert_eq!(d.seasons.len(), 100);
    assert_eq!(d.cast.len(), 10);
    assert_eq!(d.poster_path.as_deref(), Some("abc_DEF-1.jpg"));
    assert!(!serde_json::to_string(&d).unwrap().contains("secret_extra"));
    // Assert: 시즌
    assert_eq!(s.episodes.len(), 1);
    assert_eq!(s.episodes[0].name, "에피 1");
    assert!(!serde_json::to_string(&s).unwrap().contains("still_path"));
}

#[test]
fn t_tmdb_client_01b_poster_path_outside_the_regex_becomes_null() {
    let (c, http, _) = client();
    for (i, bad) in [
        "/../x.jpg",
        "/a.svg",
        "abc.jpg",
        "/a/b.jpg",
        "/a b.jpg",
        "//x.jpg",
        "/.jpg",
        &format!("/{}.jpg", "a".repeat(65)),
    ]
    .iter()
    .enumerate()
    {
        let id = 10 + i as i64;
        http.set(
            &format!("/3/movie/{id}"),
            None,
            ok(body::detail_movie(id, "t", "o", Some(bad))),
        );
        let d = c
            .details(&auth(), MediaType::Movie, id, "ko-KR", true)
            .unwrap();
        assert_eq!(d.poster_path, None, "poster_path {bad}");
    }
    http.set(
        "/3/movie/99",
        None,
        ok(body::detail_movie(
            99,
            "t",
            "o",
            Some(&format!("/{}.webp", "a".repeat(64))),
        )),
    );
    assert!(
        c.details(&auth(), MediaType::Movie, 99, "ko-KR", true)
            .unwrap()
            .poster_path
            .is_some()
    );
}

#[test]
fn t_tmdb_client_02_maps_statuses_transport_errors_and_retry_after() {
    // Arrange
    let (c, http, clock) = client();
    let a = auth();
    let unavailable = |k| Err(TmdbError::Unavailable(k));
    let go = |http: &StubHttp| {
        let _ = http;
        c.search(&a, "x", "ko-KR").map(|_| ())
    };

    // Act / Assert: 상태 코드
    http.set("/3/search/multi", None, status(401));
    assert_eq!(go(&http), Err(TmdbError::Config(ConfigKind::Rejected)));
    http.set("/3/search/multi", None, status(404));
    assert_eq!(go(&http), Err(TmdbError::NotFound));
    for code in [500, 503] {
        http.set("/3/search/multi", None, status(code));
        assert_eq!(go(&http), unavailable(UnavailableKind::Server(code)));
    }
    http.set("/3/search/multi", None, status(302));
    assert_eq!(go(&http), unavailable(UnavailableKind::InvalidResponse));
    http.set("/3/search/multi", None, status(422));
    assert_eq!(go(&http), unavailable(UnavailableKind::InvalidResponse));
    // 전송 오류
    http.set("/3/search/multi", None, Err(TransportError::Timeout));
    assert_eq!(go(&http), unavailable(UnavailableKind::Timeout));
    http.set("/3/search/multi", None, Err(TransportError::Offline));
    assert_eq!(go(&http), unavailable(UnavailableKind::Offline));
    http.set("/3/search/multi", None, Err(TransportError::TooLarge));
    assert_eq!(go(&http), unavailable(UnavailableKind::InvalidResponse));
    // 본문 2 MiB + 1 (구현이 상한을 지키지 않은 경우의 방어)
    http.set(
        "/3/search/multi",
        None,
        Ok(TmdbResponse {
            status: 200,
            retry_after: None,
            body: vec![b' '; MAX_BODY + 1],
        }),
    );
    assert_eq!(go(&http), unavailable(UnavailableKind::InvalidResponse));
    // 200 + 파싱 실패·필수 필드 없음
    http.set(
        "/3/search/multi",
        None,
        Ok(TmdbResponse {
            status: 200,
            retry_after: None,
            body: b"not json".to_vec(),
        }),
    );
    assert_eq!(go(&http), unavailable(UnavailableKind::InvalidResponse));
    http.set("/3/search/multi", None, ok(json!({"page":1})));
    assert_eq!(go(&http), unavailable(UnavailableKind::InvalidResponse));

    // 429 + Retry-After 변형
    let date = |ms: i64| {
        chrono::DateTime::from_timestamp_millis(ms)
            .unwrap()
            .format("%a, %d %b %Y %H:%M:%S GMT")
            .to_string()
    };
    let cases: Vec<(Option<String>, u64)> = vec![
        (Some("0".into()), 1),
        (Some("120".into()), 120),
        (Some("99999".into()), 600),
        (Some(date(T0 + 90_000)), 90),
        (Some(date(T0 - 5_000)), 1),
        (Some("garbage".into()), 10),
        (Some("-5".into()), 10),
        (None, 10),
    ];
    for (hdr, secs) in cases {
        http.set(
            "/3/search/multi",
            None,
            Ok(TmdbResponse {
                status: 429,
                retry_after: hdr.clone(),
                body: vec![],
            }),
        );
        assert_eq!(
            go(&http),
            unavailable(UnavailableKind::RateLimited {
                retry_after: Duration::from_secs(secs)
            }),
            "Retry-After {hdr:?}"
        );
    }
    let _ = clock;
}

#[test]
fn t_tmdb_client_02b_detail_with_a_different_id_or_season_is_an_invalid_response() {
    let (c, http, _) = client();
    http.set("/3/tv/5", None, ok(body::detail_tv(6, "다른", "o", None)));
    assert_eq!(
        c.details(&auth(), MediaType::Tv, 5, "ko-KR", true)
            .map(|_| ()),
        Err(TmdbError::Unavailable(UnavailableKind::InvalidResponse))
    );
    http.set("/3/tv/5/season/2", None, ok(body::season(3, &["a"])));
    assert_eq!(
        c.season(&auth(), 5, 2, "ko-KR").map(|_| ()),
        Err(TmdbError::Unavailable(UnavailableKind::InvalidResponse))
    );
}

#[test]
fn t_tmdb_client_03_auth_parse_picks_the_scheme_and_a_bad_key_sends_nothing() {
    // Arrange / Act / Assert: 형식 판별
    assert!(matches!(Auth::parse(KEY), Ok(Auth::V3(_))));
    assert!(matches!(
        Auth::parse(&format!("  {}  ", KEY.to_uppercase())),
        Ok(Auth::V3(_))
    ));
    let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJhdWQiOiJ4In0.sig_-9";
    assert!(matches!(Auth::parse(jwt), Ok(Auth::Bearer(_))));
    for bad in [
        "",
        "abc",
        &KEY[..31],
        &format!("{KEY}0"),
        "a.b",
        "a.b.c.d",
        "a..c",
        "a b.c.d",
        &format!("{}.b.c", "a".repeat(1100)),
    ] {
        assert!(Auth::parse(bad).is_err(), "should reject {bad:?}");
    }
    // 스텁이 본 인증 종류
    let (c, http, _) = client();
    http.set("/3/configuration", None, ok(json!({"images":{}})));
    c.configuration(&Auth::parse(KEY).unwrap()).unwrap();
    c.configuration(&Auth::parse(jwt).unwrap()).unwrap();
    let kinds: Vec<_> = http.calls().iter().map(|c| c.auth).collect();
    assert_eq!(kinds, ["v3", "bearer"]);

    // 게이트: 형식이 틀린 키는 요청 0건 (서비스 경로)
    let (env, _) = TmdbEnv::new();
    env.keys.set(P, Some("not-a-credential"));
    env.service.set_consent(P, true).unwrap();
    assert_eq!(
        env.service.check_key(P),
        Err(mam_core::tmdb::ServiceError::Gate(
            GateBlock::KeyInvalidFormat
        ))
    );
    assert_eq!(env.http.count(), 0);
}

#[test]
fn t_tmdb_client_04_requests_use_fixed_templates_and_carry_no_year_path_or_asset_id() {
    // Arrange
    let (c, http, _) = client();
    http.set("/3/configuration", None, ok(json!({})));
    http.set(
        "/3/search/multi",
        None,
        ok(body::multi(vec![body::tv(1, "a", "2000-01-01")])),
    );
    http.set("/3/tv/1", None, ok(body::detail_tv(1, "a", "o", None)));
    http.set(
        "/3/movie/2",
        None,
        ok(body::detail_movie(2, "b", "o", None)),
    );
    http.set("/3/tv/1/season/1", None, ok(body::season(1, &["e"])));
    let a = auth();

    // Act
    c.configuration(&a).unwrap();
    c.search(&a, "숲속의 집", "ko-KR").unwrap();
    c.details(&a, MediaType::Tv, 1, "ko-KR", true).unwrap();
    c.details(&a, MediaType::Movie, 2, "en-US", false).unwrap();
    c.season(&a, 1, 1, "ja-JP").unwrap();

    // Assert: 경로 템플릿은 고정 집합, 분리 검색(`/3/search/tv|movie`) 없음
    let calls = http.calls();
    let templates: std::collections::BTreeSet<_> = calls.iter().map(|c| c.template).collect();
    assert_eq!(
        templates,
        [
            "/3/configuration",
            PATH_SEARCH_MULTI,
            PATH_TV,
            PATH_MOVIE,
            PATH_SEASON
        ]
        .into_iter()
        .collect()
    );
    assert!(
        calls
            .iter()
            .all(|c| c.path != "/3/search/tv" && c.path != "/3/search/movie")
    );
    // 쿼리 키는 허용 집합 안, 연도 파라미터 없음
    let allowed = [
        "query",
        "language",
        "include_adult",
        "page",
        "append_to_response",
        "api_key",
    ];
    for call in &calls {
        for (k, v) in &call.query {
            assert!(allowed.contains(&k.as_str()), "unexpected query key {k}");
            assert!(
                !v.contains(KEY)
                    && !v.contains('\\')
                    && !v.contains('/')
                    && !v.to_lowercase().contains(".mkv")
            );
        }
        assert!(
            call.q("year").is_none()
                && call.q("first_air_date_year").is_none()
                && call.q("primary_release_year").is_none()
        );
    }
    assert_eq!(calls[1].q("query"), Some("숲속의 집"));
    assert_eq!(calls[1].q("include_adult"), Some("false"));
    assert_eq!(calls[1].q("page"), Some("1"));
    assert_eq!(calls[2].q("append_to_response"), Some("credits"));
    assert!(calls[3].q("append_to_response").is_none());
}

#[derive(Clone, Default)]
struct LogBuf(Arc<Mutex<Vec<u8>>>);

impl Write for LogBuf {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for LogBuf {
    type Writer = LogBuf;
    fn make_writer(&'a self) -> LogBuf {
        self.clone()
    }
}

#[test]
fn t_tmdb_client_05_the_key_never_appears_in_debug_display_errors_or_logs() {
    // Arrange: 401 응답 본문에 키가 에코돼도 어디에도 나오지 않아야 한다
    let log = LogBuf::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(log.clone())
        .with_max_level(tracing::Level::TRACE)
        .finish();
    let (env, _) = TmdbEnv::new();
    env.http.set(
        "/3/search/multi",
        None,
        Ok(TmdbResponse {
            status: 401,
            retry_after: None,
            body: format!("{{\"error\":\"bad key {KEY}\"}}").into_bytes(),
        }),
    );
    env.http.set("/3/configuration", None, status(401));
    env.open_gate();
    let mut seen: Vec<String> = Vec::new();

    // Act
    tracing::subscriber::with_default(subscriber, || {
        let a = Auth::parse(KEY).unwrap();
        seen.push(format!("{a:?} {:?} {:?}", a.key(), ApiKey::new(KEY)));
        seen.push(format!("{:?}", a.clone()));
        let r = env.service.direct_search(P, "숲", "ko-KR");
        seen.push(format!("{r:?}"));
        let r = env.service.check_key(P);
        seen.push(format!("{r:?}"));
        for e in [
            TmdbError::Config(ConfigKind::Rejected),
            TmdbError::NotFound,
            TmdbError::Unavailable(UnavailableKind::Server(500)),
        ] {
            seen.push(format!("{e:?} {e}"));
        }
        seen.push(format!("{}", Auth::parse("xyz").unwrap_err()));
        for c in env.http.calls() {
            seen.push(c.debug);
        }
        // 워커 경로: 요청 처리 중 401 → 게이트 거부 표지
        env.miss_search(P, "숲", "ko-KR", 1);
        env.core.flush();
        env.advance(21_000);
        env.core.tick();
    });

    // Assert
    let logs = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    for s in seen.iter().chain(std::iter::once(&logs)) {
        assert!(!s.contains(KEY), "key leaked: {s}");
    }
    assert!(seen[0].contains("ApiKey(***)"));
}

#[test]
fn t_tmdb_client_06_multi_trim_drops_persons_others_and_missing_media_type_and_maps_fields() {
    // Arrange
    let (c, http, _) = client();
    let mut no_type = body::tv(5, "종류 없음", "2001-01-01");
    no_type.as_object_mut().unwrap().remove("media_type");
    let mut collection = body::tv(6, "컬렉션", "2002-02-02");
    collection["media_type"] = json!("collection");
    let mut no_id = body::tv(7, "id 없음", "2003-03-03");
    no_id.as_object_mut().unwrap().remove("id");
    let mut weird_year = body::movie(8, "이상한 연도", "99-01-01");
    weird_year["popularity"] = json!(null);
    let mut items = vec![
        body::person(1, "배우"),
        body::tv(1399, "왕좌의 게임", "2011-04-17"),
        no_type,
        collection,
        no_id,
        body::movie(603, "매트릭스", "1999-03-31"),
        weird_year,
    ];
    items.extend((0..30).map(|n| body::movie(1000 + n, &format!("m{n}"), "2000-01-01")));
    http.set("/3/search/multi", None, ok(body::multi(items)));

    // Act
    let r = c.search(&auth(), "x", "ko-KR").unwrap();

    // Assert: person·기타·종류 없음·id 없음 제거, 최대 20
    assert_eq!(r.len(), 20);
    assert_eq!(r[0].id, 1399);
    assert_eq!(
        (
            r[0].media_type,
            r[0].title.as_str(),
            r[0].original_title.as_str()
        ),
        (MediaType::Tv, "왕좌의 게임", "왕좌의 게임 (orig)")
    );
    assert_eq!(r[0].year, Some(2011));
    assert_eq!(r[0].origin_country, ["KR"]);
    assert_eq!(r[1].id, 603);
    assert_eq!(
        (
            r[1].media_type,
            r[1].title.as_str(),
            r[1].original_title.as_str()
        ),
        (MediaType::Movie, "매트릭스", "매트릭스 (orig)")
    );
    assert_eq!(r[1].year, Some(1999));
    assert_eq!((r[2].id, r[2].year, r[2].popularity), (8, None, 0.0));
    // person(1)·종류 없음(5)·기타 종류(6)·id 없음(7) 은 어떤 후보에도 없다
    assert!(r.iter().all(|c| ![1, 5, 6, 7].contains(&c.id)));
}
