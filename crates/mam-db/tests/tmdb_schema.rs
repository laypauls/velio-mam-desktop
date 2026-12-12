//! TMDB 표 스키마 (V38) — 업그레이드·제약·CASCADE (T-tmdb-db-01, 02, 05).
//!
//! 분류: Happy (V37 데이터 DB 업그레이드, 기존 행 불변) / Validation (CHECK 위반 — 각 위반은 양성 대조군과 쌍) /
//! Business rule (자산 삭제 CASCADE). 실제 SQLite 에 마이그레이션을 적용해 쓴다.

use crate::common::{FixedClock, T0, count, insert_asset, migrated_db, seed_kv};
use crate::tmdb_support::{db_upto, ids, n};
use mam_db::{latest_version, migrate};
use rusqlite::Connection;

fn dump(conn: &Connection, table: &str) -> Vec<String> {
    let mut stmt = conn.prepare(&format!("SELECT * FROM {table}")).unwrap();
    let cols = stmt.column_count();
    stmt.query_map([], |r| {
        Ok((0..cols)
            .map(|i| format!("{:?}", r.get_ref(i).unwrap()))
            .collect::<Vec<_>>()
            .join("|"))
    })
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

#[test]
fn t_tmdb_db_01_v38_upgrades_v37_data_db_keeping_rows_and_empty_db_matches() {
    // Arrange: V37 DB 에 기존 플러그인 행·이미지 행
    let mut db = db_upto(37);
    let asset = insert_asset(&db.conn);
    seed_kv(&db.conn, "com.example.a", Some(asset), "k");
    let (pr, _) = ids(&db.conn, "com.example.a", "tv");
    db.conn
        .execute(
            "INSERT INTO plugin_images (plugin_ref, image_id, source, source_ref, bytes, width, height, fetched_at, last_used_at)
             VALUES (?1, '0123456789abcdef0123456789abcdef', 'tmdb', 'w342/a.jpg', 10, 1, 1, ?2, ?2)",
            (pr, T0),
        )
        .unwrap();
    let before: Vec<_> = [
        "plugin_kv",
        "plugins",
        "plugin_providers",
        "plugin_images",
        "media_assets",
    ]
    .iter()
    .map(|t| dump(&db.conn, t))
    .collect();

    // Act
    let report = migrate(&mut db.conn, &db.backup_dir, &FixedClock(T0 + 1)).unwrap();

    // Assert: V38 만 적용, 기존 행 불변, 여섯 표는 STRICT·WITHOUT ROWID·빈 표, FK 위반 0
    assert_eq!(report.applied, vec![38, 39, 40, 41]);
    assert_eq!(latest_version(), 41);
    let after: Vec<_> = [
        "plugin_kv",
        "plugins",
        "plugin_providers",
        "plugin_images",
        "media_assets",
    ]
    .iter()
    .map(|t| dump(&db.conn, t))
    .collect();
    assert_eq!(before, after);
    for t in [
        "tmdb_cache",
        "tmdb_links",
        "tmdb_season_refs",
        "tmdb_episode_refs",
        "tmdb_requests",
        "tmdb_waiters",
    ] {
        let (strict, without_rowid): (bool, bool) = db
            .conn
            .query_row("SELECT strict, wr FROM pragma_table_list(?1)", [t], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert!(strict && without_rowid, "{t} must be STRICT, WITHOUT ROWID");
        assert_eq!(n(&db.conn, &format!("SELECT COUNT(*) FROM {t}")), 0);
    }
    assert_eq!(
        count(&db.conn, "SELECT COUNT(*) FROM pragma_foreign_key_check"),
        0
    );
    // 재적용은 멱등, 빈 DB 도 같은 스키마
    assert!(
        migrate(&mut db.conn, &db.backup_dir, &FixedClock(T0 + 2))
            .unwrap()
            .applied
            .is_empty()
    );
    let fresh = migrated_db();
    let schema = |c: &Connection| {
        dump(
            c,
            "(SELECT name, sql FROM sqlite_master WHERE name LIKE 'tmdb_%' OR name LIKE 'idx_tmdb_%' ORDER BY name)",
        )
    };
    assert_eq!(schema(&fresh.conn), schema(&db.conn));
    assert_eq!(
        count(&fresh.conn, "SELECT COUNT(*) FROM search_outbox"),
        0,
        "no outbox use"
    );
}

/// 위반 SQL 이 **CHECK 제약**으로 거부되는지 (FK·NOT NULL 로 거부되면 시험이 틀린 것이다)
fn assert_check_violation(conn: &Connection, label: &str, sql: &str) {
    let err = conn.execute(sql, []).expect_err(label).to_string();
    assert!(err.contains("CHECK constraint failed"), "{label}: {err}");
}

fn link(extra_cols: &str) -> String {
    // (origin, state, media_type, tmdb_id) 를 시험마다 바꾼다
    format!(
        "INSERT INTO tmdb_links (plugin_ref, provider_ref, key_path, origin, state, media_type, tmdb_id, updated_at) VALUES (1, 1, {extra_cols}, 0)"
    )
}

#[test]
fn t_tmdb_db_02_check_constraints_reject_inconsistent_rows() {
    // Arrange: plugin_ref 1·provider_ref 1 (FK 만족), 양성 대조군이 먼저 들어간다
    let db = migrated_db();
    let c = &db.conn;
    assert_eq!(ids(c, "com.example.a", "tv"), (1, 1));
    let cache = |vals: &str| {
        format!(
            "INSERT INTO tmdb_cache (plugin_ref, cache_key, kind, status, body, poster_image_id, fetched_at, refresh_after, expires_at) VALUES (1, {vals})"
        )
    };
    let req = |vals: &str| {
        format!(
            "INSERT INTO tmdb_requests (plugin_ref, request_key, kind, params, state, reason, priority, attempts, next_at, last_error, created_at, updated_at) VALUES (1, {vals})"
        )
    };

    // Act + Assert (양성): 올바른 행은 들어간다
    c.execute(&link("'k1', 'auto', 'linked', 'tv', 1399"), [])
        .unwrap();
    c.execute(&link("'k2', 'auto', 'unlinked', NULL, NULL"), [])
        .unwrap();
    c.execute(&link("'k3', 'user', 'unlinked', NULL, NULL"), [])
        .unwrap();
    c.execute(
        &cache("'d1:tv:1', 'tv', 'ok', '{}', '0123456789abcdef0123456789abcdef', 0, 1, 2"),
        [],
    )
    .unwrap();
    c.execute(
        &cache("'s1:tv:x', 'search', 'not_found', NULL, NULL, 0, 1, 2"),
        [],
    )
    .unwrap();
    c.execute(
        &req("'rq1', 'tv', '{}', 'deferred', 'settle', 50, 0, 0, NULL, 0, 0"),
        [],
    )
    .unwrap();
    c.execute(
        &req("'rq2', 'tv', '{}', 'queued', NULL, 50, 0, 0, 'timeout', 0, 0"),
        [],
    )
    .unwrap();
    c.execute(
        "INSERT INTO tmdb_season_refs VALUES (1, 1, 'k1', 1000, 0)",
        [],
    )
    .unwrap();

    // Assert (음성): 연결
    let bad = [
        (
            "linked + id NULL",
            link("'b1', 'auto', 'linked', NULL, NULL"),
        ),
        (
            "linked + type 만",
            link("'b2', 'auto', 'linked', 'tv', NULL"),
        ),
        ("unlinked + id", link("'b3', 'auto', 'unlinked', 'tv', 5")),
        ("user + review", link("'b4', 'user', 'review', 'tv', 5")),
        (
            "key_path 에 U+001F",
            link("'a' || char(31) || 'b', 'auto', 'linked', 'tv', 5"),
        ),
        ("빈 key_path", link("'', 'auto', 'linked', 'tv', 5")),
        ("tmdb_id 0", link("'b5', 'auto', 'linked', 'tv', 0")),
        (
            "tmdb_id 2^31",
            link("'b6', 'auto', 'linked', 'tv', 2147483648"),
        ),
        (
            "media_type person",
            link("'b7', 'auto', 'linked', 'person', 5"),
        ),
        // 캐시
        (
            "body 비 JSON",
            cache("'d1:tv:2', 'tv', 'ok', 'not json', NULL, 0, 1, 2"),
        ),
        (
            "ok + body NULL",
            cache("'d1:tv:3', 'tv', 'ok', NULL, NULL, 0, 1, 2"),
        ),
        (
            "not_found + body",
            cache("'d1:tv:4', 'tv', 'not_found', '{}', NULL, 0, 1, 2"),
        ),
        (
            "포스터 대문자 hex",
            cache("'d1:tv:5', 'tv', 'ok', '{}', '0123456789ABCDEF0123456789ABCDEF', 0, 1, 2"),
        ),
        (
            "포스터 길이 31",
            cache("'d1:tv:6', 'tv', 'ok', '{}', '0123456789abcdef0123456789abcde', 0, 1, 2"),
        ),
        (
            "search 에 포스터",
            cache("'s1:tv:y', 'search', 'ok', '{}', '0123456789abcdef0123456789abcdef', 0, 1, 2"),
        ),
        (
            "refresh_after > expires_at",
            cache("'d1:tv:7', 'tv', 'ok', '{}', NULL, 0, 3, 2"),
        ),
        (
            "kind person",
            cache("'d1:tv:8', 'person', 'ok', '{}', NULL, 0, 1, 2"),
        ),
        ("키 2자", cache("'ab', 'tv', 'ok', '{}', NULL, 0, 1, 2")),
        // 요청
        (
            "deferred 이유 없음",
            req("'qq1', 'tv', '{}', 'deferred', NULL, 50, 0, 0, NULL, 0, 0"),
        ),
        (
            "queued 이유 있음",
            req("'qq2', 'tv', '{}', 'queued', 'gate', 50, 0, 0, NULL, 0, 0"),
        ),
        (
            "params 비 JSON",
            req("'qq3', 'tv', 'x', 'queued', NULL, 50, 0, 0, NULL, 0, 0"),
        ),
        (
            "priority 101",
            req("'qq4', 'tv', '{}', 'queued', NULL, 101, 0, 0, NULL, 0, 0"),
        ),
        (
            "attempts -1",
            req("'qq5', 'tv', '{}', 'queued', NULL, 50, -1, 0, NULL, 0, 0"),
        ),
        (
            "last_error 모름",
            req("'qq6', 'tv', '{}', 'queued', NULL, 50, 0, 0, 'boom', 0, 0"),
        ),
        (
            "state done",
            req("'qq7', 'tv', '{}', 'done', NULL, 50, 0, 0, NULL, 0, 0"),
        ),
        // 시즌·회차
        (
            "season 1001",
            "INSERT INTO tmdb_season_refs VALUES (1, 1, 'k9', 1001, 0)".into(),
        ),
        (
            "season -1",
            "INSERT INTO tmdb_season_refs VALUES (1, 1, 'k9', -1, 0)".into(),
        ),
    ];
    for (label, sql) in &bad {
        assert_check_violation(c, label, sql);
    }
    let asset = insert_asset(c);
    for (label, sql) in [
        (
            "episode season 1001",
            format!("INSERT INTO tmdb_episode_refs VALUES (1, 1, {asset}, 1001, 1, 0)"),
        ),
        (
            "episode 10001",
            format!("INSERT INTO tmdb_episode_refs VALUES (1, 1, {asset}, 1, 10001, 0)"),
        ),
    ] {
        assert_check_violation(c, label, &sql);
    }
    // 양성: 경계값
    c.execute(
        &format!("INSERT INTO tmdb_episode_refs VALUES (1, 1, {asset}, 0, 10000, 0)"),
        [],
    )
    .unwrap();
    // 레지스트리에 없는 plugin_ref 는 FK 가 거부한다
    assert!(c.execute("INSERT INTO tmdb_cache (plugin_ref, cache_key, kind, status, body, fetched_at, refresh_after, expires_at) VALUES (99, 'd1:tv:9', 'tv', 'ok', '{}', 0, 1, 2)", []).is_err());
}

#[test]
fn t_tmdb_db_05_asset_delete_cascades_episode_refs_and_waiters_only() {
    // Arrange
    let db = migrated_db();
    let c = &db.conn;
    let (pr, vr) = ids(c, "com.example.a", "tv");
    let (a1, a2) = (insert_asset(c), insert_asset(c));
    for a in [a1, a2] {
        c.execute(
            "INSERT INTO tmdb_episode_refs VALUES (?1, ?2, ?3, 1, 1, 0)",
            (pr, vr, a),
        )
        .unwrap();
        c.execute(
            "INSERT INTO tmdb_waiters VALUES (?1, 's1:tv:x', ?2, 0)",
            (pr, a),
        )
        .unwrap();
    }
    c.execute(
        "INSERT INTO tmdb_links (plugin_ref, provider_ref, key_path, origin, state, media_type, tmdb_id, updated_at) VALUES (?1, ?2, 'k', 'auto', 'linked', 'tv', 5, 0)",
        (pr, vr),
    )
    .unwrap();
    c.execute("INSERT INTO tmdb_requests VALUES (?1, 's1:tv:x', 'search', '{}', 'queued', NULL, 50, 0, 0, NULL, 0, 0)", [pr]).unwrap();

    // Act
    c.execute("DELETE FROM media_assets WHERE asset_id = ?1", [a1])
        .unwrap();

    // Assert: 삭제한 자산의 행만 사라지고 나머지(다른 자산·연결·요청)는 유지
    assert_eq!(n(c, "SELECT COUNT(*) FROM tmdb_episode_refs"), 1);
    assert_eq!(n(c, "SELECT COUNT(*) FROM tmdb_waiters"), 1);
    assert_eq!(
        n(
            c,
            &format!("SELECT COUNT(*) FROM tmdb_waiters WHERE asset_id = {a2}")
        ),
        1
    );
    assert_eq!(n(c, "SELECT COUNT(*) FROM tmdb_links"), 1);
    assert_eq!(n(c, "SELECT COUNT(*) FROM tmdb_requests"), 1);
    assert_eq!(count(c, "SELECT COUNT(*) FROM pragma_foreign_key_check"), 0);
}
