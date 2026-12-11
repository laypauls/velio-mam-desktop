//! TMDB 화면용 읽기 시험 (T-tmdb-view-01~07) — `node_meta`·`node_detail`·`status`·`retry_failed`·`clear_cache` 보고. 스텁 HTTP·`ImageFetcher`, 실제 SQLite.
//!
//! 분류: Happy(연결·상세·포스터·회차) / Boundary(없는 노드·movie 의 시즌·연결 없음) / Business rule(요청 대기 표시·집계 정의·네트워크 우선순위) /
//! Performance 계약(EXPLAIN QUERY PLAN)

use std::sync::Arc;

use mam_core::tmdb::trim::{Episode, Season};
use mam_core::tmdb::worker::WorkerTuning;
use mam_core::tmdb::{KeyState, MetaState, Network, StatusEnv};
use mam_db::Priority;
use mam_db::plugin_struct::KEY_SEP;
use mam_db::tmdb::MediaType;
use mam_db::tmdb::cache::{NewCache, cache_put};
use mam_db::tmdb::links::{LinkState, link_upsert_auto};
use mam_db::tmdb::refs::{episode_ref_upsert, season_ref_upsert};
use mam_db::tmdb::requests::{DeferReason, NewRequest, ReqKind, ReqState, request_insert};
use rusqlite::Connection;

use crate::common::env::AtomicClock;
use crate::plugin_image_support::png;
use crate::struct_env::{PLUGIN, PROVIDER, SEnv};
use crate::tmdb_support::{KEY, TmdbEnv, ToggleScope, body, ok};

/// 구성 시험 환경 위에 TMDB 환경(게이트 ON)을 얹는다
fn world() -> (SEnv, TmdbEnv) {
    let s = SEnv::new();
    let t = TmdbEnv::on(
        Arc::clone(&s.pool),
        s.dir.path(),
        Arc::new(AtomicClock::new()),
        ToggleScope::new(true),
        WorkerTuning::default(),
        None,
    );
    t.install(PLUGIN);
    t.keys.set(PLUGIN, Some(KEY));
    t.grants.lock().unwrap().insert(PLUGIN.to_owned());
    t.service.set_consent(PLUGIN, true).unwrap();
    (s, t)
}

fn season_key(parent: &str, child: &str) -> String {
    format!("{parent}{KEY_SEP}{child}")
}

fn tv_routes(t: &TmdbEnv, id: i64) {
    t.http.set(
        &format!("/3/tv/{id}"),
        None,
        ok(body::detail_tv(id, "왕좌의 게임", "줄거리", Some("/p.jpg"))),
    );
    t.fetcher.set(
        "https://image.tmdb.org/t/p/w342/p.jpg",
        Ok(png(20, 20, [3, 3, 3])),
    );
}

#[test]
fn t_tmdb_view_01_node_meta_reports_link_detail_poster_and_season_in_request_order() {
    // Arrange: 1단 노드 + 2단(시즌 2) 노드, 사용자 고정 tv/1399
    let (s, t) = world();
    let (node, child) = (s.node(&["k1"]), s.node(&["k1", "s1"]));
    let now = mam_db::Clock::now_ms(&*t.clock);
    let ck = season_key("k1", "s1");
    s.pool
        .write(Priority::High, move |c| {
            season_ref_upsert(c, 1, 1, &ck, 2, now)?;
            Ok(())
        })
        .unwrap();
    tv_routes(&t, 1399);
    t.service
        .set_link(PLUGIN, PROVIDER, PLUGIN, node, Some((MediaType::Tv, 1399)))
        .unwrap();

    // Act 1: 상세를 받기 전 — 연결은 보이고 제목은 없고 대기 중이다
    let before = t
        .service
        .node_meta(PLUGIN, PROVIDER, PLUGIN, &[node, 424_242])
        .unwrap();

    // Assert 1
    assert_eq!(before.len(), 2);
    assert_eq!(
        (before[0].state, before[0].origin, before[0].media_type),
        (MetaState::Linked, Some("user"), Some("tv"))
    );
    assert_eq!(before[0].tmdb_id, Some(1399));
    assert!(before[0].title.is_none() && before[0].poster_image_id.is_none());
    assert!(before[0].pending, "상세 요청이 대기 중");
    assert_eq!(
        before[1],
        mam_core::tmdb::NodeMeta::none(424_242),
        "없는 노드"
    );

    // Act 2: 워커가 상세·포스터를 받은 뒤 — 요청 순서 [시즌 노드, 없는 노드, 1단 노드]
    t.core.tick();
    let after = t
        .service
        .node_meta(PLUGIN, PROVIDER, PLUGIN, &[child, 777_777, node])
        .unwrap();

    // Assert 2
    assert_eq!(
        after.iter().map(|m| m.node_id).collect::<Vec<_>>(),
        [child, 777_777, node]
    );
    let (c, none, n) = (&after[0], &after[1], &after[2]);
    assert_eq!(n.title.as_deref(), Some("왕좌의 게임"));
    assert_eq!(n.year, Some(2020));
    assert!(
        n.poster_image_id.is_some(),
        "linked 이고 포스터 이미지 행이 있다"
    );
    assert!(!n.pending);
    assert_eq!(
        (c.state, c.season, c.title.as_deref()),
        (MetaState::Linked, Some(2), Some("왕좌의 게임"))
    );
    assert_eq!(none.state, MetaState::None);
    assert!(n.season.is_none(), "1단 노드는 시즌 번호가 없다");
}

