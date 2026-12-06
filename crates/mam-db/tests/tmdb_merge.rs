//! 은퇴한 플러그인의 `tmdb_links` 이관 (T-tmdb-merge-01..06) — 스키마 변경 없는 복사 단계의 DB 부분.
//!
//! 분류: Happy (복사·표지·건수) / Business rule (사용자 고정 우선·원본 유지·파생 데이터 미복사) / Boundary (원본 없음·provider 없음·빈 원본) /
//! Concurrency (같은 이관 재실행은 행을 바꾸지 않는다). 실제 SQLite 에 마이그레이션을 적용해 쓴다.

use crate::common::migrated_db;
use crate::tmdb_support::{counts, ids};
use mam_db::plugin_registry::{ensure, lookup};
use mam_db::plugin_settings::{self, ALL_PREFIXES, MERGED};
use mam_db::tmdb::MediaType::{Movie, Tv};
use mam_db::tmdb::links::{LinkOrigin, LinkState, link_get, link_set_user, link_upsert_auto};
use mam_db::tmdb::merge::{is_merged, mark_settings, marker, merge_links};
use rusqlite::Connection;

const FROM: &str = "app.velio.tmdb-mapper";
const INTO: &str = "app.velio.series-mapper";
const NOW: i64 = 1_700_000_000_000;
const MERGE_AT: i64 = 1_800_000_000_000;

