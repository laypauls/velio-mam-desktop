//! T-face-105 ~ 110 - 후속 보강: 진행 현황 계수·우선순위 흡수·원본 변경 감지·묶기 커서 저장·복원 정합성.
//! 분류: Business rule (done = 전체 − 나머지, 우선순위 승격) / External (디스크 변경·벡터 파일 손상) / Concurrency (재시작 뒤 이어하기).

#[path = "common/ai_env.rs"]
mod ai_env;
mod common;
#[path = "common/faces_env.rs"]
mod faces_env;

use faces_env::FaceEnv;
use mam_core::faces::*;

/// 이 파일의 픽스처(같은 축 ~1 · 다른 축 ~0)는 기본값이 아니라 고정 임계값 기준이다
const GROUP_THRESHOLD: f32 = 0.50;
use mam_core::jobs::{JobKind, NewJob};

fn priority_of(e: &FaceEnv, asset: i64) -> i64 {
    e.count(&format!(
        "SELECT priority FROM jobs WHERE kind = 'ai' AND asset_id = {asset} AND status = 'pending'"
    ))
}

#[test]
fn t_face_105_counts_derive_done_from_the_total_and_match_every_state() {
    // Arrange: done 2, queued 1, running 1, failed 1, skipped 1
    let e = FaceEnv::new();
    e.set_enabled(true);
    let (a, b) = (e.process("image", &[0]), e.process("image", &[1]));
    let others: Vec<i64> = (0..4).map(|_| e.add("image")).collect();
    for (id, state) in others
        .iter()
        .zip(["queued", "running", "failed", "skipped"])
    {
        let (id, state) = (*id, state.to_string());
        e.ai.w(move |c, _| {
            c.execute(
                "INSERT INTO face_task_state (asset_id, state, updated_at) VALUES (?1, ?2, 1)",
                rusqlite::params![id, state],
            )
            .unwrap();
        });
    }

    // Act
    let counts = e.hub.counts().unwrap();

    // Assert
    assert_eq!(
        (counts.done, counts.queued, counts.failed, counts.skipped),
        (2, 2, 1, 1)
    );
    assert_eq!((counts.faces, counts.persons), (2, 0));
    assert_eq!(e.state(a).unwrap().0, "done");
    assert_eq!(e.state(b).unwrap().0, "done");
    // 빈 DB 에서도 음수가 없다
    let empty = FaceEnv::new();
    assert_eq!(empty.hub.counts().unwrap(), FaceCounts::default());
}

#[test]
fn t_face_107_an_ai_enqueue_promotes_a_pending_face_only_job_but_never_demotes() {
    // Arrange: 얼굴 전용 작업(55)이 대기 중
    let e = FaceEnv::new();
    e.set_enabled(true);
    let (a, b) = (e.add("image"), e.add("image"));
    e.sched.enqueue_new_asset(a).unwrap();
    assert_eq!(priority_of(&e, a), 55);

    // Act: 같은 자산의 AI 분석 등록이 합쳐진다 / 반대로 AI 작업(50)이 있는 자산에 얼굴 등록
    let merged =
        e.ai.queue
            .enqueue(NewJob::for_asset(JobKind::Ai, a))
            .unwrap();
    e.ai.queue
        .enqueue(NewJob::for_asset(JobKind::Ai, b))
        .unwrap();
    e.sched.enqueue_new_asset(b).unwrap();
    e.sched.dispatch().unwrap();

    // Assert: 새 행은 만들지 않고(합침) 우선순위만 50 으로, 낮추지는 않는다
    assert!(!merged);
    assert_eq!(
        e.count(&format!("SELECT COUNT(*) FROM jobs WHERE asset_id = {a}")),
        1
    );
    assert_eq!(priority_of(&e, a), 50);
    assert_eq!(priority_of(&e, b), 50);
    // 실행 중인 작업은 건드리지 않는다
    let running = e.ai.queue.claim_next(&[JobKind::Ai]).unwrap().unwrap();
    e.ai.queue
        .enqueue(NewJob::for_asset(JobKind::Ai, running.asset_id.unwrap()))
        .unwrap();
    assert_eq!(
        e.count(&format!(
            "SELECT priority FROM jobs WHERE job_id = {} AND status = 'running'",
            running.job_id
        )),
        50
    );
}

