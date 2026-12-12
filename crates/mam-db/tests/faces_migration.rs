//! V32 얼굴 인식 스키마 (T-face-75 ~ 77).
//! 분류: Business rule (추가형 — 기존 테이블 불변) / Validation (CHECK) / Boundary (cascade·번호 재사용 금지).

use crate::common;

use common::{FixedClock, T0, insert_asset, shipped_migrations};
use mam_db::{migrate, migrate_with, open};
use rusqlite::Connection;
use tempfile::TempDir;

fn table_sql(conn: &Connection, name: &str) -> String {
    conn.query_row(
        "SELECT sql FROM sqlite_master WHERE name = ?1",
        [name],
        |r| r.get(0),
    )
    .unwrap()
}

fn db_at_v31_then_v32() -> (TempDir, Connection, String, String) {
    let dir = TempDir::new().unwrap();
    let backup_dir = dir.path().join("backups");
    let mut conn = open(&dir.path().join("mam.sqlite")).unwrap();
    let upto31: Vec<_> = shipped_migrations()
        .into_iter()
        .filter(|m| m.version() <= 31)
        .collect();
    migrate_with(&mut conn, &upto31, &backup_dir, &FixedClock(T0)).unwrap();
    let (jobs, ai) = (table_sql(&conn, "jobs"), table_sql(&conn, "ai_task_state"));
    let report = migrate(&mut conn, &backup_dir, &FixedClock(T0 + 1)).unwrap();
    assert_eq!(report.applied, vec![32, 33, 34, 35, 36, 37, 38, 39, 40, 41]);
    (dir, conn, jobs, ai)
}

#[test]
fn t_face_75_v32_is_additive_and_leaves_jobs_and_ai_task_state_untouched() {
    // Arrange / Act
    let (_dir, conn, jobs_before, ai_before) = db_at_v31_then_v32();

    // Assert: 새 테이블 4개 + 인덱스, 기존 두 테이블의 정의는 그대로 (CHECK 재생성 없음)
    for t in ["persons", "faces", "face_rejects", "face_task_state"] {
        assert!(!table_sql(&conn, t).is_empty(), "{t}");
    }
    for idx in [
        "idx_faces_person",
        "idx_faces_asset",
        "idx_persons_rank",
        "idx_face_task_queued",
        "idx_face_task_waiting",
    ] {
        table_sql(&conn, idx);
    }
    assert_eq!(table_sql(&conn, "jobs"), jobs_before);
    assert_eq!(table_sql(&conn, "ai_task_state"), ai_before);
    // 기본 설정 행은 만들지 않는다 (읽기 경로는 행을 만들지 않고 기본값은 코드에 있다)
    let n: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM settings WHERE key LIKE 'faces.%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 0);
}

#[test]
fn t_face_76_constraints_reject_bad_values_and_cascade_follows_the_asset() {
    // Arrange
    let (_dir, conn, _, _) = db_at_v31_then_v32();
    let asset = insert_asset(&conn);
    let face = |assign: &str| {
        conn.execute(
            "INSERT INTO faces (asset_id, bbox_x, bbox_y, bbox_w, bbox_h, det_score, quality, model_id, model_version,
                                dimension, raw_offset, assign, created_at)
             VALUES (?1, 0, 0, 1, 1, 0.9, 0.9, 'm', '1', 128, 0, ?2, 1)",
            (asset, assign),
        )
    };

    // Act / Assert: assign CHECK, 차원 CHECK, 상태 CHECK
    assert!(face("auto").is_ok());
    assert!(face("robot").is_err());
    assert!(conn
        .execute(
            "INSERT INTO faces (asset_id, bbox_x, bbox_y, bbox_w, bbox_h, det_score, quality, model_id, model_version,
                                dimension, raw_offset, created_at) VALUES (?1, 0, 0, 1, 1, 1, 1, 'm', '1', 0, 0, 1)",
            [asset],
        )
        .is_err());
    assert!(
        conn.execute(
            "INSERT INTO face_task_state (asset_id, state, updated_at) VALUES (?1, 'bogus', 1)",
            [asset],
        )
        .is_err()
    );
    conn.execute(
        "INSERT INTO face_task_state (asset_id, state, updated_at) VALUES (?1, 'queued', 1)",
        [asset],
    )
    .unwrap();
    // 자산 행이 지워지면 얼굴·상태도 함께 지워진다 (FK ON)
    conn.execute("DELETE FROM media_assets WHERE asset_id = ?1", [asset])
        .unwrap();
    let left: i64 = conn
        .query_row(
            "SELECT (SELECT COUNT(*) FROM faces) + (SELECT COUNT(*) FROM face_task_state)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(left, 0);
}