fn all_links(c: &Connection, plugin: &str) -> Vec<(String, String, String, Option<i64>)> {
    let pr = lookup(c, plugin).unwrap().unwrap();
    c.prepare(
        "SELECT key_path, origin, state, tmdb_id FROM tmdb_links WHERE plugin_ref = ?1 ORDER BY key_path",
    )
    .unwrap()
    .query_map([pr], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

#[test]
fn t_tmdb_merge_01_copies_all_link_kinds_keeps_the_source_and_skips_derived_tables() {
    // Arrange — 원본: auto linked·auto review·auto unlinked·user linked·user unlinked + 파생 데이터
    let db = migrated_db();
    let c = &db.conn;
    let (sp, sv) = ids(c, FROM, "series");
    link_upsert_auto(c, sp, sv, "a-linked", LinkState::Linked, Some((Tv, 1)), NOW).unwrap();
    link_upsert_auto(
        c,
        sp,
        sv,
        "a-review",
        LinkState::Review,
        Some((Movie, 2)),
        NOW,
    )
    .unwrap();
    link_upsert_auto(c, sp, sv, "a-none", LinkState::Unlinked, None, NOW).unwrap();
    link_set_user(c, sp, sv, "u-linked", Some((Tv, 3)), NOW).unwrap();
    link_set_user(c, sp, sv, "u-none", None, NOW).unwrap();
    c.execute(
        "INSERT INTO tmdb_cache (plugin_ref, cache_key, kind, status, body, fetched_at, refresh_after, expires_at)
         VALUES (?1, 'd1:tv:1', 'tv', 'ok', '{}', 1, 1, 1)",
        [sp],
    )
    .unwrap();
    c.execute(
        "INSERT INTO tmdb_season_refs (plugin_ref, provider_ref, key_path, season, updated_at) VALUES (?1, ?2, 'a-linked', 1, 1)",
        (sp, sv),
    )
    .unwrap();
    let before_src = all_links(c, FROM);
    assert_eq!(lookup(c, INTO).unwrap(), None);

    // Act
    let tx_result = {
        let tx = c.unchecked_transaction().unwrap();
        let r = merge_links(&tx, FROM, INTO, "series", MERGE_AT).unwrap();
        tx.commit().unwrap();
        r
    };

    // Assert — 전부 복사(원본 시각 유지), 원본 행 그대로, 파생 데이터는 복사 안 함
    assert!(tx_result.source_present);
    assert_eq!(tx_result.copied, 5);
    assert_eq!(all_links(c, INTO), before_src);
    assert_eq!(all_links(c, FROM), before_src, "원본 행은 지우지 않는다");
    let dp = lookup(c, INTO).unwrap().unwrap();
    let dv = mam_db::plugin_registry::lookup_provider(c, dp, "series")
        .unwrap()
        .unwrap();
    let copied = link_get(c, dp, dv, "u-linked").unwrap().unwrap();
    assert_eq!(
        (copied.origin, copied.state, copied.updated_at),
        (LinkOrigin::User, LinkState::Linked, NOW)
    );
    let [cache, requests, waiters, _links, seasons, episodes, images] = counts(c, dp);
    assert_eq!(
        [cache, requests, waiters, seasons, episodes, images],
        [0; 6],
        "캐시·요청·대기·시즌/회차·이미지는 복사하지 않는다"
    );
    // 표지 — linked 는 a-linked + u-linked
    let m = marker(c, FROM).unwrap().unwrap();
    assert_eq!(
        (m.into.as_str(), m.at, m.links, m.settings),
        (INTO, MERGE_AT, 2, false)
    );
    assert!(is_merged(c, FROM).unwrap());
}

#[test]
fn t_tmdb_merge_02_user_pin_beats_auto_in_both_directions_and_other_conflicts_keep_the_destination()
{
    // Arrange — 같은 key_path 가 양쪽에 있다
    let db = migrated_db();
    let c = &db.conn;
    let (sp, sv) = ids(c, FROM, "series");
    let (dp, dv) = ids(c, INTO, "series");
    // (키, 원본, 도착) — 원본 값 1xx / 도착 값 2xx
    link_set_user(c, sp, sv, "src-user-dst-auto", Some((Tv, 101)), NOW).unwrap();
    link_upsert_auto(
        c,
        dp,
        dv,
        "src-user-dst-auto",
        LinkState::Linked,
        Some((Tv, 201)),
        NOW,
    )
    .unwrap();
    link_upsert_auto(
        c,
        sp,
        sv,
        "src-auto-dst-user",
        LinkState::Linked,
        Some((Tv, 102)),
        NOW,
    )
    .unwrap();
    link_set_user(c, dp, dv, "src-auto-dst-user", Some((Tv, 202)), NOW).unwrap();
    link_upsert_auto(
        c,
        sp,
        sv,
        "both-auto",
        LinkState::Linked,
        Some((Tv, 103)),
        NOW,
    )
    .unwrap();
    link_upsert_auto(
        c,
        dp,
        dv,
        "both-auto",
        LinkState::Linked,
        Some((Tv, 203)),
        NOW,
    )
    .unwrap();
    link_set_user(c, sp, sv, "both-user", Some((Tv, 104)), NOW).unwrap();
    link_set_user(c, dp, dv, "both-user", Some((Tv, 204)), NOW).unwrap();

    // Act
    let r = merge_links(c, FROM, INTO, "series", MERGE_AT).unwrap();

    // Assert
    let id_of = |key: &str| {
        let l = link_get(c, dp, dv, key).unwrap().unwrap();
        (l.origin, l.target.map(|t| t.1))
    };
    assert_eq!(
        id_of("src-user-dst-auto"),
        (LinkOrigin::User, Some(101)),
        "사용자 고정이 도착의 자동을 이긴다"
    );
    assert_eq!(
        id_of("src-auto-dst-user"),
        (LinkOrigin::User, Some(202)),
        "자동은 도착의 사용자 고정을 못 이긴다"
    );
    assert_eq!(
        id_of("both-auto"),
        (LinkOrigin::Auto, Some(203)),
        "자동끼리는 도착 유지"
    );
    assert_eq!(
        id_of("both-user"),
        (LinkOrigin::User, Some(204)),
        "사용자끼리는 도착 유지"
    );
    assert_eq!(r.copied, 1, "바뀐 행은 사용자 고정이 자동을 덮은 1건뿐");
}

#[test]
fn t_tmdb_merge_03_rerunning_the_same_copy_changes_nothing() {
    // Arrange
    let db = migrated_db();
    let c = &db.conn;
    let (sp, sv) = ids(c, FROM, "series");
    link_upsert_auto(c, sp, sv, "a", LinkState::Linked, Some((Tv, 1)), NOW).unwrap();
    link_set_user(c, sp, sv, "u", Some((Tv, 2)), NOW).unwrap();
    merge_links(c, FROM, INTO, "series", MERGE_AT).unwrap();
    let after_first = all_links(c, INTO);

    // Act
    let second = merge_links(c, FROM, INTO, "series", MERGE_AT + 1).unwrap();

    // Assert
    assert_eq!(second.copied, 0);
    assert_eq!(all_links(c, INTO), after_first);
}

#[test]
fn t_tmdb_merge_04_missing_source_writes_the_marker_only_and_never_creates_registry_rows() {
    // Arrange — 레지스트리에 원본이 없다
    let db = migrated_db();
    let c = &db.conn;
    let plugins_before: i64 = c
        .query_row("SELECT COUNT(*) FROM plugins", [], |r| r.get(0))
        .unwrap();

    // Act
    let r = merge_links(c, FROM, INTO, "series", MERGE_AT).unwrap();

    // Assert
    assert!(!r.source_present);
    assert_eq!((r.copied, r.marker.links), (0, 0));
    assert!(is_merged(c, FROM).unwrap());
    let plugins_after: i64 = c
        .query_row("SELECT COUNT(*) FROM plugins", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        plugins_after, plugins_before,
        "읽기 경로(lookup)는 행을 만들지 않고 도착도 발급하지 않는다"
    );
    assert_eq!(lookup(c, INTO).unwrap(), None);
}

#[test]
fn t_tmdb_merge_05_source_without_the_series_provider_or_without_rows_is_marker_only() {
    // Arrange — 원본 플러그인은 있으나 provider 가 다르다 / 다른 DB 의 원본은 provider 만 있고 행이 없다
    let db = migrated_db();
    let c = &db.conn;
    ensure(c, FROM).unwrap();
    let other = migrated_db();
    ids(&other.conn, FROM, "series");

    // Act
    let no_provider = merge_links(c, FROM, INTO, "series", MERGE_AT).unwrap();
    let no_rows = merge_links(&other.conn, FROM, INTO, "series", MERGE_AT).unwrap();

    // Assert
    assert!(!no_provider.source_present);
    assert_eq!(no_provider.copied, 0);
    assert!(no_rows.source_present);
    assert_eq!((no_rows.copied, no_rows.marker.links), (0, 0));
}

#[test]
fn t_tmdb_merge_06_marker_survives_plugin_removal_and_settings_flag_is_updated_in_place() {
    // Arrange
    let db = migrated_db();
    let c = &db.conn;
    merge_links(c, FROM, INTO, "series", MERGE_AT).unwrap();

    // Act
    mark_settings(c, FROM, true).unwrap();
    plugin_settings::delete_plugin(c, FROM).unwrap();
    mark_settings(c, "app.velio.no-marker", true).unwrap(); // 표지 없음 -> 아무 일도 없다

    // Assert
    let m = marker(c, FROM).unwrap().unwrap();
    assert!(m.settings);
    assert_eq!(
        (m.into.as_str(), m.at),
        (INTO, MERGE_AT),
        "나머지 필드는 그대로"
    );
    assert!(
        !ALL_PREFIXES.contains(&MERGED),
        "표지 접두어는 제거 정리 대상이 아니다"
    );
    assert!(
        is_merged(c, FROM).unwrap(),
        "플러그인 행 삭제 뒤에도 표지가 남는다"
    );
    assert!(!is_merged(c, "app.velio.no-marker").unwrap());
    // 값이 깨진 표지도 "이관함" — 다시 복사하지 않는다
    plugin_settings::put(c, MERGED, "app.velio.broken", "not json").unwrap();
    assert!(is_merged(c, "app.velio.broken").unwrap());
    assert_eq!(marker(c, "app.velio.broken").unwrap(), None);
}
