//! TMDB 캐시·연결·시즌/회차 번호 접근 함수 (T-tmdb-db-03, 06, 07).
//!
//! 분류: Business rule (사용자 고정은 자동 갱신이 덮지 않음 / 같은 값은 0행 갱신 / 포스터 id 유지) /
//! Boundary (만료 경계·배치·커서) / Validation (CHECK 위반은 오류로 돌려준다). 실제 SQLite, 시각은 인자로 주입한다.

use crate::common::migrated_db;
use crate::tmdb_support::{HEX_A, HEX_B, ids, node};
use mam_db::tmdb::MediaType::{Movie, Tv};
use mam_db::tmdb::cache::{
    NewCache, cache_delete, cache_expired, cache_get, cache_put, cache_set_poster, poster_refcount,
};
use mam_db::tmdb::links::{
    LinkOrigin, LinkState, depth1_links, link_clear_auto, link_get, link_reset_user, link_set_user,
    link_upsert_auto, linked_page, node_links_for,
};
use mam_db::tmdb::refs::{
    episode_ref_delete, episode_ref_get, episode_ref_upsert, season_ref_delete, season_ref_get,
    season_ref_upsert, season_refs_page,
};

const NOW: i64 = 1_700_000_000_000;

fn ok_cache<'a>(key: &'a str, kind: &'a str, expires_at: i64) -> NewCache<'a> {
    NewCache {
        cache_key: key,
        kind,
        status: "ok",
        body: Some("{\"results\":[]}"),
        fetched_at: NOW,
        refresh_after: NOW,
        expires_at,
    }
}

#[test]
fn t_tmdb_db_06_cache_put_get_keeps_poster_expires_and_deletes() {
    // Arrange
    let db = migrated_db();
    let c = &db.conn;
    let (pr, _) = ids(c, "com.example.a", "tv");
    let (other, _) = ids(c, "com.example.b", "tv");
    assert_eq!(cache_get(c, pr, "d1:tv:1399:ko-KR").unwrap(), None);

    // Act: 쓰기 → 포스터 기록 → 같은 키 다시 쓰기(갱신)
    assert_eq!(
        cache_put(c, pr, &ok_cache("d1:tv:1399:ko-KR", "tv", NOW + 100)).unwrap(),
        1
    );
    assert_eq!(
        cache_set_poster(c, pr, "d1:tv:1399:ko-KR", Some(HEX_A)).unwrap(),
        1
    );
    let refreshed = NewCache {
        fetched_at: NOW + 50,
        refresh_after: NOW + 60,
        expires_at: NOW + 200,
        ..ok_cache("d1:tv:1399:ko-KR", "tv", 0)
    };
    cache_put(c, pr, &refreshed).unwrap();

    // Assert: 갱신해도 포스터 id 유지, 값은 새 값, 다른 플러그인은 못 본다
    let row = cache_get(c, pr, "d1:tv:1399:ko-KR").unwrap().unwrap();
    assert_eq!(
        (row.status.as_str(), row.expires_at, row.fetched_at),
        ("ok", NOW + 200, NOW + 50)
    );
    assert_eq!(row.poster_image_id.as_deref(), Some(HEX_A));
    assert_eq!(cache_get(c, other, "d1:tv:1399:ko-KR").unwrap(), None);
    assert_eq!(poster_refcount(c, pr, HEX_A).unwrap(), 1);
    assert_eq!(poster_refcount(c, pr, HEX_B).unwrap(), 0);
    assert_eq!(poster_refcount(c, other, HEX_A).unwrap(), 0);

    // 실패 경로: 검색 캐시에는 포스터를 못 붙인다(0행), 상태·본문 불일치는 CHECK 오류
    cache_put(c, pr, &ok_cache("s1:tv:abc:ko-KR", "search", NOW + 100)).unwrap();
    assert_eq!(
        cache_set_poster(c, pr, "s1:tv:abc:ko-KR", Some(HEX_B)).unwrap(),
        0
    );
    assert_eq!(
        cache_set_poster(c, pr, "missing-key", Some(HEX_B)).unwrap(),
        0
    );
    let bad = NewCache {
        status: "not_found",
        ..ok_cache("d1:tv:5", "tv", NOW + 100)
    };
    assert!(cache_put(c, pr, &bad).is_err());
    let bad_poster = cache_set_poster(c, pr, "d1:tv:1399:ko-KR", Some("NOT-HEX"));
    assert!(bad_poster.is_err());

    // not_found 캐시 (본문 없음)
    let nf = NewCache {
        status: "not_found",
        body: None,
        refresh_after: NOW - 1,
        ..ok_cache("d1:movie:7", "movie", NOW - 1)
    };
    cache_put(c, pr, &nf).unwrap();
    let nf_row = cache_get(c, pr, "d1:movie:7").unwrap().unwrap();
    assert_eq!((nf_row.status.as_str(), nf_row.body), ("not_found", None));

    // 만료: expires_at <= now 만 (경계 포함), limit 적용, 모든 플러그인
    cache_put(c, other, &ok_cache("d1:tv:9", "tv", NOW)).unwrap();
    let expired = cache_expired(c, NOW, 10).unwrap();
    let keys: Vec<_> = expired
        .iter()
        .map(|e| (e.plugin_ref, e.cache_key.as_str()))
        .collect();
    assert_eq!(keys.len(), 2);
    assert!(keys.contains(&(pr, "d1:movie:7")) && keys.contains(&(other, "d1:tv:9")));
    assert_eq!(cache_expired(c, NOW, 1).unwrap().len(), 1);
    assert!(cache_expired(c, NOW - 2, 10).unwrap().is_empty());

    // 삭제는 멱등
    assert_eq!(cache_delete(c, pr, "d1:movie:7").unwrap(), 1);
    assert_eq!(cache_delete(c, pr, "d1:movie:7").unwrap(), 0);
}

