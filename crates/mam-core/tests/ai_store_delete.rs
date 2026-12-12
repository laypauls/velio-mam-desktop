//! T-ai-del-01~08 - 생성 자막 삭제 (전사·구간 제거 + revision + outbox + 단계 표식이 한 트랜잭션). 실제 SQLite + 마이그레이션.
//! 분류: Happy / Boundary(전사 없음) / Concurrency(멱등·진행 중 거부) / Validation(비활성) / Business rule(일괄 생성 제외).

use crate::common;

use common::{TestClock, TestDb, migrated_db};
use mam_core::ai_jobs::{MISSING_SUBTITLE_SQL, UNANALYZED_SQL};
use mam_core::ai_store::{
    AiStoreError, TranscriptRecord, TranscriptSegment, delete_transcript, load_transcript,
    save_transcript,
};

fn asset(db: &TestDb, status: &str) -> i64 {
    db.conn
        .query_row(
            "INSERT INTO media_assets (media_type, status, file_size, modified_at, created_at, updated_at)
             VALUES ('video', ?1, 10, 1, 1, 1) RETURNING asset_id",
            [status],
            |r| r.get(0),
        )
        .unwrap()
}

/// 전사(구간 2개)가 있는 활성 자산.
fn with_transcript(db: &mut TestDb) -> i64 {
    let id = asset(db, "active");
    let seg = |a, b, t: &str| TranscriptSegment {
        start_ms: a,
        end_ms: b,
        text: t.into(),
    };
    let rec = TranscriptRecord {
        language: "ja".into(),
        segments: vec![seg(0, 1000, "こんにちは"), seg(1000, 2000, "さようなら")],
        engine: "whisper.cpp".into(),
        model: "ggml-base".into(),
    };
    save_transcript(&mut db.conn, &TestClock::new(), id, &rec).unwrap();
    id
}

fn set_state(db: &TestDb, id: i64, kind: &str, state: &str, code: Option<&str>) {
    db.conn
        .execute(
            "INSERT OR REPLACE INTO ai_task_state (asset_id, kind, state, error_code, attempts, updated_at)
             VALUES (?1, ?2, ?3, ?4, 2, 5)",
            rusqlite::params![id, kind, state, code],
        )
        .unwrap();
}

fn one<T: rusqlite::types::FromSql>(db: &TestDb, sql: &str, id: i64) -> T {
    db.conn.query_row(sql, [id], |r| r.get(0)).unwrap()
}

fn revision(db: &TestDb, id: i64) -> i64 {
    one(
        db,
        "SELECT revision FROM media_assets WHERE asset_id = ?1",
        id,
    )
}

fn outbox_rows(db: &TestDb) -> i64 {
    common::count(&db.conn, "SELECT COUNT(*) FROM search_outbox")
}

