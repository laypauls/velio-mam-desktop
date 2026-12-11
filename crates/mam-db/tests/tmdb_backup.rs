//! 백업 사본의 TMDB 파생 데이터 제거 (T-tmdb-backup-01, Q5) — 약관 6개월 한도: 백업은 캐시보다 오래 남을 수 있다.
//!
//! 분류: Business rule (백업에는 캐시·요청·대기·tmdb 이미지 행 0, 연결·번호 유지, 라이브 DB 불변) /
//! External (복사 결과가 DB 가 아니면 백업을 만들지 않는다) / Boundary (V37 스키마 DB 백업). 실제 SQLite.

use std::path::Path;

use crate::common::{FixedClock, T0, migrated_db};
use crate::tmdb_support::{HEX_B, counts, db_upto, seed_all};
use mam_db::plugin_registry::lookup;
use mam_db::{BackupKind, DbError, create_backup, create_backup_with};
use rusqlite::{Connection, OpenFlags};

const A: &str = "com.example.a";
const SENTINEL: &str = "SENTINEL_TMDB_OVERVIEW_9f3a";

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn t_tmdb_backup_01_backup_copy_has_no_tmdb_cache_rows_but_keeps_links_and_live_db_is_unchanged() {
    // Arrange: 모든 표에 행, 캐시 본문·키에 표지 문자열
    let db = migrated_db();
    seed_all(&db.conn, A, SENTINEL);
    let pr = lookup(&db.conn, A).unwrap().unwrap();
    let live_before = counts(&db.conn, pr);
    assert_eq!(live_before, [1, 1, 1, 2, 1, 1, 1]);
    let dir = db.dir.path().join("backups-out");

    for kind in [
        BackupKind::Manual,
        BackupKind::Auto,
        BackupKind::PreReset,
        BackupKind::PreRestore,
        BackupKind::PreRemove,
    ] {
        // Act
        let info = create_backup(
            &db.db_path,
            &dir,
            kind,
            20,
            &[],
            &FixedClock(T0 + kind as i64 + 1),
        )
        .unwrap();

        // Assert: 백업의 파생 행 0, 연결·번호·다른 원천 이미지 유지
        let backup = Connection::open_with_flags(
            dir.join(&info.file_name),
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        assert_eq!(counts(&backup, pr), [0, 0, 0, 2, 1, 1, 0], "{kind:?}");
        let other_images: i64 = backup
            .query_row(
                &format!("SELECT COUNT(*) FROM plugin_images WHERE image_id = '{HEX_B}'"),
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(other_images, 1);
        let check: String = backup
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .unwrap();
        assert_eq!(check, "ok");
        // 지운 내용이 파일 바이트에 남지 않는다 (secure_delete)
        let bytes = std::fs::read(dir.join(&info.file_name)).unwrap();
        assert!(
            !bytes
                .windows(SENTINEL.len())
                .any(|w| w == SENTINEL.as_bytes()),
            "{kind:?}: residue in backup file"
        );
        // 라이브 DB 는 그대로
        assert_eq!(
            counts(&db.conn, pr),
            live_before,
            "{kind:?}: live DB changed"
        );
    }

    // 폴더에는 완성된 백업 파일만 (partial·wal·journal 잔재 없음)
    let files = names(&dir);
    assert_eq!(files.len(), 5, "{files:?}");
    assert!(files.iter().all(|f| f.ends_with(".sqlite")), "{files:?}");
}

#[test]
fn t_tmdb_backup_02_unusable_copy_fails_without_leaving_a_backup() {
    // Arrange: 복사 단계가 DB 가 아닌 파일을 "성공" 으로 남긴다 (손상·중간 쓰기)
    let db = migrated_db();
    let dir = db.dir.path().join("backups-out");
    let garbage = |_src: &Path, dest: &Path| -> Result<(), DbError> {
        std::fs::write(dest, vec![b'x'; 4096]).unwrap();
        Ok(())
    };

    // Act
    let err = create_backup_with(
        &db.db_path,
        &dir,
        BackupKind::Manual,
        7,
        &[],
        &FixedClock(T0),
        &garbage,
    );

    // Assert: 정리하지 못한 사본을 백업으로 내놓지 않는다 — 오류, 파일 0
    assert!(err.is_err());
    assert!(names(&dir).is_empty(), "{:?}", names(&dir));
}

#[test]
fn t_tmdb_backup_03_v37_schema_db_backs_up_without_tmdb_tables() {
    // Arrange: TMDB 표가 없는 V37 DB
    let db = db_upto(37);
    let dir = db.dir.path().join("backups-out");

    // Act
    let info = create_backup(
        &db.db_path,
        &dir,
        BackupKind::Manual,
        7,
        &[],
        &FixedClock(T0),
    )
    .unwrap();

    // Assert
    let backup =
        Connection::open_with_flags(dir.join(&info.file_name), OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    let tables: i64 = backup
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE name LIKE 'tmdb_%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(tables, 0);
}

#[test]
fn t_tmdb_backup_04_a_copy_whose_parent_tables_are_gone_is_still_scrubbed_without_a_foreign_key_error()
 {
    // Arrange: 부모 표(`plugins`·`plugin_providers`)가 없고 TMDB 표만 남은 사본 (옛 스키마 모사 시험이 이 모양을 만든다)
    let db = migrated_db();
    seed_all(&db.conn, A, SENTINEL);
    db.conn
        .execute_batch("PRAGMA foreign_keys = OFF; DROP TABLE plugin_tasks; DROP TABLE plugin_kv; DROP TABLE plugin_providers; DROP TABLE plugins;")
        .unwrap();
    let dir = db.dir.path().join("backups-out");

    // Act
    let info = create_backup(
        &db.db_path,
        &dir,
        BackupKind::Auto,
        20,
        &[],
        &FixedClock(T0 + 7),
    )
    .unwrap();

    // Assert: 백업이 만들어졌고 파생 행은 지워졌다 (연결·번호는 원천이라 유지)
    let backup =
        Connection::open_with_flags(dir.join(&info.file_name), OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    let derived: i64 = backup
        .query_row(
            "SELECT (SELECT COUNT(*) FROM tmdb_cache) + (SELECT COUNT(*) FROM tmdb_requests) + (SELECT COUNT(*) FROM tmdb_waiters)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(derived, 0);
}