#[test]
fn t_tmdb_db_03_auto_upsert_never_overwrites_user_pin_and_same_value_is_zero_rows() {
    // Arrange
    let db = migrated_db();
    let c = &db.conn;
    let (pr, vr) = ids(c, "com.example.a", "tv");
    let (_, vr2) = ids(c, "com.example.a", "movies");
    let up = |state, target, now| link_upsert_auto(c, pr, vr, "show", state, target, now);

    // Act + Assert: 새 행 1, 같은 값 0(updated_at 불변), 값이 바뀌면 1
    assert_eq!(up(LinkState::Linked, Some((Tv, 1399)), NOW).unwrap(), 1);
    assert_eq!(up(LinkState::Linked, Some((Tv, 1399)), NOW + 5).unwrap(), 0);
    assert_eq!(
        link_get(c, pr, vr, "show").unwrap().unwrap().updated_at,
        NOW
    );
    assert_eq!(up(LinkState::Review, Some((Tv, 1399)), NOW + 6).unwrap(), 1);
    assert_eq!(up(LinkState::Unlinked, None, NOW + 7).unwrap(), 1);
    assert_eq!(up(LinkState::Unlinked, None, NOW + 8).unwrap(), 0);
    assert_eq!(
        up(LinkState::Linked, Some((Movie, 603)), NOW + 9).unwrap(),
        1
    );
    let row = link_get(c, pr, vr, "show").unwrap().unwrap();
    assert_eq!(
        (row.origin, row.state, row.target),
        (LinkOrigin::Auto, LinkState::Linked, Some((Movie, 603)))
    );

    // 사용자 고정이 자동 갱신·자동 삭제를 견딘다 (재처리 시나리오)
    assert_eq!(
        link_set_user(c, pr, vr, "show", Some((Tv, 1399)), NOW + 10).unwrap(),
        1
    );
    for state_target in [
        (LinkState::Linked, Some((Movie, 603))),
        (LinkState::Review, Some((Tv, 1))),
        (LinkState::Unlinked, None),
    ] {
        assert_eq!(up(state_target.0, state_target.1, NOW + 11).unwrap(), 0);
    }
    assert_eq!(link_clear_auto(c, pr, vr, "show").unwrap(), 0);
    let pinned = link_get(c, pr, vr, "show").unwrap().unwrap();
    assert_eq!(
        (
            pinned.origin,
            pinned.state,
            pinned.target,
            pinned.updated_at
        ),
        (
            LinkOrigin::User,
            LinkState::Linked,
            Some((Tv, 1399)),
            NOW + 10
        )
    );

    // 다른 provider 의 같은 key_path 는 독립이다
    assert_eq!(
        link_upsert_auto(c, pr, vr2, "show", LinkState::Linked, Some((Movie, 5)), NOW).unwrap(),
        1
    );
    assert_eq!(
        link_get(c, pr, vr, "show").unwrap().unwrap().target,
        Some((Tv, 1399))
    );

    // 사용자가 "연결 없음" 으로 고정 → 여전히 user, 자동이 덮지 않는다
    link_set_user(c, pr, vr, "show", None, NOW + 20).unwrap();
    let none = link_get(c, pr, vr, "show").unwrap().unwrap();
    assert_eq!(
        (none.origin, none.state, none.target),
        (LinkOrigin::User, LinkState::Unlinked, None)
    );
    assert_eq!(up(LinkState::Linked, Some((Tv, 2)), NOW + 21).unwrap(), 0);

    // 고정 해제: user 행만 지운다. 이후 자동이 다시 쓴다. auto 행에는 reset 이 0
    assert_eq!(link_reset_user(c, pr, vr, "show").unwrap(), 1);
    assert_eq!(link_get(c, pr, vr, "show").unwrap(), None);
    assert_eq!(link_reset_user(c, pr, vr, "show").unwrap(), 0);
    assert_eq!(up(LinkState::Linked, Some((Tv, 2)), NOW + 30).unwrap(), 1);
    assert_eq!(
        link_reset_user(c, pr, vr, "show").unwrap(),
        0,
        "auto row untouched by reset_user"
    );
    assert_eq!(link_clear_auto(c, pr, vr, "show").unwrap(), 1);

    // 실패 경로: unlinked 인데 대상이 있거나 linked 인데 대상이 없으면 CHECK 오류, key_path 에 U+001F 도 거부
    assert!(up(LinkState::Unlinked, Some((Tv, 1)), NOW).is_err());
    assert!(up(LinkState::Linked, None, NOW).is_err());
    assert!(
        link_upsert_auto(c, pr, vr, "a\u{1f}b", LinkState::Linked, Some((Tv, 1)), NOW).is_err()
    );
    assert!(link_upsert_auto(c, pr, vr, "k", LinkState::Linked, Some((Tv, 0)), NOW).is_err());
    assert_eq!(
        link_get(c, pr, vr, "k").unwrap(),
        None,
        "failed writes leave nothing"
    );
}