#[test]
fn t_face_108_a_source_whose_size_or_mtime_differs_from_the_database_is_not_analysed() {
    // Arrange: 스캔이 아직 반영하지 못한 변경 (DB 크기 ≠ 디스크)
    let e = FaceEnv::new();
    e.set_enabled(true);
    *e.analyzer.axes.lock().unwrap() = vec![0];
    let id = e.add("image");
    std::fs::write(
        e.source_path(id),
        b"changed after the scan, longer than before",
    )
    .unwrap();
    e.sched.enqueue_new_asset(id).unwrap();

    // Act
    e.run_all();

    // Assert: 분석하지 않고 건너뜀
    assert_eq!(
        e.state(id),
        Some(("skipped".into(), Some("source_changed".into())))
    );
    assert!(e.analyzer.calls.lock().unwrap().is_empty());

    // Act 2: 스캔이 DB 를 갱신하면 재대기 루프가 다시 처리한다
    e.sync_stat(id);
    assert_eq!(e.sched.requeue_waiting(true).unwrap(), 1);
    e.sched.dispatch().unwrap();
    e.run_all();
    assert_eq!(e.state(id).unwrap().0, "done");
    assert_eq!(e.faces_of(id).len(), 1);
}

#[test]
fn t_face_109_the_grouping_cursor_survives_a_restart() {
    // Arrange: 미분류 얼굴 3개 (서로 다른 사람)
    let e = FaceEnv::new();
    e.set_enabled(true);
    for axis in [0usize, 3, 6] {
        e.process("image", &[axis]);
    }
    let last = e.hub.max_face_id().unwrap();

    // Act: 한 번 돌고 "재시작" (같은 DB 에 새 허브)
    let first = e.hub.group_unassigned(GROUP_THRESHOLD).unwrap();
    let in_progress = e.hub.group_in_progress().unwrap();
    let restarted = FaceHub::new(
        std::sync::Arc::clone(&e.ai.env.pool),
        e.ai.env.clock.clone(),
        e.ai.env.data.clone(),
        e.ai.cache.clone(),
    );
    let stored =
        e.count("SELECT CAST(value AS INTEGER) FROM settings WHERE key = 'faces.groupCursor'");
    let second = restarted.group_unassigned(GROUP_THRESHOLD).unwrap();

    // Assert: 저장된 커서에서 이어 시작해 처음부터 다시 보지 않고, 한 바퀴가 끝나면 0
    assert_eq!((first.examined, in_progress, stored), (3, true, last));
    assert_eq!(second.examined, 0);
    assert!(!restarted.group_in_progress().unwrap());
    // 모두 삭제하면 커서도 사라진다
    e.hub.group_unassigned(GROUP_THRESHOLD).unwrap();
    e.hub.delete_all(&e.sched).unwrap();
    assert_eq!(
        e.count("SELECT COUNT(*) FROM settings WHERE key = 'faces.groupCursor'"),
        0
    );
}

/// 같은 사람 얼굴 3개(자산 3개)를 처리·묶고 벡터 파일 경로를 돌려준다
fn trio(e: &FaceEnv) -> (Vec<i64>, std::path::PathBuf) {
    let assets: Vec<i64> = (0..3).map(|_| e.process("image", &[2])).collect();
    e.hub.group_unassigned(GROUP_THRESHOLD).unwrap();
    let raw =
        e.ai.env
            .data
            .join("faces")
            .join("sface-test")
            .join("raw.f16");
    (assets, raw)
}