#[test]
fn t_tmdb_view_01b_movie_hides_season_review_hides_poster_and_unlinked_has_no_target() {
    // Arrange
    let (s, t) = world();
    let (node, child) = (s.node(&["m1"]), s.node(&["m1", "s1"]));
    let (pr, vr, now) = (s.pr, s.vr, mam_db::Clock::now_ms(&*t.clock));
    let ck = season_key("m1", "s1");
    s.pool
        .write(Priority::High, move |c| {
            season_ref_upsert(c, pr, vr, &ck, 1, now)?;
            Ok(())
        })
        .unwrap();
    t.http.set(
        "/3/movie/603",
        None,
        ok(body::detail_movie(
            603,
            "매트릭스",
            "줄거리",
            Some("/m.jpg"),
        )),
    );
    t.fetcher.set(
        "https://image.tmdb.org/t/p/w342/m.jpg",
        Ok(png(20, 20, [9, 9, 9])),
    );
    t.service
        .set_link(
            PLUGIN,
            PROVIDER,
            PLUGIN,
            node,
            Some((MediaType::Movie, 603)),
        )
        .unwrap();
    t.core.tick();

    // Act / Assert: 영화 — 저장된 시즌 번호는 남아 있어도 보이지 않는다
    let m = t
        .service
        .node_meta(PLUGIN, PROVIDER, PLUGIN, &[child, node])
        .unwrap();
    assert_eq!((m[0].media_type, m[0].season), (Some("movie"), None));
    assert!(m[1].poster_image_id.is_some());
    assert_eq!(
        season_exists(&s, &season_key("m1", "s1")),
        1,
        "번호는 지워지지 않는다"
    );

    // 자동 review — 제목은 캐시에 있으면 보이지만 포스터는 linked 만
    let (k2, now2) = ("m2".to_owned(), now);
    let r = s.node(&["m2"]);
    s.pool
        .write(Priority::High, move |c| {
            link_upsert_auto(
                c,
                pr,
                vr,
                &k2,
                LinkState::Review,
                Some((MediaType::Movie, 603)),
                now2,
            )?;
            Ok(())
        })
        .unwrap();
    let review = &t.service.node_meta(PLUGIN, PROVIDER, PLUGIN, &[r]).unwrap()[0];
    assert_eq!(
        (review.state, review.origin),
        (MetaState::Review, Some("auto"))
    );
    assert_eq!(review.title.as_deref(), Some("매트릭스"));
    assert!(review.poster_image_id.is_none() && !review.pending);

    // 연결 없음 고정 — 대상 없음
    t.service
        .set_link(PLUGIN, PROVIDER, PLUGIN, node, None)
        .unwrap();
    let un = &t
        .service
        .node_meta(PLUGIN, PROVIDER, PLUGIN, &[node])
        .unwrap()[0];
    assert_eq!(un.state, MetaState::Unlinked);
    assert!(un.tmdb_id.is_none() && un.title.is_none() && un.media_type.is_none());
    assert_eq!(
        t.service
            .node_target(PLUGIN, PROVIDER, PLUGIN, node)
            .unwrap(),
        None
    );
    // 알 수 없는 플러그인·구성 — 읽기가 행을 만들지 않고 모두 none
    assert_eq!(
        t.service
            .node_meta(
                "com.example.nobody",
                PROVIDER,
                "com.example.nobody",
                &[node]
            )
            .unwrap()[0]
            .state,
        MetaState::None
    );
    assert_eq!(
        t.service
            .node_meta(PLUGIN, "nope", PLUGIN, &[node])
            .unwrap()[0]
            .state,
        MetaState::None
    );
    assert_eq!(
        t.count("SELECT COUNT(*) FROM plugins WHERE plugin_id = 'com.example.nobody'"),
        0
    );
}

