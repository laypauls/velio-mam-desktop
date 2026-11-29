//! T-face-50~54, 126 - 얼굴 작업 등록: 스키마·꺼짐 0건·켜면 이미지만 등록·우선순위·저장·멱등 재처리·영상 상태 행 정리.
//! 분류: Business rule (꺼짐·켜짐·이미지만·우선순위) / Concurrency (멱등).

#[path = "common/ai_env.rs"]
mod ai_env;
mod common;
#[path = "common/faces_env.rs"]
mod faces_env;

use faces_env::FaceEnv;
use mam_core::faces::*;
use mam_core::jobs::{Job, JobKind, NewJob};

fn jobs(e: &FaceEnv) -> i64 {
    e.count("SELECT COUNT(*) FROM jobs WHERE kind = 'ai'")
}

#[test]
fn t_face_50_v32_creates_the_face_tables_with_defaults_off_and_plans_use_indexes() {
    // Arrange / Act
    let e = FaceEnv::new();
    let plans = |sql: &str| -> String {
        e.ai.env.read(|c| {
            let mut s = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
            s.query_map([], |r| r.get::<_, String>(3))
                .unwrap()
                .map(Result::unwrap)
                .collect::<Vec<_>>()
                .join(" | ")
        })
    };

    // Assert: 테이블·기본값
    for t in ["persons", "faces", "face_rejects", "face_task_state"] {
        assert_eq!(
            e.count(&format!(
                "SELECT COUNT(*) FROM sqlite_master WHERE name = '{t}'"
            )),
            1,
            "{t}"
        );
    }
    assert!(!e.ai.env.read(|c| is_enabled(c).unwrap()), "기본 꺼짐");
    assert!(!e.ai.env.read(|c| is_notice_accepted(c).unwrap()));
    // 새 질의의 인덱스 사용 (100만 건 기준 — 전체 스캔 금지)
    let p = plans(
        "SELECT person_id FROM persons WHERE (asset_count, person_id) < (5, 9) ORDER BY asset_count DESC, person_id DESC LIMIT 20",
    );
    assert!(p.contains("idx_persons_rank"), "{p}");
    let p = plans(
        "SELECT face_id FROM faces WHERE person_id IS 3 AND face_id > 0 ORDER BY face_id LIMIT 50",
    );
    assert!(p.contains("idx_faces_person"), "{p}");
    let p = plans("SELECT face_id FROM faces WHERE asset_id = 4");
    assert!(p.contains("idx_faces_asset"), "{p}");
    let p =
        plans("SELECT asset_id FROM face_task_state WHERE state IN ('queued', 'running') LIMIT 10");
    assert!(p.contains("idx_face_task_queued"), "{p}");
    let p = plans(
        "SELECT face_id FROM faces WHERE person_id IS NULL AND face_id > 5 ORDER BY face_id LIMIT 10",
    );
    assert!(p.contains("idx_faces_person"), "{p}");
    // 등록 질의 (queue.rs 와 같은 문장): 대기 행은 부분 인덱스로, jobs 조회는 인덱스로 — 전체 스캔 금지
    let p = plans(
        "SELECT s.asset_id FROM face_task_state s
         WHERE s.state IN ('queued', 'running')
           AND NOT EXISTS (SELECT 1 FROM jobs j WHERE j.kind = 'ai' AND j.asset_id = s.asset_id
                           AND j.status IN ('pending', 'running'))
         ORDER BY s.asset_id LIMIT 50",
    );
    assert!(
        p.contains("idx_face_task_queued") && !p.contains("SCAN j"),
        "{p}"
    );
    let p = plans(
        "SELECT s.asset_id FROM face_task_state s
         CROSS JOIN file_locations l ON l.asset_id = s.asset_id AND l.detached_at IS NULL AND l.presence = 'present'
         CROSS JOIN volumes v ON v.volume_id = l.volume_id AND v.availability = 'online'
         WHERE s.state = 'skipped' AND s.error_code IN ('source_unavailable', 'source_changed') LIMIT 2000",
    );
    assert!(p.contains("idx_face_task_waiting"), "{p}");
    // 진행 현황: 대기·실패·건너뜀은 부분 인덱스만, 전체는 COUNT(*) — done 은 빼서 구한다 (face_task_state 행을 읽는 SCAN 에 WHERE 가 없다)
    let p = plans(mam_core::faces::COUNTS_SQL);
    for idx in [
        "idx_face_task_queued",
        "idx_face_task_failed",
        "idx_face_task_waiting",
    ] {
        assert!(p.contains(idx), "{idx}: {p}");
    }
    assert!(!p.contains("SCAN s"), "{p}");
    // 색인 문서의 인물 id 부질의
    let p = plans(
        "SELECT group_concat(DISTINCT pf.person_id) FROM faces pf WHERE pf.asset_id = 4 AND pf.person_id IS NOT NULL",
    );
    assert!(p.contains("idx_faces_asset"), "{p}");
}