#[test]
fn t_tmdb_db_07_node_links_depth1_and_linked_paging_follow_key_path() {
    // Arrange: 1단 노드 a·b·c, 2단 노드 a/s1, 다른 provider 의 같은 key
    let db = migrated_db();
    let c = &db.conn;
    let (pr, vr) = ids(c, "com.example.a", "tv");
    let (_, vr2) = ids(c, "com.example.a", "movies");
    let (na, nb, nc) = (
        node(c, pr, vr, "a", None),
        node(c, pr, vr, "b", None),
        node(c, pr, vr, "c", None),
    );
    let ns = node(c, pr, vr, "a\u{1f}s1", Some(na));
    node(c, pr, vr2, "a", None);
    link_upsert_auto(c, pr, vr, "a", LinkState::Linked, Some((Tv, 1399)), NOW).unwrap();
    link_set_user(c, pr, vr, "c", Some((Movie, 603)), NOW).unwrap();
    link_upsert_auto(c, pr, vr2, "a", LinkState::Linked, Some((Movie, 9)), NOW).unwrap();

    // Act
    let links = node_links_for(c, &[na, nb, nc, ns, 9_999]).unwrap();
    let by_id = |id: i64| links.iter().find(|l| l.node_id == id).copied();
    let depth1 = depth1_links(c, pr, vr).unwrap();

    // Assert: 존재하지 않는 노드는 결과에 없고, 연결 없는 노드는 None, 2단 노드는 연결 행이 없다
    assert_eq!(links.len(), 4);
    assert_eq!(by_id(na).unwrap().target, Some((Tv, 1399)));
    assert_eq!(by_id(nb).unwrap().origin, None);
    assert_eq!(by_id(nc).unwrap().origin, Some(LinkOrigin::User));
    assert_eq!(by_id(ns).unwrap().state, None);
    assert!(node_links_for(c, &[]).unwrap().is_empty());
    // 1단 노드만, 이 provider 의 것만
    let keys: Vec<_> = depth1.iter().map(|d| d.key_path.as_str()).collect();
    assert_eq!(depth1.len(), 3);
    for k in ["a", "b", "c"] {
        assert!(keys.contains(&k), "{k}");
    }
    assert_eq!(
        depth1
            .iter()
            .find(|d| d.key_path == "a")
            .unwrap()
            .link
            .target,
        Some((Tv, 1399))
    );
    assert_eq!(
        depth1
            .iter()
            .find(|d| d.key_path == "b")
            .unwrap()
            .link
            .state,
        None
    );

    // linked 연결 페이지: provider·key 순서, 커서로 이어 읽기, 다른 플러그인 제외
    link_upsert_auto(c, pr, vr, "d", LinkState::Review, Some((Tv, 2)), NOW).unwrap(); // review 는 제외
    link_upsert_auto(c, pr, vr, "e", LinkState::Linked, Some((Tv, 3)), NOW).unwrap();
    let p1 = linked_page(c, pr, None, 2).unwrap();
    assert_eq!(
        p1.iter().map(|t| t.key_path.as_str()).collect::<Vec<_>>(),
        ["a", "c"]
    );
    let last = p1.last().unwrap();
    let p2 = linked_page(c, pr, Some((last.provider_ref, &last.key_path)), 2).unwrap();
    assert_eq!(
        p2.iter().map(|t| t.key_path.as_str()).collect::<Vec<_>>(),
        ["e", "a"]
    );
    assert_eq!(
        (p2[1].provider_ref, p2[1].media_type, p2[1].tmdb_id),
        (vr2, Movie, 9)
    );
    let (other, _) = ids(c, "com.example.b", "tv");
    assert!(linked_page(c, other, None, 10).unwrap().is_empty());
}