fn season_exists(s: &SEnv, key: &str) -> i64 {
    s.count(&format!(
        "SELECT COUNT(*) FROM tmdb_season_refs WHERE key_path = '{}'",
        key.replace(KEY_SEP, "\u{1f}")
    ))
}

#[test]
fn t_tmdb_view_02_pending_means_a_live_request_and_a_failed_request_is_not_waiting() {
    // Arrange
    let (s, t) = world();
    let node = s.node(&["k1"]);
    tv_routes(&t, 1399);
    t.service
        .set_link(PLUGIN, PROVIDER, PLUGIN, node, Some((MediaType::Tv, 1399)))
        .unwrap();
    let pending = |t: &TmdbEnv| {
        t.service
            .node_meta(PLUGIN, PROVIDER, PLUGIN, &[node])
            .unwrap()[0]
            .pending
    };
    assert!(pending(&t), "요청 대기");

    // Act: 요청이 실패로 끝났다
    t.exec("UPDATE tmdb_requests SET state = 'failed', reason = NULL");

    // Assert: 실패는 대기가 아니다
    assert!(!pending(&t));
    // 요청이 없으면(캐시도 없음) 대기가 아니다
    t.exec("DELETE FROM tmdb_requests");
    assert!(!pending(&t));
}

fn put_season(c: &Connection, pr: i64, key: &str, season: &Season, now: i64) {
    cache_put(
        c,
        pr,
        &NewCache {
            cache_key: key,
            kind: "season",
            status: "ok",
            body: Some(&serde_json::to_string(season).unwrap()),
            fetched_at: now,
            refresh_after: now + 1_000,
            expires_at: now + 2_000,
        },
    )
    .unwrap();
}

#[test]
fn t_tmdb_view_03_node_detail_fills_text_seasons_and_marks_local_episodes() {
    // Arrange: 시즌 2 노드(자산 2개: 1화·3화 번호), 시즌 캐시 4화
    let (s, t) = world();
    let (node, child) = (s.node(&["k1"]), s.node(&["k1", "s1"]));
    let now = mam_db::Clock::now_ms(&*t.clock);
    let (a1, a2) = (
        s.asset_of("A/e1.mkv", "video"),
        s.asset_of("A/e3.mkv", "video"),
    );
    s.member(a1, Some(child), "001", 1.0);
    s.member(a2, Some(child), "003", 1.0);
    let a3 = s.asset_of("A/other.mkv", "video");
    s.member(a3, Some(child), "004", 1.0);
    let (pr, vr) = (s.pr, s.vr);
    let ck = season_key("k1", "s1");
    let season = Season {
        season_number: 2,
        episodes: (1..=4)
            .map(|n| Episode {
                episode_number: n,
                name: format!("{n}화"),
                air_date: Some("2020-01-01".into()),
            })
            .collect(),
    };
    s.pool
        .write(Priority::High, move |c| {
            season_ref_upsert(c, pr, vr, &ck, 2, now)?;
            episode_ref_upsert(c, pr, vr, a1, 2, Some(1), now)?;
            episode_ref_upsert(c, pr, vr, a2, 2, Some(3), now)?;
            // 다른 시즌의 회차 번호(시즌 1 의 2화)는 시즌 2 의 local 이 아니다
            episode_ref_upsert(c, pr, vr, a3, 1, Some(2), now)?;
            put_season(c, pr, "n1:1399:2:ko-KR", &season, now);
            Ok(())
        })
        .unwrap();
    tv_routes(&t, 1399);
    t.service
        .set_link(PLUGIN, PROVIDER, PLUGIN, node, Some((MediaType::Tv, 1399)))
        .unwrap();
    t.core.tick();

    // Act
    let d = t
        .service
        .node_detail(PLUGIN, PROVIDER, PLUGIN, child)
        .unwrap();
    let top = t
        .service
        .node_detail(PLUGIN, PROVIDER, PLUGIN, node)
        .unwrap();

    // Assert: 시즌 노드 — 회차 4개, local = 소속 자산이 가진 번호
    let eps = d.episodes.expect("시즌 캐시가 있다");
    assert_eq!(
        eps.iter().map(|e| (e.episode, e.local)).collect::<Vec<_>>(),
        [(1, true), (2, false), (3, true), (4, false)]
    );
    assert_eq!(eps[0].name, "1화");
    assert_eq!(d.overview.as_deref(), Some("줄거리"));
    assert_eq!(d.genres, ["드라마"]);
    assert_eq!(d.rating, Some(8.1));
    assert_eq!(d.vote_count, Some(10));
    assert_eq!(d.cast, ["배우 A", "배우 B"]);
    assert_eq!(
        d.seasons
            .iter()
            .map(|s| (s.season, s.episode_count))
            .collect::<Vec<_>>(),
        [(1, 10), (2, 8)]
    );
    assert!(!d.stale);
    // 1단 노드 + 시즌 2개짜리 작품 — 회차를 고르지 않는다
    assert!(top.episodes.is_none());
    assert_eq!(top.seasons.len(), 2);
}

