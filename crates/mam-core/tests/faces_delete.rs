//! T-face-69~72 - 모두 삭제·끄기(데이터 유지)·원본 연결 데이터 정리.
//! 분류: Business rule (행 0·파일 0·꺼짐·재색인) / Concurrency (멱등) / 원본 보호 / 끄기 후 재켜기.

#[path = "common/ai_env.rs"]
mod ai_env;
mod common;
#[path = "common/faces_env.rs"]
mod faces_env;

use faces_env::FaceEnv;
use mam_core::faces::*;

/// 이 파일의 픽스처(같은 축 ~1 · 다른 축 ~0)는 기본값이 아니라 고정 임계값 기준이다
const GROUP_THRESHOLD: f32 = 0.50;

fn setup() -> (FaceEnv, Vec<i64>, i64) {
    let e = FaceEnv::new();
    e.set_enabled(true);
    let assets: Vec<i64> = (0..3).map(|_| e.process("image", &[0])).collect();
    e.hub.group_unassigned(GROUP_THRESHOLD).unwrap();
    let pid = e.person_of(e.faces_of(assets[0])[0]).unwrap();
    // 대기 작업 1건 (삭제가 취소해야 한다) + 이름
    let pending = e.add("image");
    e.sched.enqueue_new_asset(pending).unwrap();
    e.hub.rename(pid, Some("비밀 이름")).unwrap();
    (e, assets, pid)
}

#[test]
fn t_face_69_delete_all_removes_rows_vectors_and_crops_turns_off_and_queues_reindex_events() {
    // Arrange
    let (e, assets, _pid) = setup();
    let revs: Vec<i64> = assets.iter().map(|a| e.revision(*a)).collect();
    let raw_dir = e.ai.env.data.join("faces");
    assert!(raw_dir.exists() && e.ai.cache.join("faces").exists());
    let originals: Vec<_> = assets
        .iter()
        .map(|a| e.ai.env.vol.join(format!("ai_{a}.bin")))
        .collect();
    let snap: Vec<_> = originals
        .iter()
        .map(|p| std::fs::read(p).unwrap())
        .collect();

    // Act
    let report = e.hub.delete_all(&e.sched).unwrap();

    // Assert: 행 0, 파일 0, 꺼짐, 대기 작업 0
    for t in ["faces", "persons", "face_rejects", "face_task_state"] {
        assert_eq!(e.count(&format!("SELECT COUNT(*) FROM {t}")), 0, "{t}");
    }
    assert!(!raw_dir.exists(), "벡터 파일");
    assert!(!e.ai.cache.join("faces").exists(), "얼굴 조각 캐시");
    assert!(!e.ai.env.read(|c| is_enabled(c).unwrap()));
    assert_eq!(e.count("SELECT COUNT(*) FROM jobs WHERE kind = 'ai'"), 0);
    assert_eq!(
        (report.faces, report.persons, report.reindexed_assets),
        (3, 1, 3)
    );
    // 인물 id 가 색인돼 있던 자산은 재색인 이벤트(낮은 우선순위)를 남긴다 — 같은 revision 증가
    for (a, before) in assets.iter().zip(revs) {
        assert_eq!(e.revision(*a), before + 1);
        assert_eq!(e.outbox(*a).last(), Some(&1));
    }
    // 원본은 그대로
    for (p, bytes) in originals.iter().zip(snap) {
        assert_eq!(std::fs::read(p).unwrap(), bytes);
    }
    // 꺼졌으므로 다시 등록되지 않는다
    assert_eq!(e.sched.enqueue_existing().unwrap(), 0);
}

#[test]
fn t_face_70_delete_all_is_idempotent_and_safe_on_an_empty_database() {
    // Arrange
    let (e, _assets, _pid) = setup();

    // Act
    e.hub.delete_all(&e.sched).unwrap();
    let again = e.hub.delete_all(&e.sched).unwrap();
    let fresh = FaceEnv::new();
    let empty = fresh.hub.delete_all(&fresh.sched).unwrap();

    // Assert
    assert_eq!(again, DeleteReport::default());
    assert_eq!(empty, DeleteReport::default());
}

