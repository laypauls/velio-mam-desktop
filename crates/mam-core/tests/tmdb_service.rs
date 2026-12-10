//! `TmdbService` 시험 (T-tmdb-svc-01~03) — 사용자 IPC 경로(직접 검색·연결 고정·키 확인). 스텁 HTTP, 게이트 ON.
//!
//! 분류: Happy(캐시 공유·priority 0 상세) / Validation(쿼리 가드·언어·노드 깊이·id) / External(오프라인·401) / Business rule(그룹 판정 없음)

use std::sync::Arc;

use mam_core::tmdb::worker::WorkerTuning;
use mam_core::tmdb::{
    ConfigKind, GateBlock, GateState, ServiceError, TmdbError, TransportError, UnavailableKind,
};
use mam_db::tmdb::MediaType;
use mam_db::tmdb::cache::cache_get;
use mam_db::tmdb::links::{LinkOrigin, LinkState, link_get};

use crate::common::env::AtomicClock;
use crate::plugin_image_support::png;
use crate::struct_env::{PLUGIN, PROVIDER, SEnv};
use crate::tmdb_support::{KEY, P, TmdbEnv, ToggleScope, body, ok, status};

#[test]
fn t_tmdb_svc_01_direct_search_validates_calls_multi_once_and_shares_the_cache() {
    // Arrange
    let (env, _) = TmdbEnv::new();
    env.open_gate();
    env.http.set(
        "/3/search/multi",
        None,
        ok(body::multi(vec![
            body::person(1, "배우"),
            body::movie(603, "매트릭스", "1999-03-31"),
            body::tv(1399, "숲", "2011-04-17"),
        ])),
    );

    // Act / Assert: 입력 검증 — 호출 0
    assert!(matches!(
        env.service.direct_search(P, "a/b", "ko-KR"),
        Err(ServiceError::InvalidQuery(_))
    ));
    assert!(matches!(
        env.service.direct_search(P, "x.mkv", "ko-KR"),
        Err(ServiceError::InvalidQuery(_))
    ));
    assert_eq!(
        env.service.direct_search(P, "숲", "ko"),
        Err(ServiceError::InvalidInput)
    );
    assert_eq!(env.http.count(), 0);

    // 첫 호출은 multi 1회, 사람은 빠진다, 결과는 s1:multi 캐시에 함께 쓴다
    let found = env.service.direct_search(P, "  숲 ", "ko-KR").unwrap();
    assert_eq!(
        found
            .iter()
            .map(|c| (c.id, c.media_type))
            .collect::<Vec<_>>(),
        [(603, MediaType::Movie), (1399, MediaType::Tv)]
    );
    assert_eq!(env.http.count_path("/3/search/multi"), 1);
    let pr = env.plugin_ref(P);
    let cached = env
        .pool
        .read(|c| Ok(cache_get(c, pr, "s1:multi:ko-KR:숲")?))
        .unwrap()
        .unwrap();
    assert_eq!(
        (cached.kind.as_str(), cached.status.as_str()),
        ("search", "ok")
    );
    // 같은 질의(정규화 동일)는 캐시에서
    let again = env.service.direct_search(P, "숲", "ko-KR").unwrap();
    assert_eq!(again, found);
    assert_eq!(env.http.count(), 1);
    // 다른 언어는 다른 키라 다시 부른다
    env.service.direct_search(P, "숲", "en-US").unwrap();
    assert_eq!(env.http.count(), 2);
}

#[test]
fn t_tmdb_svc_02_direct_search_and_key_check_map_failures_and_mark_rejected_keys() {
    let (env, _) = TmdbEnv::new();
    env.open_gate();
    // 오프라인
    env.http
        .set("/3/search/multi", None, Err(TransportError::Offline));
    assert_eq!(
        env.service.direct_search(P, "숲", "ko-KR"),
        Err(ServiceError::Tmdb(TmdbError::Unavailable(
            UnavailableKind::Offline
        )))
    );
    assert_eq!(
        env.count("SELECT COUNT(*) FROM tmdb_cache"),
        0,
        "실패는 캐시에 쓰지 않는다"
    );
    // 키 확인 성공
    env.http.set(
        "/3/configuration",
        None,
        ok(serde_json::json!({"images": {}})),
    );
    assert_eq!(env.service.check_key(P), Ok(()));
    // 401 → 거부 표지, 이후는 호출 없이 거부
    env.http.set("/3/configuration", None, status(401));
    assert_eq!(
        env.service.check_key(P),
        Err(ServiceError::Tmdb(TmdbError::Config(ConfigKind::Rejected)))
    );
    assert!(matches!(
        env.gate.state(P, &|_| true),
        GateState::KeyRejected
    ));
    let calls = env.http.count();
    assert_eq!(
        env.service.check_key(P),
        Err(ServiceError::Gate(GateBlock::KeyRejected))
    );
    assert_eq!(env.http.count(), calls);
    // 속도 제한: 버킷을 비우면 호출하지 않고 RateLimited
    let (env, _) = TmdbEnv::new();
    env.open_gate();
    env.http
        .set("/3/configuration", None, ok(serde_json::json!({})));
    while env.limiter.try_acquire().is_ok() {}
    assert!(matches!(
        env.service.check_key(P),
        Err(ServiceError::Tmdb(TmdbError::Unavailable(
            UnavailableKind::RateLimited { .. }
        )))
    ));
    assert_eq!(env.http.count(), 0);
}

