//! 라이브러리 그룹 표 (V37 `library_groups`·`library_group_folders`) — 마이그레이션·제약·CASCADE·번호 재사용 없음·질의 계획
//! (T-libgrp-01 ~ 05).
//!
//! 분류: Happy (V36 DB 업그레이드, 기존 행 불변) / Validation (이름 길이·`name_key` UNIQUE) / Business rule (CASCADE, AUTOINCREMENT) /
//! Performance 계약 (EXPLAIN QUERY PLAN — SCAN 금지). 실제 SQLite 에 마이그레이션을 적용해 쓴다.
//!
//! T-libgrp-05 의 질의 문자열은 명세 §3.1·§3.2 SQL 의 **사본**이다 — 실제 상수(`mam_core::library_groups::store`)는
//! mam-core 의 `T-libgrp-05b` 가 같은 계획 기준으로 검증한다 (mam-db 는 mam-core 에 의존하지 않는다).

use crate::common;

use common::{FixedClock, T0, TestDb, count, insert_volume, migrated_db, shipped_migrations};
use mam_db::{latest_version, migrate, migrate_with, open};
use rusqlite::Connection;
use tempfile::TempDir;

/// 마이그레이션을 `upto` 까지만 적용한 DB
fn db_upto(upto: i32) -> TestDb {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("mam.sqlite");
    let backup_dir = dir.path().join("backups");
    let mut conn = open(&db_path).unwrap();
    let ms: Vec<_> = shipped_migrations()
        .into_iter()
        .filter(|m| m.version() <= upto)
        .collect();
    migrate_with(&mut conn, &ms, &backup_dir, &FixedClock(T0)).unwrap();
    TestDb {
        dir,
        db_path,
        backup_dir,
        conn,
    }
}

