//! AI 의 대기 삭제·실패 정리 (T-dismiss-04, 11) — 단계는 지우지 않고 `skipped(user_cancelled | user_dismissed)` 로 두어 백필·스윕이 되살리지 않고,
//! 사용자의 명시 재분석만 되살린다.
//!
//! 분류: Business rule. 실제 SQLite + AI 환경(`AiEnv`, 실행기는 돌지 않는다).

use crate::ai_env::AiEnv;
use crate::job_retry::sql;

use mam_core::ai_jobs::{
    AiSettingsSource, EMBEDDING_BACKFILL_SQL, MISSING_SUBTITLE_SQL, StepKind, UNANALYZED_SQL,
};
use mam_core::jobs::JobKind;

fn picked(e: &AiEnv, query: &str) -> Vec<i64> {
    let q = query.to_owned();
    e.env.read(move |c| {
        let mut stmt = c.prepare(&q).unwrap();
        stmt.query_map(rusqlite::params![0, 1000], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    })
}

fn steps_in(e: &AiEnv, asset: i64, state: &str, code: Option<&str>) -> i64 {
    let code = code.map_or_else(|| "IS NULL".to_owned(), |c| format!("= '{c}'"));
    e.env.count(&format!(
        "SELECT COUNT(*) FROM ai_task_state WHERE asset_id = {asset} AND state = '{state}' AND error_code {code}"
    ))
}

#[test]
fn t_dismiss_04_ai_cancel_skips_queued_steps_keeps_running_assets_and_nothing_revives_them() {
    // Arrange: 0·1 = 대기 단계 + 대기 작업 / 2 = 단계만(작업 없음) / 3 = 실행 중 / 4 = 얼굴 대기 + 대기 작업
    let e = AiEnv::new();
    let ids: Vec<i64> = (0..5).map(|_| e.add_asset("image")).collect();
    for i in [0usize, 1, 3] {
        e.queue_all(ids[i], None, false);
    }
    let t = e.env.clock_now();
    sql(
        &e.env,
        &format!(
            "INSERT INTO ai_task_state (asset_id, kind, state, attempts, updated_at) VALUES ({}, 'describe', 'queued', 0, {t}), ({}, 'embedding', 'queued', 0, {t});
             UPDATE jobs SET status = 'running' WHERE kind = 'ai' AND asset_id = {};
             INSERT INTO face_task_state (asset_id, state, updated_at) VALUES ({}, 'queued', {t});
             INSERT INTO jobs (kind, asset_id, priority, created_at, updated_at) VALUES ('ai', {}, 80, 0, 0);",
            ids[2], ids[2], ids[3], ids[4], ids[4]
        ),
    );
    let pending_before = e
        .env
        .count("SELECT COUNT(*) FROM jobs WHERE kind = 'ai' AND status = 'pending'");
    assert_eq!(pending_before, 3, "0, 1, 얼굴(4)");

    // Act
    let removed = e.env.ingest.cancel_pending(JobKind::Ai).unwrap();

    // Assert: 대기 작업 3건 삭제, 단계는 skipped(user_cancelled), 실행 중 자산(3)은 그대로
    assert_eq!(removed, 3);
    assert_eq!(
        e.env
            .count("SELECT COUNT(*) FROM jobs WHERE kind = 'ai' AND status = 'pending'"),
        0
    );
    assert_eq!(
        e.env
            .count("SELECT COUNT(*) FROM jobs WHERE kind = 'ai' AND status = 'running'"),
        1
    );
    for i in [0usize, 1, 2] {
        assert_eq!(
            e.env.count(&format!(
                "SELECT COUNT(*) FROM ai_task_state WHERE asset_id = {} AND state <> 'skipped'",
                ids[i]
            )),
            0,
            "자산 {i} 의 모든 단계가 건너뜀"
        );
        assert!(steps_in(&e, ids[i], "skipped", Some("user_cancelled")) >= 1);
    }
    assert_eq!(
        e.env.count(&format!(
            "SELECT COUNT(*) FROM ai_task_state WHERE asset_id = {} AND state = 'queued'",
            ids[3]
        )),
        e.env.count(&format!(
            "SELECT COUNT(*) FROM ai_task_state WHERE asset_id = {}",
            ids[3]
        )),
        "실행 중 자산의 단계는 그대로"
    );
    assert_eq!(
        e.env.count(&format!("SELECT COUNT(*) FROM face_task_state WHERE asset_id = {} AND state = 'skipped' AND error_code = 'user_cancelled'", ids[4])),
        1
    );
    // 스윕·임베딩 백필은 행이 있는 자산을 고르지 않는다 → 되살아나지 않는다
    let (unanalyzed, embed) = (
        picked(&e, UNANALYZED_SQL),
        picked(&e, EMBEDDING_BACKFILL_SQL),
    );
    for i in [0usize, 1, 2, 3] {
        assert!(!unanalyzed.contains(&ids[i]), "UNANALYZED {i}");
    }
    for i in [0usize, 1, 2] {
        assert!(!embed.contains(&ids[i]), "EMBEDDING_BACKFILL {i}");
    }
    // 멱등
    assert_eq!(e.env.ingest.cancel_pending(JobKind::Ai).unwrap(), 0);
}

#[test]
fn t_dismiss_11_ai_dismiss_skips_failed_steps_retry_failed_ignores_them_manual_analysis_revives() {
    // Arrange: a = 실패 단계, b = 실패 단계 + 실패 작업, c = 실패 작업만(얼굴 등), d = 정상(대조)
    let e = AiEnv::new();
    let (a, b, c, d) = (
        e.add_asset("image"),
        e.add_asset("image"),
        e.add_asset("image"),
        e.add_asset("image"),
    );
    let t = e.env.clock_now();
    sql(
        &e.env,
        &format!(
            "INSERT INTO ai_task_state (asset_id, kind, state, error_code, attempts, updated_at) VALUES
               ({a}, 'describe', 'failed', 'rate_limited', 3, {t}), ({b}, 'ocr', 'failed', 'timeout', 3, {t}), ({d}, 'describe', 'done', NULL, 1, {t});
             INSERT INTO jobs (kind, asset_id, priority, status, attempts, last_error, created_at, updated_at)
               VALUES ('ai', {b}, 50, 'failed', 5, 'x', 0, 0), ('ai', {c}, 80, 'failed', 5, 'x', 0, 0);"
        ),
    );
    assert_eq!(e.env.ingest.summary().unwrap().retryable[&JobKind::Ai], 3);

    // Act: 종류 전체 정리
    let r = e.env.ingest.dismiss_failed(JobKind::Ai, None).unwrap();

    // Assert: 3 자산 정리, 단계는 skipped(user_dismissed), 실패 작업 행은 삭제, 집계 0
    assert_eq!((r.dismissed, r.skipped), (3, 0));
    assert_eq!(steps_in(&e, a, "skipped", Some("user_dismissed")), 1);
    assert_eq!(steps_in(&e, b, "skipped", Some("user_dismissed")), 1);
    assert_eq!(steps_in(&e, d, "done", None), 1, "정상 단계는 그대로");
    assert_eq!(
        e.env
            .count("SELECT COUNT(*) FROM jobs WHERE kind = 'ai' AND status = 'failed'"),
        0
    );
    assert_eq!(e.env.ingest.summary().unwrap().retryable[&JobKind::Ai], 0);
    // 일괄 재시도(`retry_failed`)는 `failed` 만 되살리므로 정리한 단계를 되살리지 않는다
    let retried = e.sched.retry_failed(None).unwrap();
    assert_eq!((retried.queued, retried.skipped), (0, 0));
    assert_eq!(steps_in(&e, a, "skipped", Some("user_dismissed")), 1);
    // 사용자의 명시 재분석(수동 등록)은 되살린다
    let st = e.settings.snapshot();
    let revived = e
        .sched
        .analyze_assets(&[a], Some(&[StepKind::Describe]), false, &st)
        .unwrap();
    assert_eq!(revived.queued, 1);
    assert_eq!(e.st(a, "describe"), "queued");
}

#[test]
fn t_dismiss_11b_subtitle_bulk_skips_dismissed_but_picks_cancelled_again() {
    // Arrange: 동영상 3 — stt 가 user_dismissed / user_cancelled / user_deleted
    let e = AiEnv::new();
    let (dis, can, del) = (
        e.add_asset("video"),
        e.add_asset("video"),
        e.add_asset("video"),
    );
    let t = e.env.clock_now();
    sql(
        &e.env,
        &format!(
            "INSERT INTO ai_task_state (asset_id, kind, state, error_code, attempts, updated_at) VALUES
               ({dis}, 'stt', 'skipped', 'user_dismissed', 0, {t}),
               ({can}, 'stt', 'skipped', 'user_cancelled', 0, {t}),
               ({del}, 'stt', 'skipped', 'user_deleted', 0, {t});"
        ),
    );

    // Act
    let ids = picked(&e, MISSING_SUBTITLE_SQL);

    // Assert (D11b)
    assert!(!ids.contains(&dis), "정리한 자막은 제외");
    assert!(!ids.contains(&del), "직접 지운 자막은 제외 (기존)");
    assert!(ids.contains(&can), "대기를 지운 자막은 다시 대상");
}