#[test]
fn t_tmdb_svc_03_set_link_pins_and_fetches_detail_and_poster_without_a_scope_check_and_reset_returns_assets()
 {
    // Arrange: 판정은 항상 거부 — 사용자 IPC 는 판정을 받지 않는다
    let s = SEnv::new();
    let clock = Arc::new(AtomicClock::new());
    let scope = ToggleScope::new(false);
    let t = TmdbEnv::on(
        Arc::clone(&s.pool),
        s.dir.path(),
        clock,
        scope.clone(),
        WorkerTuning::default(),
        None,
    );
    t.install(PLUGIN);
    t.keys.set(PLUGIN, Some(KEY));
    t.grants.lock().unwrap().insert(PLUGIN.to_owned());
    t.service.set_consent(PLUGIN, true).unwrap();
    let node = s.node(&["k1"]);
    let child = s.node(&["k1", "s1"]);
    let a = s.asset_of("A/x.mkv", "video");
    s.member(a, Some(node), "", 1.0);
    t.http.set(
        "/3/tv/1399",
        None,
        ok(body::detail_tv(
            1399,
            "왕좌의 게임",
            "줄거리",
            Some("/p.jpg"),
        )),
    );
    t.fetcher.set(
        "https://image.tmdb.org/t/p/w342/p.jpg",
        Ok(png(20, 20, [3, 3, 3])),
    );

    // Act: 검증 실패
    assert_eq!(
        t.service
            .set_link(PLUGIN, PROVIDER, PLUGIN, child, Some((MediaType::Tv, 1))),
        Err(ServiceError::InvalidInput),
        "2단 노드"
    );
    assert_eq!(
        t.service
            .set_link(PLUGIN, PROVIDER, PLUGIN, node, Some((MediaType::Tv, 0))),
        Err(ServiceError::InvalidInput),
        "id 범위"
    );
    assert_eq!(
        t.service.set_link(PLUGIN, "nope", PLUGIN, node, None),
        Err(ServiceError::InvalidInput),
        "알 수 없는 구성"
    );
    assert_eq!(
        t.service.set_link(
            "com.example.unknown",
            PROVIDER,
            "com.example.unknown",
            node,
            None
        ),
        Err(ServiceError::InvalidInput)
    );

    // Act: 고정
    t.service
        .set_link(PLUGIN, PROVIDER, PLUGIN, node, Some((MediaType::Tv, 1399)))
        .unwrap();
    let link = |t: &TmdbEnv| t.pool.read(|c| Ok(link_get(c, s.pr, s.vr, "k1")?)).unwrap();
    let l = link(&t).unwrap();
    assert_eq!(
        (l.origin, l.state, l.target),
        (
            LinkOrigin::User,
            LinkState::Linked,
            Some((MediaType::Tv, 1399))
        )
    );
    t.core.tick();

    // Assert: 판정 거부 상태에서도 상세·포스터가 조회됐다 (priority 0, 판정 없음)
    assert_eq!(
        scope.asset_calls.load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    assert_eq!(
        scope.node_calls.load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    assert_eq!(t.http.count_path("/3/tv/1399"), 1);
    assert_eq!(t.fetcher.calls(), 1);
    assert_eq!(t.count("SELECT COUNT(*) FROM tmdb_requests"), 0);
    assert_eq!(
        t.count("SELECT COUNT(*) FROM tmdb_cache WHERE poster_image_id IS NOT NULL"),
        1
    );

    // Act: 해제 — 소속 자산(재처리 대상)을 돌려주고 고정 행은 사라진다
    let assets = t.service.reset_link(PLUGIN, PROVIDER, node).unwrap();
    assert_eq!(assets, vec![a]);
    assert!(link(&t).is_none());
    assert_eq!(
        t.service.reset_link(PLUGIN, PROVIDER, child),
        Err(ServiceError::InvalidInput)
    );

    // "연결 없음" 고정
    t.service
        .set_link(PLUGIN, PROVIDER, PLUGIN, node, None)
        .unwrap();
    let l = link(&t).unwrap();
    assert_eq!(
        (l.origin, l.state, l.target),
        (LinkOrigin::User, LinkState::Unlinked, None)
    );
}