#[test]
fn t_face_51_disabled_means_zero_enqueue_zero_rows_and_no_analysis() {
    // Arrange: 꺼진 상태(기본)에서 자산 둘
    let e = FaceEnv::new();
    let (a, _b) = (e.add("image"), e.add("video"));

    // Act
    let results = [
        e.sched.enqueue_new_asset(a).unwrap(),
        e.sched.enqueue_existing().unwrap(),
        e.sched.enqueue_new_since_watermark().unwrap(),
        e.sched.dispatch().unwrap(),
        e.sched.requeue_waiting(true).unwrap(),
        e.sched.retry_failed().unwrap(),
    ];

    // Assert
    assert_eq!(results, [0; 6]);
    assert_eq!(e.count("SELECT COUNT(*) FROM face_task_state"), 0);
    assert_eq!(jobs(&e), 0);
    assert!(e.analyzer.calls.lock().unwrap().is_empty());
    // 켜지지 않은 채 남아 있던 얼굴 작업 행이 실행 단계에 닿아도 분석하지 않고 지운다
    e.ai.w(move |c, _| {
        c.execute(
            "INSERT INTO face_task_state (asset_id, state, updated_at) VALUES (?1, 'queued', 1)",
            [a],
        )
        .unwrap();
    });
    let job = Job {
        job_id: 1,
        kind: JobKind::Ai,
        asset_id: Some(a),
        folder_id: None,
        priority: FACE_JOB_PRIORITY,
        attempts: 0,
    };
    assert_eq!(e.step.run(&job, &|| false).unwrap(), StepOutcome::Idle);
    assert!(e.analyzer.calls.lock().unwrap().is_empty());
    assert_eq!(e.count("SELECT COUNT(*) FROM face_task_state"), 0);
}

#[test]
fn t_face_52_enabling_queues_only_images_idempotently_then_new_assets() {
    // Arrange
    let e = FaceEnv::new();
    let (img, vid, aud) = (e.add("image"), e.add("video"), e.add("audio"));
    e.set_enabled(true);

    // Act
    let first = e.sched.enqueue_existing().unwrap();
    let second = e.sched.enqueue_existing().unwrap();
    let dispatched = e.sched.dispatch().unwrap();
    let again = e.sched.dispatch().unwrap();
    let late = e.add("image");
    let new_found = e.sched.enqueue_new_since_watermark().unwrap();

    // Assert: 영상·음성은 제외, 두 번째는 0 (멱등), 작업은 AI 분석(50)보다 늦은 우선순위 55
    assert_eq!((first, second), (1, 0));
    assert_eq!(dispatched, 1);
    assert_eq!(again, 0, "이미 작업이 있는 자산은 다시 등록하지 않는다");
    assert_eq!(
        e.count("SELECT COUNT(*) FROM jobs WHERE kind = 'ai' AND priority = 55"),
        1
    );
    assert!(e.state(aud).is_none());
    assert_eq!(e.state(img).unwrap().0, "queued");
    assert!(e.state(vid).is_none());
    assert_eq!(e.sched.enqueue_new_asset(vid).unwrap(), 0);
    assert!(e.state(vid).is_none());
    assert_eq!(new_found, 1);
    assert_eq!(e.state(late).unwrap().0, "queued");
}