#[test]
fn t_tmdb_db_08_season_and_episode_refs_upsert_is_idempotent() {
    // Arrange
    let db = migrated_db();
    let c = &db.conn;
    let (pr, vr) = ids(c, "com.example.a", "tv");
    let a1 = crate::common::insert_asset(c);

    // Act + Assert: 시즌 — 같은 값 0행, 바뀌면 1행, 삭제 멱등
    assert_eq!(
        season_ref_upsert(c, pr, vr, "a\u{1f}s1", 1, NOW).unwrap(),
        1
    );
    assert_eq!(
        season_ref_upsert(c, pr, vr, "a\u{1f}s1", 1, NOW + 1).unwrap(),
        0
    );
    assert_eq!(
        season_ref_upsert(c, pr, vr, "a\u{1f}s1", 2, NOW + 2).unwrap(),
        1
    );
    assert_eq!(season_ref_get(c, pr, vr, "a\u{1f}s1").unwrap(), Some(2));
    assert_eq!(season_ref_get(c, pr, vr, "nope").unwrap(), None);
    season_ref_upsert(c, pr, vr, "b\u{1f}s0", 0, NOW).unwrap();
    let page = season_refs_page(c, pr, None, 1).unwrap();
    assert_eq!(
        (page[0].key_path.as_str(), page[0].season),
        ("a\u{1f}s1", 2)
    );
    let next = season_refs_page(c, pr, Some((page[0].provider_ref, &page[0].key_path)), 5).unwrap();
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].season, 0);
    assert_eq!(season_ref_delete(c, pr, vr, "a\u{1f}s1").unwrap(), 1);
    assert_eq!(season_ref_delete(c, pr, vr, "a\u{1f}s1").unwrap(), 0);
    assert!(season_ref_upsert(c, pr, vr, "x", 1001, NOW).is_err());

    // 회차 — (시즌, 회차) 가 같으면 0행, episode NULL ↔ 값 변경 감지
    assert_eq!(
        episode_ref_upsert(c, pr, vr, a1, 1, Some(3), NOW).unwrap(),
        1
    );
    assert_eq!(
        episode_ref_upsert(c, pr, vr, a1, 1, Some(3), NOW + 1).unwrap(),
        0
    );
    assert_eq!(
        episode_ref_upsert(c, pr, vr, a1, 1, None, NOW + 2).unwrap(),
        1
    );
    assert_eq!(
        episode_ref_upsert(c, pr, vr, a1, 1, None, NOW + 3).unwrap(),
        0,
        "NULL episode equals NULL"
    );
    assert_eq!(episode_ref_get(c, pr, vr, a1).unwrap(), Some((1, None)));
    assert_eq!(episode_ref_delete(c, pr, vr, a1).unwrap(), 1);
    assert_eq!(episode_ref_delete(c, pr, vr, a1).unwrap(), 0);
    assert_eq!(episode_ref_get(c, pr, vr, a1).unwrap(), None);
    assert!(episode_ref_upsert(c, pr, vr, a1, 1, Some(10_001), NOW).is_err());
    assert!(
        episode_ref_upsert(c, pr, vr, 999_999, 1, None, NOW).is_err(),
        "unknown asset violates FK"
    );
}