#[test]
fn t_tmdb_view_03b_detail_of_a_movie_has_no_seasons_or_episodes_and_stale_follows_refresh_time() {
    // Arrange
    let (s, t) = world();
    let node = s.node(&["m1"]);
    t.http.set(
        "/3/movie/603",
        None,
        ok(body::detail_movie(603, "매트릭스", "", None)),
    );
    t.service
        .set_link(
            PLUGIN,
            PROVIDER,
            PLUGIN,
            node,
            Some((MediaType::Movie, 603)),
        )
        .unwrap();
    t.core.tick();

    // Act
    let fresh = t
        .service
        .node_detail(PLUGIN, PROVIDER, PLUGIN, node)
        .unwrap();
    t.advance(8 * 86_400_000);
    let old = t
        .service
        .node_detail(PLUGIN, PROVIDER, PLUGIN, node)
        .unwrap();

    // Assert
    assert!(fresh.seasons.is_empty() && fresh.episodes.is_none());
    assert!(fresh.overview.is_none(), "빈 줄거리는 null");
    assert!(
        !fresh.stale && old.stale,
        "7일이 지나면 stale (값은 그대로)"
    );
    assert_eq!(old.meta.title.as_deref(), Some("매트릭스"));
    assert_eq!(
        t.service
            .node_detail(PLUGIN, PROVIDER, PLUGIN, 987_654)
            .unwrap()
            .meta
            .state,
        MetaState::None
    );
}

fn req(key: &str, kind: ReqKind, state: ReqState, reason: Option<DeferReason>) -> NewRequest<'_> {
    NewRequest {
        request_key: key,
        kind,
        params: "{}",
        state,
        reason,
        priority: 30,
        next_at: 0,
    }
}