fn picked(db: &TestDb, sql: &str) -> Vec<i64> {
    let mut s = db.conn.prepare(sql).unwrap();
    s.query_map([0i64, 1000], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// stt 단계 (state, error_code)
type SttStage = Option<(String, Option<String>)>;

/// 변경 없음 지문: (revision, outbox 행, 전사 행, 구간 행, stt 단계)
fn snapshot(db: &TestDb, id: i64) -> (i64, i64, i64, i64, SttStage) {
    (
        revision(db, id),
        outbox_rows(db),
        common::count(&db.conn, "SELECT COUNT(*) FROM transcripts"),
        common::count(&db.conn, "SELECT COUNT(*) FROM transcript_segments"),
        db.conn
            .query_row(
                "SELECT state, error_code FROM ai_task_state WHERE asset_id = ?1 AND kind = 'stt'",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok(),
    )
}

#[test]
fn t_ai_del_01_removes_rows_bumps_revision_one_user_priority_outbox_and_marks_stt() {
    // Arrange
    let mut db = migrated_db();
    let id = with_transcript(&mut db);
    set_state(&db, id, "stt", "done", None);
    set_state(&db, id, "embedding", "done", None);
    let (rev0, outbox0) = (revision(&db, id), outbox_rows(&db));

    // Act
    let out = delete_transcript(&mut db.conn, &TestClock::new(), id).unwrap();

    // Assert: 전사·구간 제거, revision +1, outbox 1행(고우선 0), stt 표식, 의미 벡터 재대기
    assert!(out.deleted);
    assert_eq!(out.revision, Some(rev0 + 1));
    assert_eq!(load_transcript(&db.conn, id).unwrap(), None);
    assert_eq!(
        common::count(&db.conn, "SELECT COUNT(*) FROM transcript_segments"),
        0
    );
    assert_eq!(revision(&db, id), rev0 + 1);
    assert_eq!(outbox_rows(&db), outbox0 + 1);
    let (rev, ev, prio): (i64, String, i64) = db
        .conn
        .query_row(
            "SELECT revision, event_type, priority FROM search_outbox WHERE asset_id = ?1 ORDER BY event_id DESC LIMIT 1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!((rev, ev.as_str(), prio), (rev0 + 1, "upsert", 0));
    let (state, code, attempts, origin): (String, Option<String>, i64, Option<String>) = db
        .conn
        .query_row(
            "SELECT state, error_code, attempts, origin FROM ai_task_state WHERE asset_id = ?1 AND kind = 'stt'",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        (state.as_str(), code.as_deref(), attempts, origin.as_deref()),
        ("skipped", Some("user_deleted"), 0, Some("manual"))
    );
    let (estate, ecode): (String, Option<String>) = db
        .conn
        .query_row(
            "SELECT state, error_code FROM ai_task_state WHERE asset_id = ?1 AND kind = 'embedding'",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        (estate.as_str(), ecode.as_deref()),
        ("queued", Some("semantic_only"))
    );
}

#[test]
fn t_ai_del_02_no_transcript_is_a_noop_success() {
    // Arrange: 자산만 있고 전사·단계 행이 없다
    let mut db = migrated_db();
    let id = asset(&db, "active");
    let before = snapshot(&db, id);

    // Act
    let out = delete_transcript(&mut db.conn, &TestClock::new(), id).unwrap();

    // Assert: deleted=false, 아무것도 안 바뀌고 단계 행도 만들지 않는다
    assert!(!out.deleted && out.revision.is_none());
    assert_eq!(snapshot(&db, id), before);
    assert_eq!(before.4, None);
}

#[test]
fn t_ai_del_03_second_call_is_idempotent() {
    let mut db = migrated_db();
    let id = with_transcript(&mut db);
    let clock = TestClock::new();
    assert!(delete_transcript(&mut db.conn, &clock, id).unwrap().deleted);
    let after_first = snapshot(&db, id);

    let again = delete_transcript(&mut db.conn, &clock, id).unwrap();

    assert!(!again.deleted);
    assert_eq!(snapshot(&db, id), after_first);
}

#[test]
fn t_ai_del_04_queued_or_running_stt_is_busy_and_changes_nothing() {
    for state in ["queued", "running"] {
        // Arrange
        let mut db = migrated_db();
        let id = with_transcript(&mut db);
        set_state(&db, id, "stt", state, None);
        set_state(&db, id, "embedding", "done", None);
        let before = snapshot(&db, id);

        // Act
        let err = delete_transcript(&mut db.conn, &TestClock::new(), id).unwrap_err();

        // Assert
        assert!(matches!(err, AiStoreError::Busy), "{state}: {err}");
        assert_eq!(snapshot(&db, id), before, "{state}");
        assert!(load_transcript(&db.conn, id).unwrap().is_some());
        let e: String = db
            .conn
            .query_row(
                "SELECT state FROM ai_task_state WHERE asset_id = ?1 AND kind = 'embedding'",
                [id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(e, "done", "embedding untouched");
    }
}

#[test]
fn t_ai_del_05_missing_or_inactive_asset_is_not_found() {
    let mut db = migrated_db();
    let inactive = asset(&db, "deleted");
    db.conn
        .execute(
            "INSERT INTO transcripts (asset_id, language, text, engine, model, created_at)
             VALUES (?1, 'ja', 'x', 'e', 'm', 1)",
            [inactive],
        )
        .unwrap();
    let before = snapshot(&db, inactive);

    let a = delete_transcript(&mut db.conn, &TestClock::new(), inactive).unwrap_err();
    let b = delete_transcript(&mut db.conn, &TestClock::new(), 9_999).unwrap_err();

    assert!(
        matches!(a, AiStoreError::NotFound(i) if i == inactive),
        "{a}"
    );
    assert!(matches!(b, AiStoreError::NotFound(9_999)), "{b}");
    assert_eq!(
        snapshot(&db, inactive),
        before,
        "inactive transcript untouched"
    );
}

#[test]
fn t_ai_del_06_other_assets_and_embedding_states_are_untouched() {
    // Arrange: 다른 자산의 전사, 같은 자산의 실패한 embedding
    let mut db = migrated_db();
    let target = with_transcript(&mut db);
    let other = with_transcript(&mut db);
    set_state(&db, target, "embedding", "failed", Some("x"));
    let other_before = (
        revision(&db, other),
        load_transcript(&db.conn, other).unwrap(),
    );
    assert!(other_before.1.is_some());

    // Act
    delete_transcript(&mut db.conn, &TestClock::new(), target).unwrap();

    // Assert
    assert_eq!(
        (
            revision(&db, other),
            load_transcript(&db.conn, other).unwrap()
        ),
        other_before
    );
    assert_eq!(
        common::count(&db.conn, "SELECT COUNT(*) FROM transcript_segments"),
        2,
        "only the other asset's segments remain"
    );
    assert_eq!(
        common::count(
            &db.conn,
            &format!("SELECT COUNT(*) FROM ai_task_state WHERE asset_id = {other}")
        ),
        0
    );
    let e: String = db
        .conn
        .query_row(
            "SELECT state FROM ai_task_state WHERE asset_id = ?1 AND kind = 'embedding'",
            [target],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(e, "failed", "only a done embedding is requeued");
}

#[test]
fn t_ai_del_07_failure_rolls_back_everything() {
    // Arrange: outbox 삽입이 실패하도록 테이블을 막는다 (같은 트랜잭션이라 삭제도 되돌려져야 한다)
    let mut db = migrated_db();
    let id = with_transcript(&mut db);
    let before = snapshot(&db, id);
    db.conn
        .execute_batch(
            "CREATE TRIGGER fail_outbox BEFORE INSERT ON search_outbox BEGIN SELECT RAISE(ABORT, 'boom'); END;",
        )
        .unwrap();

    // Act
    let err = delete_transcript(&mut db.conn, &TestClock::new(), id).unwrap_err();

    // Assert
    assert!(matches!(err, AiStoreError::Db(_)), "{err}");
    assert_eq!(snapshot(&db, id), before);
    assert!(load_transcript(&db.conn, id).unwrap().is_some());
}

#[test]
fn t_ai_del_08_deleted_subtitle_is_not_auto_or_bulk_regenerated_but_other_skips_are() {
    // Arrange: 삭제한 자산 / 일반 skipped(disabled) 자산 / stt 행 없고 다른 단계 행만 있는 자산
    let mut db = migrated_db();
    let deleted = with_transcript(&mut db);
    let disabled = asset(&db, "active");
    set_state(&db, disabled, "stt", "skipped", Some("disabled"));
    let fresh = asset(&db, "active");
    assert!(
        picked(&db, MISSING_SUBTITLE_SQL).contains(&deleted),
        "has transcript but no stt row yet"
    );

    // Act
    delete_transcript(&mut db.conn, &TestClock::new(), deleted).unwrap();

    // Assert: 삭제 자산은 자동 분석(UNANALYZED)·일괄 자막 생성(MISSING)에서 제외, 일반 skipped 는 여전히 대상
    let unanalyzed = picked(&db, UNANALYZED_SQL);
    assert!(!unanalyzed.contains(&deleted), "{unanalyzed:?}");
    assert!(unanalyzed.contains(&fresh));
    let missing = picked(&db, MISSING_SUBTITLE_SQL);
    assert!(!missing.contains(&deleted), "{missing:?}");
    assert!(
        missing.contains(&disabled),
        "disabled skip must stay eligible: {missing:?}"
    );
    assert!(missing.contains(&fresh));
}
