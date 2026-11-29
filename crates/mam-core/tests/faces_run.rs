//! T-face-56~60, 95 - 얼굴 작업 실행: 오프라인·모델 없음·실패 분류·끄기 경합·원본 무변경·조각 프로토콜.
//! 분류: External (오프라인·모델·실패) / Concurrency (끄는 중 완료) / 원본 보호 / Validation (프로토콜 id).

#[path = "common/ai_env.rs"]
mod ai_env;
mod common;
#[path = "common/faces_env.rs"]
mod faces_env;

use std::sync::atomic::Ordering;

use faces_env::{FaceEnv, face_at};
use mam_core::faces::*;
use mam_core::jobs::{Job, JobKind};

fn jobs(e: &FaceEnv) -> i64 {
    e.count("SELECT COUNT(*) FROM jobs WHERE kind = 'ai'")
}

#[test]
fn t_face_56_offline_assets_are_skipped_without_analysis_and_requeued_when_the_volume_returns() {
    // Arrange
    let e = FaceEnv::new();
    e.set_enabled(true);
    let id = e.add("image");
    e.ai.w(|c, _| {
        c.execute("UPDATE volumes SET availability = 'offline'", [])
            .unwrap();
    });
    e.sched.enqueue_new_asset(id).unwrap();

    // Act
    e.run_all();

    // Assert: 삭제가 아니라 건너뜀, 원본은 읽지 않았다
    assert_eq!(
        e.state(id),
        Some(("skipped".into(), Some("source_unavailable".into())))
    );
    assert!(e.analyzer.calls.lock().unwrap().is_empty());
    assert_eq!(e.sched.requeue_waiting(true).unwrap(), 0, "아직 오프라인");

    // Act 2: 볼륨이 돌아온다
    e.ai.w(|c, _| {
        c.execute("UPDATE volumes SET availability = 'online'", [])
            .unwrap();
    });
    *e.analyzer.axes.lock().unwrap() = vec![1];
    assert_eq!(e.sched.requeue_waiting(true).unwrap(), 1);
    e.sched.dispatch().unwrap();
    e.run_all();

    // Assert 2
    assert_eq!(e.state(id).unwrap().0, "done");
    assert_eq!(e.faces_of(id).len(), 1);
}

#[test]
fn t_face_57_missing_models_skip_the_asset_and_it_is_requeued_once_ready() {
    // Arrange
    let e = FaceEnv::new();
    e.set_enabled(true);
    e.analyzer.ready.store(false, Ordering::SeqCst);
    let id = e.add("image");
    e.sched.enqueue_new_asset(id).unwrap();

    // Act
    e.run_all();

    // Assert
    assert_eq!(
        e.state(id),
        Some(("skipped".into(), Some("model_missing".into())))
    );
    assert_eq!(
        e.sched.requeue_waiting(false).unwrap(),
        0,
        "모델이 아직 없다"
    );
    e.analyzer.ready.store(true, Ordering::SeqCst);
    assert_eq!(e.sched.requeue_waiting(true).unwrap(), 1);
}

#[test]
fn t_face_58_failure_classes_map_to_queued_skipped_failed_and_failed_assets_can_be_retried() {
    // Arrange
    let e = FaceEnv::new();
    e.set_enabled(true);
    let ids: Vec<i64> = (0..4).map(|_| e.add("image")).collect();
    for id in &ids {
        e.sched.enqueue_new_asset(*id).unwrap();
    }
    let job = |id: i64, attempts| Job {
        job_id: 1,
        kind: JobKind::Ai,
        asset_id: Some(id),
        folder_id: None,
        priority: FACE_JOB_PRIORITY,
        attempts,
    };
    let mut script = e.analyzer.script.lock().unwrap();
    script.push_back(Err(FaceFailure::new(FailureKind::Retry, "io_transient")));
    script.push_back(Err(FaceFailure::new(FailureKind::Retry, "io_transient")));
    script.push_back(Err(FaceFailure::new(
        FailureKind::Permanent,
        "decode_failed",
    )));
    script.push_back(Err(FaceFailure::new(FailureKind::Skip, "unsupported")));
    drop(script);

    // Act
    let early = e.step.run(&job(ids[0], 0), &|| false).unwrap();
    let last = e.step.run(&job(ids[1], 4), &|| false).unwrap();
    let perm = e.step.run(&job(ids[2], 0), &|| false).unwrap();
    let skip = e.step.run(&job(ids[3], 0), &|| false).unwrap();

    // Assert: 일시 실패는 한도 전까지 대기(재시도), 한도에서 failed, 영구는 failed, 건너뜀은 skipped
    assert_eq!(early, StepOutcome::Retry("io_transient"));
    assert_eq!(e.state(ids[0]).unwrap().0, "queued");
    assert_eq!(
        (last, e.state(ids[1])),
        (
            StepOutcome::Idle,
            Some(("failed".into(), Some("io_transient".into())))
        )
    );
    assert_eq!(
        (perm, e.state(ids[2]).unwrap().0.as_str()),
        (StepOutcome::Idle, "failed")
    );
    assert_eq!(
        (skip, e.state(ids[3]).unwrap().0.as_str()),
        (StepOutcome::Idle, "skipped")
    );
    // 수동 재시도: failed 만 다시 대기
    assert_eq!(e.sched.retry_failed().unwrap(), 2);
    assert_eq!(e.state(ids[1]).unwrap().0, "queued");
    assert_eq!(e.state(ids[3]).unwrap().0, "skipped");
}

