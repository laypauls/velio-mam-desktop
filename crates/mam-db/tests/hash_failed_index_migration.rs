//! V40 해시 실패 부분 인덱스 (T-jobretry-17) — 추가형 마이그레이션이 V39 데이터를 건드리지 않고 실패 행 탐색을 인덱스로 바꾼다.
//!
//! 분류: Happy (V39 DB 업그레이드·기존 행 불변) / Business rule (추가형 — 인덱스 1개만 늘고, 해시 실패 질의가 그 인덱스를 쓴다).
//! 실제 SQLite 에 마이그레이션을 적용해 쓴다.

use crate::common::{FixedClock, T0};
use crate::tmdb_support::{db_upto, n};
use mam_db::{latest_version, migrate};
use rusqlite::Connection;

fn schema_names(conn: &Connection) -> Vec<String> {
    let mut stmt = conn
        .prepare("SELECT type || ':' || name FROM sqlite_master ORDER BY 1")
        .unwrap();
    stmt.query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn plan(conn: &Connection, sql: &str) -> String {
    let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
    let rows: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(3))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    rows.join("\n")
}

#[test]
fn t_jobretry_17_v40_adds_only_the_failed_hash_index_and_keeps_rows() {
    // Arrange: V39 DB — 해시 상태가 섞인 자산 3개 (done 은 content_hash 가 있어야 한다 — CHECK)
    let mut db = db_upto(39);
    for (id, state) in [(1, "pending"), (2, "failed"), (3, "failed")] {
        db.conn
            .execute(
                "INSERT INTO media_assets (asset_id, media_type, hash_state, file_size, modified_at, created_at, updated_at)
                 VALUES (?1, 'image', ?2, 10, ?3, ?3, ?3)",
                (id, state, T0),
            )
            .unwrap();
    }
    let before_schema = schema_names(&db.conn);
    let before_rows: Vec<(i64, String)> = db
        .conn
        .prepare("SELECT asset_id, hash_state FROM media_assets ORDER BY asset_id")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(
        !before_schema.contains(&"index:idx_media_assets_hash_failed".to_string()),
        "V39 에는 이 인덱스가 없다"
    );

    // Act
    let report = migrate(&mut db.conn, &db.backup_dir, &FixedClock(T0 + 1)).unwrap();

    // Assert: V40·V41 적용, 기존 행 불변, 스키마는 V40 인덱스 1개 + V41(job_dismissals 표·인덱스)만 늘었다 (삭제·rename 없음)
    assert_eq!(report.applied, vec![40, 41]);
    assert_eq!(latest_version(), 41);
    let after_rows: Vec<(i64, String)> = db
        .conn
        .prepare("SELECT asset_id, hash_state FROM media_assets ORDER BY asset_id")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(after_rows, before_rows);
    let mut expected = before_schema;
    expected.push("index:idx_media_assets_hash_failed".to_string());
    expected.push("table:job_dismissals".to_string());
    expected.push("index:idx_job_dismissals_asset".to_string());
    expected.sort();
    assert_eq!(schema_names(&db.conn), expected);
    assert_eq!(
        n(&db.conn, "SELECT COUNT(*) FROM pragma_foreign_key_check"),
        0
    );

    // 해시 실패 질의가 부분 인덱스를 쓴다 (전수 스캔 아님)
    for sql in [
        "SELECT asset_id FROM media_assets WHERE hash_state = 'failed'",
        "UPDATE media_assets SET hash_state = 'pending' WHERE hash_state = 'failed'",
    ] {
        let p = plan(&db.conn, sql);
        assert!(p.contains("idx_media_assets_hash_failed"), "{sql}\n{p}");
    }
}
