//! 분리 이관의 DB 단계 `split_data` (T-tmdb-split-db-01 ~ 03) — 한 트랜잭션 안의 복사·채택·삭제와 표지.
//!
//! 분류: Business rule(동봉 출처만 동의 해제·채택·캐시 복사, 사용자 설치본은 동의 복사만) / Boundary(원본 없음) / Concurrency(표지가 있으면 아무것도 하지 않는다)
//! 실제 SQLite 에 마이그레이션을 적용해 쓴다.

use crate::common::migrated_db;
use mam_db::plugin_registry::{ensure, ensure_provider, lookup};
use mam_db::plugin_settings::{
    self, ALL_PREFIXES, ENABLED, GRANTED, INSTALLED, META_CONSENT, SPLIT_MARKER, delete_plugin,
    get, put,
};
use mam_db::tmdb::split::{SplitPlan, is_split, marker, split_data};
use rusqlite::Connection;

const FROM: &str = "app.velio.series-mapper";
const TO: &str = "app.velio.tmdb";
const AT: i64 = 1_800_000_000_000;

fn plan(bundled: bool, may_enable: bool) -> SplitPlan<'static> {
    SplitPlan {
        from: FROM,
        to: TO,
        now: AT,
        settings_done: true,
        from_is_bundled: bundled,
        may_enable,
    }
}