#[test]
fn t_face_59_turning_off_cancels_pending_work_and_a_result_finishing_late_is_discarded() {
    // Arrange: 대기 2건 + 분석 도중 꺼지는 1건
    let e = FaceEnv::new();
    e.set_enabled(true);
    let ids: Vec<i64> = (0..3).map(|_| e.add("image")).collect();
    for id in &ids {
        e.sched.enqueue_new_asset(*id).unwrap();
    }
    *e.analyzer.axes.lock().unwrap() = vec![2];
    let hub = std::sync::Arc::clone(&e.hub);
    let queue = std::sync::Arc::clone(&e.ai.queue);
    *e.analyzer.hook.lock().unwrap() = Some(Box::new(move || {
        // 사용자가 분석 중에 끈다: 설정 off + 대기분 정리 (command 가 하는 일)
        hub.pool()
            .write(mam_db::Priority::High, |c| {
                set_enabled(c, false).map_err(mam_db::DbError::from)
            })
            .unwrap();
        FaceScheduler::new(std::sync::Arc::clone(&hub), std::sync::Arc::clone(&queue))
            .cancel_pending()
            .unwrap();
    }));

    // Act: 첫 작업이 실행되는 동안 꺼진다
    let (_, out) = e.run_next().unwrap();
    *e.analyzer.hook.lock().unwrap() = None;
    let rest = e.run_all();

    // Assert: 결과는 저장되지 않고, 남은 작업·상태 행은 없다
    assert_eq!(out, StepOutcome::Done);
    assert_eq!(e.count("SELECT COUNT(*) FROM faces"), 0);
    assert!(
        !e.ai.env.data.join("faces").exists(),
        "꺼진 뒤 벡터 파일을 만들지 않는다"
    );
    assert_eq!(e.count("SELECT COUNT(*) FROM face_task_state"), 0);
    assert!(rest.is_empty(), "{rest:?}");
    assert_eq!(jobs(&e), 0);
}

#[test]
fn t_face_60_processing_never_modifies_the_original_file() {
    // Arrange
    let e = FaceEnv::new();
    e.set_enabled(true);
    let id = e.add("image");
    let path = e.ai.env.vol.join("ai_1.bin");
    let before = (
        std::fs::read(&path).unwrap(),
        std::fs::metadata(&path).unwrap().modified().unwrap(),
    );
    *e.analyzer.axes.lock().unwrap() = vec![0];
    e.sched.enqueue_new_asset(id).unwrap();

    // Act
    e.run_all();

    // Assert: 분석기는 원본 경로를 받았고(읽기 전용), 처리 뒤 내용·수정 시각이 같다
    let calls = e.analyzer.calls.lock().unwrap().clone();
    assert_eq!(calls[0].path, path);
    assert_eq!(e.faces_of(id).len(), 1);
    assert_eq!(
        (
            std::fs::read(&path).unwrap(),
            std::fs::metadata(&path).unwrap().modified().unwrap()
        ),
        before
    );
    let _ = face_at(0, None); // 헬퍼 사용 표시
}

#[test]
fn t_face_95_face_crops_are_served_by_the_thumbnail_protocol_with_strict_ids() {
    // Arrange: 얼굴 1개를 처리해 조각 파일을 만든다
    let e = FaceEnv::new();
    e.set_enabled(true);
    let id = e.process("image", &[0]);
    let face = e.faces_of(id)[0];

    // Act
    let ok = mam_core::protocol::serve_thumb(&e.ai.cache, &format!("/{id}/face-{face}"), None);
    let missing =
        mam_core::protocol::serve_thumb(&e.ai.cache, &format!("/{id}/face-{}", face + 99), None);
    let bad: Vec<u16> = [
        "face-abc",
        "face-0",
        "face--1",
        "face-1/../x",
        "face-",
        "FACE-1",
    ]
    .iter()
    .map(|s| mam_core::protocol::serve_thumb(&e.ai.cache, &format!("/{id}/{s}"), None).status)
    .collect();

    // Assert: 존재하는 조각만 200(WebP), 없는 것은 404, 형식이 틀리면 400 — 경로를 만들 수 없다
    assert_eq!(ok.status, 200);
    assert!(
        ok.headers
            .iter()
            .any(|(k, v)| *k == "Content-Type" && v == "image/webp")
    );
    assert_eq!(ok.body, b"webp-crop");
    assert_eq!(missing.status, 404);
    assert_eq!(bad, vec![400; 6]);
}