#[test]
fn t_tmdb_view_04_status_counts_network_key_consent_and_cache() {
    // Arrange: 1단 노드 4개(linked·review·unlinked·연결 없음) + 요청(queued 1·settle 1·scope 2·failed 1·상세 scope 1)
    let (s, t) = world();
    let now = mam_db::Clock::now_ms(&*t.clock);
    let (pr, vr) = (s.pr, s.vr);
    for k in ["a", "b", "c", "d"] {
        s.node(&[k]);
    }
    s.pool
        .write(Priority::High, move |c| {
            link_upsert_auto(
                c,
                pr,
                vr,
                "a",
                LinkState::Linked,
                Some((MediaType::Tv, 1)),
                now,
            )?;
            link_upsert_auto(
                c,
                pr,
                vr,
                "b",
                LinkState::Review,
                Some((MediaType::Movie, 2)),
                now,
            )?;
            link_upsert_auto(c, pr, vr, "c", LinkState::Unlinked, None, now)?;
            // 노드가 없는(비워져 지워진) 연결 행은 세지 않는다
            link_upsert_auto(
                c,
                pr,
                vr,
                "gone",
                LinkState::Linked,
                Some((MediaType::Tv, 3)),
                now,
            )?;
            for r in [
                req("s1:multi:ko-KR:q", ReqKind::Search, ReqState::Queued, None),
                req(
                    "s1:multi:ko-KR:w",
                    ReqKind::Search,
                    ReqState::Deferred,
                    Some(DeferReason::Settle),
                ),
                req(
                    "s1:multi:ko-KR:e",
                    ReqKind::Search,
                    ReqState::Deferred,
                    Some(DeferReason::Scope),
                ),
                req(
                    "s1:multi:ko-KR:r",
                    ReqKind::Search,
                    ReqState::Deferred,
                    Some(DeferReason::Scope),
                ),
                req("s1:multi:ko-KR:t", ReqKind::Search, ReqState::Failed, None),
                req(
                    "d1:tv:9:ko-KR",
                    ReqKind::Tv,
                    ReqState::Deferred,
                    Some(DeferReason::Scope),
                ),
            ] {
                request_insert(c, pr, &r, now)?;
            }
            cache_put(
                c,
                pr,
                &NewCache {
                    cache_key: "s1:multi:ko-KR:q",
                    kind: "search",
                    status: "ok",
                    body: Some("{\"results\":[]}"),
                    fetched_at: now,
                    refresh_after: now + 1,
                    expires_at: now + 2,
                },
            )?;
            Ok(())
        })
        .unwrap();

    // Act
    let st = t.service.status(PLUGIN, StatusEnv::default()).unwrap();

    // Assert: 연결 행 기준 3종, 요청은 kind search 만, deferred 에는 scope 가 들어 있지 않다
    assert_eq!(
        (st.counts.linked, st.counts.review, st.counts.unlinked),
        (1, 1, 1)
    );
    assert_eq!(
        (
            st.counts.queued,
            st.counts.deferred,
            st.counts.out_of_scope,
            st.counts.failed
        ),
        (1, 1, 2, 1)
    );
    assert_eq!(st.cache.entries, 1);
    assert_eq!((st.key, st.network), (KeyState::Set, Network::Ok));
    assert!(st.consent_at.is_some() && !st.budget_exceeded && st.rate_limited_until.is_none());

    // 네트워크 우선순위: 일시정지 < 오프라인 < 속도 제한
    let paused = t
        .service
        .status(
            PLUGIN,
            StatusEnv {
                offline: false,
                paused: true,
            },
        )
        .unwrap();
    let offline = t
        .service
        .status(
            PLUGIN,
            StatusEnv {
                offline: true,
                paused: true,
            },
        )
        .unwrap();
    assert_eq!(
        (paused.network, offline.network),
        (Network::Paused, Network::Offline)
    );
    t.limiter.pause_until(now + 60_000);
    let limited = t
        .service
        .status(
            PLUGIN,
            StatusEnv {
                offline: true,
                paused: true,
            },
        )
        .unwrap();
    assert_eq!(limited.network, Network::RateLimited);
    assert_eq!(limited.rate_limited_until, Some(now + 60_000));

    // 키·동의 상태 — 키 비움·형식 오류·철회
    t.keys.set(PLUGIN, None);
    assert_eq!(
        t.service.status(PLUGIN, StatusEnv::default()).unwrap().key,
        KeyState::Empty
    );
    t.keys.set(PLUGIN, Some("not-a-key"));
    assert_eq!(
        t.service.status(PLUGIN, StatusEnv::default()).unwrap().key,
        KeyState::InvalidFormat
    );
    t.service.set_consent(PLUGIN, false).unwrap();
    let revoked = t.service.status(PLUGIN, StatusEnv::default()).unwrap();
    assert!(revoked.consent_at.is_none());
    assert_eq!(revoked.counts.queued, 0, "철회가 요청을 지웠다");
    // 알 수 없는 플러그인 — 0, 행을 만들지 않는다
    let none = t
        .service
        .status("com.example.nobody", StatusEnv::default())
        .unwrap();
    assert_eq!(
        (none.counts, none.cache),
        (Default::default(), Default::default())
    );
    assert!(none.consent_at.is_none());
    assert_eq!(
        t.count("SELECT COUNT(*) FROM plugins WHERE plugin_id = 'com.example.nobody'"),
        0
    );
}

