//! V39 스키마 (T-penrich-schema-01, 02) — V38 데이터 DB 업그레이드·제약·인덱스.
//!
//! 분류: Happy (V38 DB 가 V39 로 올라가도 기존 행 불변, 새 열은 NULL) / Validation (CHECK·STRICT 위반 — 양성 대조군과 쌍) /
//! Business rule (FK·CASCADE). 실제 SQLite 에 마이그레이션을 적용해 쓴다.

use crate::common::{FixedClock, T0, insert_asset};
use crate::tmdb_support::{db_upto, ids, n};
use mam_db::{latest_version, migrate};
use rusqlite::Connection;

fn links_dump(conn: &Connection) -> Vec<String> {
    let mut stmt = conn
        .prepare(
            "SELECT plugin_ref, provider_ref, key_path, origin, state, media_type, tmdb_id, updated_at
             FROM tmdb_links ORDER BY key_path",
        )
        .unwrap();
    stmt.query_map([], |r| {
        Ok((0..8)
            .map(|i| format!("{:?}", r.get_ref(i).unwrap()))
            .collect::<Vec<_>>()
            .join("|"))
    })
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

#[test]
fn t_penrich_schema_01_v39_upgrades_a_v38_db_with_links_keeping_rows_and_leaving_the_writer_null() {
    // Arrange: V38 DB — 연결 3행 (자동·사용자·unlinked), 시즌·회차 번호, 자산
    let mut db = db_upto(38);
    let (pr, vr) = ids(&db.conn, "app.velio.series", "series");
    let asset = insert_asset(&db.conn);
    for (key, origin, state, media, id) in [
        ("a", "auto", "linked", Some("tv"), Some(1399)),
        ("b", "user", "linked", Some("movie"), Some(603)),
        ("c", "auto", "unlinked", None, None),
    ] {
        db.conn
            .execute(
                "INSERT INTO tmdb_links (plugin_ref, provider_ref, key_path, origin, state, media_type, tmdb_id, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                (pr, vr, key, origin, state, media, id, T0),
            )
            .unwrap();
    }
    db.conn
        .execute(
            "INSERT INTO tmdb_episode_refs (plugin_ref, provider_ref, asset_id, season, episode, updated_at) VALUES (?1, ?2, ?3, 1, 2, ?4)",
            (pr, vr, asset, T0),
        )
        .unwrap();
    let before = links_dump(&db.conn);
    assert_eq!(before.len(), 3);
    assert!(
        db.conn
            .prepare("SELECT enrich_plugin_ref FROM tmdb_links")
            .is_err(),
        "V38 에는 작성자 열이 없다"
    );

    // Act
    let report = migrate(&mut db.conn, &db.backup_dir, &FixedClock(T0 + 1)).unwrap();

    // Assert: V39 만 적용, 기존 행 불변, 작성자 열은 모두 NULL, 새 표는 빈 표, FK 위반 0
    assert_eq!(report.applied, vec![39, 40, 41]);
    assert_eq!(latest_version(), 41);
    assert_eq!(links_dump(&db.conn), before);
    assert_eq!(
        n(
            &db.conn,
            "SELECT COUNT(*) FROM tmdb_links WHERE enrich_plugin_ref IS NULL"
        ),
        3
    );
    assert_eq!(n(&db.conn, "SELECT COUNT(*) FROM tmdb_episode_refs"), 1);
    for t in ["plugin_enrich_tasks", "tmdb_node_waiters"] {
        let (strict, without_rowid): (bool, bool) = db
            .conn
            .query_row("SELECT strict, wr FROM pragma_table_list(?1)", [t], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert!(strict, "{t}: STRICT");
        assert_eq!(
            without_rowid,
            t == "tmdb_node_waiters",
            "{t}: WITHOUT ROWID"
        );
        assert_eq!(n(&db.conn, &format!("SELECT COUNT(*) FROM {t}")), 0);
    }
    let violations: i64 = db
        .conn
        .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(violations, 0);
    for index in [
        "uq_penrich_node",
        "idx_penrich_pending",
        "idx_penrich_failed",
        "idx_penrich_plugin",
        "idx_tmdb_node_waiters_task",
        "idx_tmdb_node_waiters_created",
        "idx_tmdb_links_writer",
    ] {
        assert_eq!(
            n(
                &db.conn,
                &format!(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = '{index}'"
                )
            ),
            1,
            "{index}"
        );
    }
    // 새 열을 쓸 수 있다 (사용자 행은 NULL 유지)
    db.conn
        .execute(
            "UPDATE tmdb_links SET enrich_plugin_ref = ?1 WHERE key_path = 'a'",
            [pr],
        )
        .unwrap();
    assert_eq!(
        n(
            &db.conn,
            "SELECT COUNT(*) FROM tmdb_links WHERE enrich_plugin_ref IS NOT NULL"
        ),
        1
    );
}

#[test]
fn t_penrich_schema_02_check_strict_and_foreign_key_constraints_reject_bad_rows() {
    // Arrange
    let db = crate::common::migrated_db();
    let c = &db.conn;
    let (e_pr, e_vr) = ids(c, "app.velio.tmdb", "tmdb");
    let (s_pr, s_vr) = ids(c, "app.velio.series", "series");
    let insert = |key: &str, status: &str, seasons: i64, prio: i64, err: Option<&str>| {
        c.execute(
            "INSERT INTO plugin_enrich_tasks
               (plugin_ref, provider_ref, node_plugin_ref, node_provider_ref, key_path, status, seasons, priority, last_error, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0)",
            (e_pr, e_vr, s_pr, s_vr, key, status, seasons, prio, err),
        )
    };

    // Act + Assert: 양성 대조군
    assert!(insert("ok", "pending", 1, 60, None).is_ok());
    // 같은 (노드, 보강자) 는 UNIQUE 위반
    assert!(insert("ok", "pending", 1, 60, None).is_err());
    // CHECK 위반들
    assert!(insert("", "pending", 1, 60, None).is_err(), "빈 key_path");
    assert!(
        insert("a\u{1f}b", "pending", 1, 60, None).is_err(),
        "구분자 포함 key_path"
    );
    assert!(insert("s1", "running", 1, 60, None).is_err(), "status");
    assert!(insert("s2", "pending", 2, 60, None).is_err(), "seasons");
    assert!(insert("s3", "pending", 1, 101, None).is_err(), "priority");
    assert!(
        insert("s4", "failed", 1, 60, Some(&"x".repeat(33))).is_err(),
        "last_error 33자"
    );
    assert!(
        insert("s5", "failed", 1, 60, Some(&"x".repeat(32))).is_ok(),
        "last_error 32자는 경계 통과"
    );
    // FK — 레지스트리에 없는 provider
    assert!(
        c.execute(
            "INSERT INTO plugin_enrich_tasks (plugin_ref, provider_ref, node_plugin_ref, node_provider_ref, key_path, updated_at)
             VALUES (?1, 9999, ?2, ?3, 'fk', 0)",
            (e_pr, s_pr, s_vr),
        )
        .is_err()
    );
    // 노드 대기자: 길이 CHECK·없는 작업 FK·양성 대조군
    let task = n(
        c,
        "SELECT task_id FROM plugin_enrich_tasks WHERE key_path = 'ok'",
    );
    let waiter = |key: &str, task_id: i64| {
        c.execute(
            "INSERT INTO tmdb_node_waiters (plugin_ref, request_key, task_id, created_at) VALUES (?1, ?2, ?3, 0)",
            (e_pr, key, task_id),
        )
    };
    assert!(waiter("s1:tv:x", task).is_ok());
    assert!(waiter("ab", task).is_err(), "request_key 2자");
    assert!(waiter("s1:tv:y", 9_999).is_err(), "없는 작업");
    // STRICT — 작성자 열에 문자열
    c.execute(
        "INSERT INTO tmdb_links (plugin_ref, provider_ref, key_path, origin, state, updated_at) VALUES (?1, ?2, 'k', 'auto', 'unlinked', 0)",
        (s_pr, s_vr),
    )
    .unwrap();
    assert!(
        c.execute(
            "UPDATE tmdb_links SET enrich_plugin_ref = 'text' WHERE key_path = 'k'",
            []
        )
        .is_err()
    );
}