#[test]
fn t_face_53_face_jobs_run_after_analysis_jobs_of_equal_age() {
    // Arrange: 얼굴 작업이 먼저 등록돼도 AI 분석(우선순위 50)이 먼저 나온다
    let e = FaceEnv::new();
    let (a, b) = (e.add("image"), e.add("image"));
    e.set_enabled(true);
    e.sched.enqueue_new_asset(a).unwrap();
    e.ai.queue
        .enqueue(NewJob::for_asset(JobKind::Ai, b))
        .unwrap();

    // Act
    let first = e.ai.queue.claim_next(&[JobKind::Ai]).unwrap().unwrap();

    // Assert
    assert_eq!(first.asset_id, Some(b));
    assert_eq!(first.priority, 50);
}

#[test]
fn t_face_54_processing_stores_faces_vectors_and_crops_and_reprocessing_is_idempotent() {
    // Arrange
    let e = FaceEnv::new();
    e.set_enabled(true);

    // Act
    let id = e.process("image", &[0, 3]);
    let first_faces = e.faces_of(id);
    let raw =
        e.ai.env
            .data
            .join("faces")
            .join("sface-test")
            .join("raw.f16");

    // Assert: 얼굴 2개 + 벡터 2개(DIM*2 바이트) + 조각 2개 + done
    assert_eq!(first_faces.len(), 2);
    assert_eq!(e.state(id).unwrap().0, "done");
    assert_eq!(std::fs::metadata(&raw).unwrap().len(), 2 * 8 * 2);
    for f in &first_faces {
        assert!(crop_path(&e.ai.cache, id, *f).is_file());
    }
    let rev = e.revision(id);

    // Act 2: 같은 자산을 다시 처리 (재시도·모델 갱신 등)
    e.ai.w(move |c, _| {
        c.execute(
            "UPDATE face_task_state SET state = 'queued' WHERE asset_id = ?1",
            [id],
        )
        .unwrap();
    });
    e.sched.dispatch().unwrap();
    e.run_all();

    // Assert 2: 얼굴은 여전히 2개(교체), 예전 조각은 사라지고 새 조각만 있다. 인물이 없으니 revision 도 그대로
    let second_faces = e.faces_of(id);
    assert_eq!(second_faces.len(), 2);
    assert!(second_faces.iter().all(|f| !first_faces.contains(f)));
    assert!(!crop_path(&e.ai.cache, id, first_faces[0]).exists());
    assert!(
        second_faces
            .iter()
            .all(|f| crop_path(&e.ai.cache, id, *f).is_file())
    );
    assert_eq!(e.revision(id), rev);
    assert_eq!(e.count("SELECT COUNT(*) FROM faces"), 2);
}

#[test]
fn t_face_126_a_video_with_a_leftover_queued_row_is_skipped_as_unsupported_without_analysis() {
    // Arrange: 영상 자산에 이전 버전이 남긴 대기 행이 있다
    let e = FaceEnv::new();
    e.set_enabled(true);
    let vid = e.add("video");
    e.ai.w(move |c, _| {
        c.execute(
            "INSERT INTO face_task_state (asset_id, state, updated_at) VALUES (?1, 'queued', 1)",
            [vid],
        )
        .unwrap();
    });
    let job = Job {
        job_id: 1,
        kind: JobKind::Ai,
        asset_id: Some(vid),
        folder_id: None,
        priority: FACE_JOB_PRIORITY,
        attempts: 0,
    };

    // Act
    let out = e.step.run(&job, &|| false).unwrap();

    // Assert: 분석기를 부르지 않고 건너뜀으로 정리, 얼굴 없음
    assert_eq!(out, StepOutcome::Idle);
    assert!(e.analyzer.calls.lock().unwrap().is_empty());
    assert_eq!(
        e.state(vid),
        Some(("skipped".to_string(), Some("unsupported".to_string())))
    );
    assert_eq!(e.count("SELECT COUNT(*) FROM faces"), 0);
}