#[test]
fn t_tmdb_view_05_retry_failed_requeues_every_failed_request_and_clear_cache_reports_entries_and_images()
 {
    // Arrange: 실패 2건(search·상세) + 상세·포스터가 있는 연결
    let (s, t) = world();
    let node = s.node(&["k1"]);
    tv_routes(&t, 1399);
    t.service
        .set_link(PLUGIN, PROVIDER, PLUGIN, node, Some((MediaType::Tv, 1399)))
        .unwrap();
    t.core.tick();
    let (pr, now) = (s.pr, mam_db::Clock::now_ms(&*t.clock));
    s.pool
        .write(Priority::High, move |c| {
            request_insert(
                c,
                pr,
                &req("s1:multi:ko-KR:x", ReqKind::Search, ReqState::Failed, None),
                now,
            )?;
            request_insert(
                c,
                pr,
                &req("d1:tv:5:ko-KR", ReqKind::Tv, ReqState::Failed, None),
                now,
            )?;
            Ok(())
        })
        .unwrap();

    // Act
    let requeued = t.service.retry_failed(PLUGIN).unwrap();
    let again = t.service.retry_failed(PLUGIN).unwrap();
    let report = t.service.clear_cache(PLUGIN).unwrap();

    // Assert
    assert_eq!((requeued, again), (2, 0));
    assert_eq!(
        t.count("SELECT COUNT(*) FROM tmdb_requests WHERE state = 'failed'"),
        0
    );
    assert_eq!(t.service.retry_failed("com.example.nobody").unwrap(), 0);
    assert_eq!(
        (report.entries, report.images),
        (1, 1),
        "상세 캐시 1 + 포스터 이미지 1"
    );
    assert_eq!(report.rows, report.entries + report.images);
}

#[test]
fn t_tmdb_view_06_view_queries_use_primary_keys_and_member_indexes() {
    // Arrange
    let (s, _t) = world();
    let plan = |c: &Connection, sql: &str, binds: usize| -> Vec<String> {
        let mut stmt = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        stmt.query_map(
            rusqlite::params_from_iter(std::iter::repeat_n(1i64, binds)),
            |r| r.get::<_, String>(3),
        )
        .unwrap()
        .map(Result::unwrap)
        .collect()
    };

    // Act / Assert
    s.pool
        .read(|c| {
            let [nodes, local, image] = mam_core::tmdb::service_view::VIEW_SQLS;
            let n = plan(c, nodes, 3);
            assert!(
                n.iter()
                    .any(|l| l.contains("SEARCH n USING INTEGER PRIMARY KEY")),
                "{n:#?}"
            );
            let l = plan(c, local, 4);
            let text = l.join("\n");
            for needle in [
                "idx_pstruct_members_node",
                "idx_pstruct_nodes_parent",
                "SEARCH e USING",
            ] {
                assert!(text.contains(needle), "missing {needle}:\n{text}");
            }
            assert!(
                !text.contains("SCAN e") && !text.contains("SCAN m"),
                "{text}"
            );
            let i = plan(c, image, 2);
            assert!(i.iter().any(|d| d.contains("USING PRIMARY KEY")), "{i:#?}");
            Ok(())
        })
        .unwrap();
}

#[test]
fn t_tmdb_view_07_unlinked_row_is_counted_and_differs_from_no_row() {
    // Arrange: "연결 없음" 판단(unlinked 행) 노드 2개·판단 전(행 없음) 노드 1개·linked 1개
    let (s, t) = world();
    let now = mam_db::Clock::now_ms(&*t.clock);
    let (pr, vr) = (s.pr, s.vr);
    let (u1, u2, none, linked) = (
        s.node(&["u1"]),
        s.node(&["u2"]),
        s.node(&["n"]),
        s.node(&["l"]),
    );
    s.pool
        .write(Priority::High, move |c| {
            link_upsert_auto(c, pr, vr, "u1", LinkState::Unlinked, None, now)?;
            link_upsert_auto(c, pr, vr, "u2", LinkState::Unlinked, None, now)?;
            link_upsert_auto(
                c,
                pr,
                vr,
                "l",
                LinkState::Linked,
                Some((MediaType::Tv, 1)),
                now,
            )?;
            Ok(())
        })
        .unwrap();

    // Act
    let st = t.service.status(PLUGIN, StatusEnv::default()).unwrap();
    let metas = t
        .service
        .node_meta(PLUGIN, PROVIDER, PLUGIN, &[u1, u2, none, linked])
        .unwrap();
    let state = |id: i64| metas.iter().find(|m| m.node_id == id).unwrap().state;

    // Assert — 집계는 행 기준 (행 없는 노드는 세지 않는다)
    assert_eq!(
        (st.counts.linked, st.counts.review, st.counts.unlinked),
        (1, 0, 2)
    );
    assert_eq!(state(u1), MetaState::Unlinked);
    assert_eq!(state(u2), MetaState::Unlinked);
    assert_eq!(state(none), MetaState::None, "no row = 판단 전");
    assert_eq!(state(linked), MetaState::Linked);
}