fn dump(conn: &Connection, table: &str) -> Vec<String> {
    let mut stmt = conn.prepare(&format!("SELECT * FROM {table}")).unwrap();
    let n = stmt.column_count();
    stmt.query_map([], |r| {
        Ok((0..n)
            .map(|i| format!("{:?}", r.get_ref(i).unwrap()))
            .collect::<Vec<_>>()
            .join("|"))
    })
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

fn folder(conn: &Connection, volume_id: i64, rel_root: &str) -> i64 {
    conn.execute(
        "INSERT INTO managed_folders (volume_id, rel_root, path_key, display_path, created_at)
         VALUES (?1, ?2, ?2, ?2, 1)",
        rusqlite::params![volume_id, rel_root],
    )
    .unwrap();
    conn.last_insert_rowid()
}

fn group(conn: &Connection, name: &str, key: &str) -> rusqlite::Result<i64> {
    conn.execute(
        "INSERT INTO library_groups (name, name_key, sort_order, created_at) VALUES (?1, ?2, 0, 1)",
        [name, key],
    )?;
    Ok(conn.last_insert_rowid())
}

fn link(conn: &Connection, group_id: i64, folder_id: i64) {
    conn.execute(
        "INSERT INTO library_group_folders (group_id, folder_id) VALUES (?1, ?2)",
        [group_id, folder_id],
    )
    .unwrap();
}

/// 위치 매개변수 `?N` 의 최대 N 만큼 값을 묶어 EXPLAIN QUERY PLAN 상세를 모은다
fn plan(conn: &Connection, sql: &str) -> Vec<String> {
    let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
    let binds = sql
        .match_indices('?')
        .filter_map(|(i, _)| {
            sql[i + 1..]
                .chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
                .parse::<usize>()
                .ok()
        })
        .max()
        .unwrap_or(0);
    stmt.query_map(
        rusqlite::params_from_iter(std::iter::repeat_n(1i64, binds)),
        |r| r.get::<_, String>(3),
    )
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

#[test]
fn t_libgrp_01_v37_upgrades_a_v36_db_keeping_rows_and_creates_strict_tables() {
    // Arrange: V36 DB 에 기존 행
    let mut db = db_upto(36);
    let vol = insert_volume(&db.conn, "vol-a");
    folder(&db.conn, vol, "tv");
    let asset = common::insert_asset(&db.conn);
    let before = (
        dump(&db.conn, "managed_folders"),
        dump(&db.conn, "media_assets"),
        dump(&db.conn, "volumes"),
    );
    assert_eq!(common::applied_versions(&db.conn).last(), Some(&36));

    // Act
    let report = migrate(&mut db.conn, &db.backup_dir, &FixedClock(T0 + 1)).unwrap();

    // Assert: V37·V38 적용, 기존 행 불변, STRICT·WITHOUT ROWID, FK 위반 0
    assert_eq!(report.applied, vec![37, 38, 39, 40, 41]);
    assert_eq!(latest_version(), 41);
    assert_eq!(
        (
            dump(&db.conn, "managed_folders"),
            dump(&db.conn, "media_assets"),
            dump(&db.conn, "volumes"),
        ),
        before
    );
    assert!(asset > 0);
    let flags = |t: &str| -> (bool, bool) {
        db.conn
            .query_row("SELECT strict, wr FROM pragma_table_list(?1)", [t], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap()
    };
    assert_eq!(flags("library_groups"), (true, false));
    assert_eq!(flags("library_group_folders"), (true, true));
    assert_eq!(count(&db.conn, "SELECT COUNT(*) FROM library_groups"), 0);
    assert_eq!(
        count(&db.conn, "SELECT COUNT(*) FROM pragma_foreign_key_check"),
        0
    );
    // 빈 DB 에서도 같은 스키마
    let fresh = migrated_db();
    assert_eq!(
        common::schema_dump(&fresh.conn)
            .into_iter()
            .filter(|l| l.contains("library_group"))
            .collect::<Vec<_>>(),
        common::schema_dump(&db.conn)
            .into_iter()
            .filter(|l| l.contains("library_group"))
            .collect::<Vec<_>>()
    );
}

#[test]
fn t_libgrp_02_name_checks_and_name_key_unique_reject_bad_rows() {
    // Arrange
    let db = migrated_db();
    let c = &db.conn;

    // Act / Assert: 빈 이름·65자 거부
    assert!(group(c, "", "k").is_err(), "빈 이름");
    assert!(group(c, &"a".repeat(65), "k65").is_err(), "65자");
    // 빈 name_key 거부
    assert!(group(c, "x", "").is_err(), "빈 name_key");
    // 64자 (한글·이모지) 허용
    assert!(group(c, &"가".repeat(64), "한글64").is_ok());
    assert!(group(c, &"😀".repeat(64), "이모지64").is_ok());
    assert!(group(c, &"a".repeat(64), "a64").is_ok());
    // name_key UNIQUE 위반 (이름이 달라도 key 가 같으면 거부)
    assert!(group(c, "TV", "tv").is_ok());
    assert!(group(c, "tv", "tv").is_err(), "name_key UNIQUE");
    // sort_order 음수 거부
    assert!(
        c.execute(
            "INSERT INTO library_groups (name, name_key, sort_order, created_at) VALUES ('n', 'n', -1, 1)",
            [],
        )
        .is_err()
    );
}

#[test]
fn t_libgrp_03_deleting_a_group_or_a_folder_cascades_only_its_links() {
    // Arrange: 그룹 A·B, 폴더 f1·f2 — A: f1·f2, B: f1
    let db = migrated_db();
    let c = &db.conn;
    let vol = insert_volume(c, "vol-a");
    let (f1, f2) = (folder(c, vol, "a"), folder(c, vol, "b"));
    let (ga, gb) = (group(c, "A", "a").unwrap(), group(c, "B", "b").unwrap());
    link(c, ga, f1);
    link(c, ga, f2);
    link(c, gb, f1);

    // Act 1: 폴더 f2 삭제
    c.execute("DELETE FROM managed_folders WHERE folder_id = ?1", [f2])
        .unwrap();

    // Assert 1: f2 연결만 사라진다 (그룹은 남는다)
    assert_eq!(count(c, "SELECT COUNT(*) FROM library_group_folders"), 2);
    assert_eq!(count(c, "SELECT COUNT(*) FROM library_groups"), 2);

    // Act 2: 그룹 A 삭제
    c.execute("DELETE FROM library_groups WHERE group_id = ?1", [ga])
        .unwrap();

    // Assert 2: B 의 연결은 유지, 폴더는 그대로
    assert_eq!(
        count(
            c,
            &format!("SELECT COUNT(*) FROM library_group_folders WHERE group_id = {gb}")
        ),
        1
    );
    assert_eq!(count(c, "SELECT COUNT(*) FROM managed_folders"), 1);
    assert_eq!(count(c, "SELECT COUNT(*) FROM pragma_foreign_key_check"), 0);
    // FK: 없는 그룹·폴더 연결은 거부
    assert!(
        c.execute(
            "INSERT INTO library_group_folders (group_id, folder_id) VALUES (999, ?1)",
            [f1],
        )
        .is_err()
    );
    assert!(
        c.execute(
            "INSERT INTO library_group_folders (group_id, folder_id) VALUES (?1, 999)",
            [gb],
        )
        .is_err()
    );
}

#[test]
fn t_libgrp_04_autoincrement_never_reuses_a_deleted_group_id() {
    // Arrange
    let db = migrated_db();
    let c = &db.conn;
    let g1 = group(c, "A", "a").unwrap();
    let g2 = group(c, "B", "b").unwrap();

    // Act: 가장 큰 번호를 지우고 새로 만든다
    c.execute("DELETE FROM library_groups WHERE group_id = ?1", [g2])
        .unwrap();
    let g3 = group(c, "C", "c").unwrap();

    // Assert
    assert!(g1 < g2);
    assert!(g3 > g2, "지운 번호를 다시 쓰지 않는다 (g2={g2}, g3={g3})");
}

#[test]
fn t_libgrp_05_query_plans_use_indexes_without_full_scans() {
    // Arrange
    let db = migrated_db();
    let c = &db.conn;
    let has = |lines: &[String], needle: &str| lines.iter().any(|l| l.contains(needle));
    let dump_of = |lines: &[String]| lines.join("\n");

    // Act / Assert: RANGES_SQL (명세 §3.1)
    let ranges = plan(
        c,
        "SELECT f.folder_id, f.volume_id, f.path_key
         FROM library_group_folders gf
         JOIN managed_folders f ON f.folder_id = gf.folder_id
         WHERE gf.group_id = ?1 AND f.hidden = 0 AND f.enabled = 1
         ORDER BY f.folder_id",
    );
    assert!(
        has(&ranges, "SEARCH gf USING PRIMARY KEY (group_id=?)"),
        "{}",
        dump_of(&ranges)
    );
    assert!(
        has(&ranges, "SEARCH f USING INTEGER PRIMARY KEY"),
        "{}",
        dump_of(&ranges)
    );
    assert!(!has(&ranges, "SCAN f"), "{}", dump_of(&ranges));

    // FOLDER_COUNT_SQL (명세 §3.2)
    let count_plan = plan(
        c,
        "SELECT count(*) FROM file_locations l
         JOIN media_assets a ON a.asset_id = l.asset_id AND a.status = 'active'
         WHERE l.volume_id = ?1 AND l.detached_at IS NULL
           AND l.path_key >= ?2 AND l.path_key < ?3
           AND l.presence = 'present'",
    );
    assert!(
        has(
            &count_plan,
            "SEARCH l USING INDEX uq_file_locations_active_path (volume_id=? AND path_key>? AND path_key<?)"
        ),
        "{}",
        dump_of(&count_plan)
    );
    assert!(
        has(&count_plan, "SEARCH a USING INTEGER PRIMARY KEY"),
        "{}",
        dump_of(&count_plan)
    );
    assert!(!has(&count_plan, "SCAN l"), "{}", dump_of(&count_plan));

    // NAME_TAKEN_SQL — name_key UNIQUE 자동 인덱스
    let taken = plan(c, "SELECT 1 FROM library_groups WHERE name_key = ?1");
    assert!(
        has(
            &taken,
            "SEARCH library_groups USING COVERING INDEX sqlite_autoindex_library_groups_1 (name_key=?)"
        ),
        "{}",
        dump_of(&taken)
    );

    // CASCADE (관리 폴더 삭제 시 연결 조회) — FK 자식 인덱스
    let cascade = plan(c, "DELETE FROM library_group_folders WHERE folder_id = ?1");
    assert!(
        has(&cascade, "idx_library_group_folders_folder"),
        "{}",
        dump_of(&cascade)
    );
}