#[test]
fn t_face_110_faces_pointing_outside_a_truncated_or_missing_vector_file_are_dropped_and_requeued() {
    // Arrange: 레코드 하나 = 8차원 x 2바이트 = 16바이트. 첫 레코드만 남기고 파일을 자른다 (복원·손상)
    let e = FaceEnv::new();
    e.set_enabled(true);
    let (assets, raw) = trio(&e);
    assert_eq!(
        e.hub.verify_vectors().unwrap(),
        VerifyReport::default(),
        "정상 파일은 건드리지 않는다"
    );
    std::fs::OpenOptions::new()
        .write(true)
        .open(&raw)
        .unwrap()
        .set_len(16)
        .unwrap();
    let crops: Vec<_> = assets.iter().map(|a| crop_dir(&e.ai.cache, *a)).collect();

    // Act
    let report = e.hub.verify_vectors().unwrap();

    // Assert: 파일 밖을 가리키던 2개 자산의 얼굴·조각이 사라지고 다시 대기, 첫 자산은 그대로
    assert_eq!((report.faces, report.assets, report.requeued), (2, 2, 2));
    assert_eq!(e.faces_of(assets[0]).len(), 1);
    for a in &assets[1..] {
        assert!(e.faces_of(*a).is_empty());
        assert_eq!(e.state(*a).unwrap().0, "queued");
    }
    assert!(crops[0].exists() && !crops[1].exists() && !crops[2].exists());
    let persons = e.hub.list_persons(None, None, 10).unwrap();
    assert_eq!(persons.items.len(), 1);
    assert_eq!(
        persons.items[0].face_count, 1,
        "인물 통계가 남은 얼굴 수에 맞춰진다"
    );
    // 지워진 자산은 색인에서 인물이 빠지도록 revision/outbox 가 남는다
    assert_eq!(e.outbox(assets[1]).last(), Some(&1));
    assert_eq!(
        e.hub.verify_vectors().unwrap(),
        VerifyReport::default(),
        "두 번째는 할 일이 없다 (멱등)"
    );

    // Act 2: 파일이 아예 없다 -> 남은 얼굴도 정리
    std::fs::remove_dir_all(e.ai.env.data.join("faces")).unwrap();
    let all = e.hub.verify_vectors().unwrap();
    assert_eq!((all.faces, all.assets), (1, 1));
    assert_eq!(e.count("SELECT COUNT(*) FROM faces"), 0);
    assert_eq!(
        e.count("SELECT COUNT(*) FROM persons"),
        0,
        "얼굴이 없는 인물은 사라진다"
    );
    assert_eq!(
        e.count("SELECT COUNT(*) FROM face_task_state WHERE state = 'queued'"),
        3
    );
}

#[test]
fn t_face_111_when_faces_are_off_orphan_rows_are_dropped_without_requeueing_and_bad_ids_are_rejected()
 {
    // Arrange: 꺼진 상태 + 파일 없음, 그리고 경로 탈출 모델 ID 를 가진 손상 행
    let e = FaceEnv::new();
    e.set_enabled(true);
    let (assets, _raw) = trio(&e);
    e.ai.w(|c, _| {
        c.execute("UPDATE faces SET model_id = '../evil' WHERE face_id = (SELECT MIN(face_id) FROM faces)", [])
            .unwrap();
    });
    e.set_enabled(false);
    std::fs::remove_dir_all(e.ai.env.data.join("faces")).unwrap();

    // Act
    let report = e.hub.verify_vectors().unwrap();

    // Assert: 모두 정리, 대기 행은 만들지 않는다 (다시 켤 때 enqueue_existing 이 등록)
    assert_eq!((report.faces, report.assets, report.requeued), (3, 3, 0));
    assert_eq!(e.count("SELECT COUNT(*) FROM face_task_state"), 0);
    for a in assets {
        assert!(e.faces_of(a).is_empty());
    }
    e.set_enabled(true);
    assert_eq!(e.sched.enqueue_existing().unwrap(), 3);
}

fn script_face(e: &FaceEnv, axis: usize, quality: f32) {
    let mut f = faces_env::face_at(axis, None);
    f.quality = quality;
    e.analyzer.script.lock().unwrap().push_back(Ok(vec![f]));
}

fn quality_of(e: &FaceEnv, face: i64) -> f64 {
    e.ai.env.read(|c| {
        c.query_row(
            "SELECT quality FROM faces WHERE face_id = ?1",
            [face],
            |r| r.get(0),
        )
        .unwrap()
    })
}