#[test]
fn t_face_71_turning_off_keeps_data_and_turning_on_resumes_only_the_missing_assets() {
    // Arrange: 처리한 자산 1개 + 아직 처리 못한 자산 1개
    let e = FaceEnv::new();
    e.set_enabled(true);
    let done = e.process("image", &[0]);
    let waiting = e.add("image");
    e.sched.enqueue_new_asset(waiting).unwrap();

    // Act: 끄기(데이터 유지) — 대기분만 정리
    e.set_enabled(false);
    let cancelled = e.sched.cancel_pending().unwrap();

    // Assert
    assert_eq!(cancelled, 1);
    assert_eq!(e.faces_of(done).len(), 1, "끄기는 데이터를 지우지 않는다");
    assert!(e.state(waiting).is_none());
    // 다시 켜면 처리한 자산은 건너뛰고 빠진 것만 등록한다
    e.set_enabled(true);
    assert_eq!(e.sched.enqueue_existing().unwrap(), 1);
    assert_eq!(e.state(waiting).unwrap().0, "queued");
    assert_eq!(e.state(done).unwrap().0, "done");
}

#[test]
fn t_face_72_purging_an_asset_removes_its_faces_tasks_and_crops_but_not_other_assets() {
    // Arrange
    let e = FaceEnv::new();
    e.set_enabled(true);
    let (a, b) = (e.process("image", &[0]), e.process("image", &[1]));
    let crop_a = crop_path(&e.ai.cache, a, e.faces_of(a)[0]);
    assert!(crop_a.is_file());

    // Act: 폴더 제거 등이 쓰는 연결 데이터 삭제 + 캐시 파일 삭제
    e.ai.w(move |c, clock| {
        mam_core::purge::purge_assets(c, clock.now_ms(), &[a]).unwrap();
    });
    mam_core::purge::remove_cache_files(&e.ai.cache, &[a]);

    // Assert
    assert!(e.faces_of(a).is_empty() && e.state(a).is_none());
    assert!(!crop_a.exists());
    assert_eq!(e.faces_of(b).len(), 1);
    assert!(crop_path(&e.ai.cache, b, e.faces_of(b)[0]).is_file());
}

#[test]
fn t_face_96_reconcile_fixes_person_stats_after_purges_and_drops_empty_people() {
    // Arrange: 3개 자산에 걸친 인물 하나
    let (e, assets, pid) = setup();
    let purge = |ids: Vec<i64>| {
        e.ai.w(move |c, clock| {
            mam_core::purge::purge_assets(c, clock.now_ms(), &ids).unwrap();
        });
    };
    let stats = || -> Option<(i64, i64)> {
        e.ai.env.read(|c| {
            c.query_row(
                "SELECT face_count, asset_count FROM persons WHERE person_id = ?1",
                [pid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok()
        })
    };

    // Act / Assert: 자산 하나를 정리하면 저장된 수는 낡았다가 reconcile 이 바로잡는다
    purge(vec![assets[0]]);
    assert_eq!(stats(), Some((3, 3)));
    assert_eq!(e.hub.reconcile(10).unwrap(), 1);
    assert_eq!(stats(), Some((2, 2)));
    assert_eq!(
        e.hub.reconcile(10).unwrap(),
        0,
        "바로잡은 뒤에는 할 일이 없다"
    );
    // 모두 정리하면 빈 인물이 지워진다 (목록에도 나오지 않는다)
    purge(vec![assets[1], assets[2]]);
    assert_eq!(e.hub.reconcile(10).unwrap(), 1);
    assert_eq!(stats(), None);
    assert!(e.hub.list_persons(None, None, 10).unwrap().items.is_empty());
}