/// 원본: 동의·허용·켜짐 + 사용자 고정 1·자동 2 + 캐시 1(포스터) + 요청 1. 도착은 설치돼 있다
fn seed(c: &Connection) {
    put(c, INSTALLED, TO, r#"{"version":"1.0.0","installedAt":1}"#).unwrap();
    put(c, GRANTED, TO, "[]").unwrap();
    put(c, META_CONSENT, FROM, r#"{"v":1,"source":"tmdb","at":42}"#).unwrap();
    put(c, GRANTED, FROM, r#"["asset.read.metadata","meta.tmdb"]"#).unwrap();
    put(c, ENABLED, FROM, "true").unwrap();
    let sp = ensure(c, FROM).unwrap();
    let sv = ensure_provider(c, sp, "series").unwrap();
    for (key, origin, id) in [("u", "user", 1), ("a1", "auto", 2), ("a2", "auto", 3)] {
        c.execute(
            "INSERT INTO tmdb_links (plugin_ref, provider_ref, key_path, origin, state, media_type, tmdb_id, updated_at)
             VALUES (?1, ?2, ?3, ?4, 'linked', 'tv', ?5, 1)",
            rusqlite::params![sp, sv, key, origin, id],
        )
        .unwrap();
    }
    c.execute(
        "INSERT INTO tmdb_cache (plugin_ref, cache_key, kind, status, body, poster_image_id, fetched_at, refresh_after, expires_at)
         VALUES (?1, 'd1:tv:2:ko-KR', 'tv', 'ok', '{\"id\":2}', ?2, 10, 20, 30)",
        rusqlite::params![sp, "b".repeat(32)],
    )
    .unwrap();
    c.execute(
        "INSERT INTO tmdb_requests (plugin_ref, request_key, kind, params, state, reason, priority, attempts, next_at, created_at, updated_at)
         VALUES (?1, 'req1', 'search', '{}', 'queued', NULL, 50, 0, 1, 1, 1)",
        [sp],
    )
    .unwrap();
}

fn count(c: &Connection, sql: &str) -> i64 {
    c.query_row(sql, [], |r| r.get(0)).unwrap()
}

#[test]
fn t_tmdb_split_db_01_bundled_source_moves_consent_adopts_auto_links_copies_cache_and_drops_requests_in_one_pass()
 {
    // Arrange
    let db = migrated_db();
    let c = &db.conn;
    seed(c);

    // Act
    let m = split_data(c, &plan(true, true))
        .unwrap()
        .expect("first run");

    // Assert — 표지·요약 값
    assert_eq!(
        (
            m.v, m.consent, m.settings, m.cache, m.adopted, m.enabled, m.at
        ),
        (1, true, true, 1, 2, true, AT)
    );
    assert_eq!(marker(c, FROM).unwrap(), Some(m));
    // 동의는 같은 값으로 도착에, 원본에서는 사라지고 허용에서 meta.tmdb 가 빠진다. 도착은 허용되고 켜졌다
    assert_eq!(
        get(c, META_CONSENT, TO).unwrap().as_deref(),
        Some(r#"{"v":1,"source":"tmdb","at":42}"#)
    );
    assert_eq!(get(c, META_CONSENT, FROM).unwrap(), None);
    assert_eq!(
        get(c, GRANTED, FROM).unwrap().as_deref(),
        Some(r#"["asset.read.metadata"]"#)
    );
    assert_eq!(
        get(c, GRANTED, TO).unwrap().as_deref(),
        Some(r#"["meta.tmdb"]"#)
    );
    assert_eq!(get(c, ENABLED, TO).unwrap().as_deref(), Some("true"));
    // 자동 연결만 채택, 사용자 고정은 NULL
    let dp = lookup(c, TO).unwrap().unwrap();
    assert_eq!(
        count(
            c,
            &format!(
                "SELECT COUNT(*) FROM tmdb_links WHERE enrich_plugin_ref = {dp} AND origin = 'auto'"
            )
        ),
        2
    );
    assert_eq!(
        count(
            c,
            "SELECT COUNT(*) FROM tmdb_links WHERE origin = 'user' AND enrich_plugin_ref IS NULL"
        ),
        1
    );
    // 캐시는 도착으로 복사(포스터 NULL, 시각 유지), 원본은 그대로. 요청은 삭제
    assert_eq!(
        count(
            c,
            &format!(
                "SELECT COUNT(*) FROM tmdb_cache WHERE plugin_ref = {dp} AND poster_image_id IS NULL AND (fetched_at, refresh_after, expires_at) = (10, 20, 30)"
            )
        ),
        1
    );
    assert_eq!(
        count(
            c,
            "SELECT COUNT(*) FROM tmdb_cache WHERE poster_image_id IS NOT NULL"
        ),
        1
    );
    assert_eq!(count(c, "SELECT COUNT(*) FROM tmdb_requests"), 0);
}

#[test]
fn t_tmdb_split_db_02_user_installed_source_only_copies_consent_and_second_run_is_a_no_op() {
    // Arrange
    let db = migrated_db();
    let c = &db.conn;
    seed(c);

    // Act
    let m = split_data(c, &plan(false, true))
        .unwrap()
        .expect("first run");
    let again = split_data(c, &plan(true, true)).unwrap();

    // Assert — 복사만: 원본 동의·허용 유지, 채택·캐시 복사·요청 삭제 없음, 켜지 않는다
    assert_eq!(
        (m.consent, m.enabled, m.adopted, m.cache),
        (true, false, 0, 0)
    );
    assert!(
        get(c, META_CONSENT, FROM).unwrap().is_some()
            && get(c, META_CONSENT, TO).unwrap().is_some()
    );
    assert_eq!(
        get(c, GRANTED, FROM).unwrap().as_deref(),
        Some(r#"["asset.read.metadata","meta.tmdb"]"#)
    );
    assert_eq!(get(c, ENABLED, TO).unwrap(), None);
    assert_eq!(
        count(
            c,
            "SELECT COUNT(*) FROM tmdb_links WHERE enrich_plugin_ref IS NOT NULL"
        ),
        0
    );
    assert_eq!(count(c, "SELECT COUNT(*) FROM tmdb_cache"), 1);
    assert_eq!(count(c, "SELECT COUNT(*) FROM tmdb_requests"), 1);
    // 표지가 있으면 두 번째 호출은 아무것도 하지 않는다 (bundled 로 불러도)
    assert!(again.is_none());
    assert_eq!(
        count(
            c,
            "SELECT COUNT(*) FROM tmdb_links WHERE enrich_plugin_ref IS NOT NULL"
        ),
        0
    );
}

#[test]
fn t_tmdb_split_db_03_missing_source_writes_only_the_marker_which_survives_plugin_removal_and_may_enable_gates_the_enable()
 {
    // Arrange — 원본이 레지스트리에 없다 (동의도 없다)
    let db = migrated_db();
    let c = &db.conn;
    put(c, INSTALLED, TO, r#"{"version":"1.0.0","installedAt":1}"#).unwrap();

    // Act
    let m = split_data(c, &plan(true, true)).unwrap().unwrap();

    // Assert — 0 건 표지만, 원본·도착 레지스트리 행을 만들지 않는다. 표지는 플러그인 제거 정리 뒤에도 남는다
    assert_eq!(
        (m.consent, m.enabled, m.adopted, m.cache),
        (false, false, 0, 0)
    );
    assert_eq!(lookup(c, FROM).unwrap(), None);
    assert_eq!(lookup(c, TO).unwrap(), None);
    assert!(!ALL_PREFIXES.contains(&SPLIT_MARKER));
    delete_plugin(c, FROM).unwrap();
    assert!(is_split(c, FROM).unwrap());
    // 깨진 표지도 "이관함"
    put(c, SPLIT_MARKER, "app.velio.broken", "not json").unwrap();
    assert!(is_split(c, "app.velio.broken").unwrap());
    assert_eq!(marker(c, "app.velio.broken").unwrap(), None);

    // 다른 보강자가 있으면(`may_enable=false`) 동의·켜짐이 모두 있어도 켜지 않는다
    let db2 = migrated_db();
    seed(&db2.conn);
    let m2 = split_data(&db2.conn, &plan(true, false)).unwrap().unwrap();
    assert!(m2.consent && !m2.enabled);
    assert_eq!(plugin_settings::get(&db2.conn, ENABLED, TO).unwrap(), None);
}