#[test]
fn t_face_124_low_quality_faces_are_stored_but_never_grouped_automatically() {
    // Arrange: 고품질 같은 사람 얼굴 3개 -> 인물 하나
    let e = FaceEnv::new();
    e.set_enabled(true);
    let assets: Vec<i64> = (0..3).map(|_| e.process("image", &[2])).collect();
    e.hub.group_unassigned(GROUP_THRESHOLD).unwrap();
    let pid = e.person_of(e.faces_of(assets[0])[0]).unwrap();

    // Act 1: 같은 사람이지만 품질이 낮은 새 얼굴 — 처리 즉시 지정(persist)되지 않는다
    let low = e.add("image");
    script_face(&e, 2, GROUP_MIN_QUALITY - 0.01);
    e.sched.enqueue_new_asset(low).unwrap();
    e.run_all();
    let low_face = e.faces_of(low)[0];
    // 경계: 임계값 이상이면 지정된다
    let edge = e.add("image");
    script_face(&e, 2, GROUP_MIN_QUALITY);
    e.sched.enqueue_new_asset(edge).unwrap();
    e.run_all();

    // Assert
    assert_eq!(e.person_of(low_face), None);
    assert!(
        (quality_of(&e, low_face) - f64::from(GROUP_MIN_QUALITY - 0.01)).abs() < 1e-6,
        "품질이 저장된다"
    );
    assert_eq!(e.person_of(e.faces_of(edge)[0]), Some(pid));

    // Act 2: 미분류끼리 묶기 — 저품질 둘은 서로 닮아도 묶이지 않고, 고품질 둘은 묶인다
    for _ in 0..2 {
        let a = e.add("image");
        script_face(&e, 5, 0.3);
        e.sched.enqueue_new_asset(a).unwrap();
    }
    e.run_all();
    let rep = e.hub.group_unassigned(GROUP_THRESHOLD).unwrap();
    assert_eq!((rep.new_persons, rep.joined), (0, 0), "{rep:?}");
    assert_eq!(
        e.count("SELECT COUNT(*) FROM faces WHERE person_id IS NULL"),
        3
    );
    for _ in 0..2 {
        let a = e.add("image");
        script_face(&e, 5, 0.9);
        e.sched.enqueue_new_asset(a).unwrap();
    }
    e.run_all();
    let rep = e.hub.group_unassigned(GROUP_THRESHOLD).unwrap();
    assert_eq!((rep.new_persons, rep.grouped), (1, 2), "{rep:?}");
    assert_eq!(
        e.count("SELECT COUNT(*) FROM faces WHERE person_id IS NULL"),
        3,
        "저품질 3개는 미분류로 남는다"
    );
}

#[test]
fn t_face_125_a_result_that_cannot_be_stored_ends_as_failed_with_a_fixed_code_after_the_retry_limit()
 {
    // Arrange: 차원이 틀린 벡터 -> persist 가 거부한다 (저장 오류)
    let e = FaceEnv::new();
    e.set_enabled(true);
    let id = e.add("image");
    e.sched.enqueue_new_asset(id).unwrap();
    let bad = |e: &FaceEnv| {
        let mut f = faces_env::face_at(0, None);
        f.embedding.truncate(3);
        e.analyzer.script.lock().unwrap().push_back(Ok(vec![f]));
    };
    let job = |attempts| mam_core::jobs::Job {
        job_id: 1,
        kind: JobKind::Ai,
        asset_id: Some(id),
        folder_id: None,
        priority: FACE_JOB_PRIORITY,
        attempts,
    };

    // Act / Assert: 한도 전에는 오류를 돌려 대기열이 다시 시도하고, 한도에서는 failed + 고정 코드
    bad(&e);
    assert!(e.step.run(&job(0), &|| false).is_err());
    assert_ne!(e.state(id).unwrap().0, "failed");
    bad(&e);
    assert_eq!(e.step.run(&job(4), &|| false).unwrap(), StepOutcome::Idle);
    assert_eq!(
        e.state(id),
        Some(("failed".into(), Some("store_failed".into())))
    );
    assert_eq!(e.count("SELECT COUNT(*) FROM faces"), 0);
}