#[test]
fn t_face_77_face_ids_are_never_reused_and_deleting_a_person_unassigns_but_keeps_faces() {
    // Arrange
    let (_dir, conn, _, _) = db_at_v31_then_v32();
    let asset = insert_asset(&conn);
    conn.execute(
        "INSERT INTO persons (created_at, updated_at) VALUES (1, 1)",
        [],
    )
    .unwrap();
    let pid = conn.last_insert_rowid();
    let add = |person: Option<i64>| {
        conn.execute(
            "INSERT INTO faces (asset_id, bbox_x, bbox_y, bbox_w, bbox_h, det_score, quality, model_id, model_version,
                                dimension, raw_offset, person_id, created_at)
             VALUES (?1, 0, 0, 1, 1, 1, 1, 'm', '1', 128, 0, ?2, 1)",
            (asset, person),
        )
        .unwrap();
        conn.last_insert_rowid()
    };
    let first = add(Some(pid));
    conn.execute(
        "INSERT INTO face_rejects (face_id, person_id) VALUES (?1, ?2)",
        (first, pid),
    )
    .unwrap();

    // Act: 마지막 얼굴을 지우고 새로 만든다 / 인물을 지운다
    conn.execute("DELETE FROM faces WHERE face_id = ?1", [first])
        .unwrap();
    let second = add(Some(pid));
    conn.execute("DELETE FROM persons WHERE person_id = ?1", [pid])
        .unwrap();

    // Assert: 번호는 재사용되지 않고, 인물 삭제는 얼굴을 미분류로 되돌린다
    assert!(second > first);
    let owner: Option<i64> = conn
        .query_row(
            "SELECT person_id FROM faces WHERE face_id = ?1",
            [second],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(owner, None);
    let rejects: i64 = conn
        .query_row("SELECT COUNT(*) FROM face_rejects", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rejects, 0, "지운 얼굴·인물의 거부 기록도 함께 사라진다");
}

#[test]
fn t_face_116_v33_swaps_the_waiting_index_to_a_state_only_condition_and_the_requeue_plans_use_it() {
    // Arrange: V32(적용된 내용 그대로) -> V33
    let dir = TempDir::new().unwrap();
    let backup_dir = dir.path().join("backups");
    let mut conn = open(&dir.path().join("mam.sqlite")).unwrap();
    let upto32: Vec<_> = shipped_migrations()
        .into_iter()
        .filter(|m| m.version() <= 32)
        .collect();
    migrate_with(&mut conn, &upto32, &backup_dir, &FixedClock(T0)).unwrap();
    let before = table_sql(&conn, "idx_face_task_waiting");
    assert!(before.contains("error_code IN"), "{before}");

    // Act
    let report = migrate(&mut conn, &backup_dir, &FixedClock(T0 + 1)).unwrap();

    // Assert: 인덱스 하나만 바뀌고 이름은 같다
    assert_eq!(report.applied, vec![33, 34, 35, 36, 37, 38, 39, 40, 41]);
    let after = table_sql(&conn, "idx_face_task_waiting");
    assert!(
        after.contains("WHERE state = 'skipped'") && !after.contains("error_code"),
        "{after}"
    );
    // 재대기 질의 두 가지(오프라인 복귀·모델 준비)가 이 인덱스를 쓴다
    let plan = |sql: &str| -> String {
        let mut s = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        s.query_map([], |r| r.get::<_, String>(3))
            .unwrap()
            .map(Result::unwrap)
            .collect::<Vec<_>>()
            .join(" | ")
    };
    let online = plan(
        "SELECT s.asset_id FROM face_task_state s
         CROSS JOIN file_locations l ON l.asset_id = s.asset_id AND l.detached_at IS NULL AND l.presence = 'present'
         CROSS JOIN volumes v ON v.volume_id = l.volume_id AND v.availability = 'online'
         WHERE s.state = 'skipped' AND s.error_code IN ('source_unavailable', 'source_changed') LIMIT 2000",
    );
    let model = plan(
        "SELECT asset_id FROM face_task_state WHERE state = 'skipped' AND error_code = 'model_missing' LIMIT 2000",
    );
    assert!(online.contains("idx_face_task_waiting"), "{online}");
    assert!(model.contains("idx_face_task_waiting"), "{model}");
}
