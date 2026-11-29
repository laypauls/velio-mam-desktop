//! 구간 색인 복구·백오프·불필요한 commit 방지 테스트 — 실제 SQLite + 임시 디렉터리 Tantivy.
//! 분류: T-moment-22 External(교체 실패·중단 뒤 다음 기동) / T-moment-23 Time(주입한 시각의 지수 백오프) /
//! T-moment-24 Business rule(구간 없는 자산은 commit 하지 않음)

use crate::segments_sync::{Env, LATE, add_asset, bump_revision, event, hits, write_transcript};

use mam_search::segments::{SegmentHandle, SegmentOptions};
use mam_search::sync::SegmentRebuildReason;
use rusqlite::{Connection, params};

fn add_image(conn: &Connection, name: &str) -> u64 {
    let tx = conn.unchecked_transaction().unwrap();
    tx.execute(
        "INSERT INTO media_assets (media_type, file_size, modified_at, created_at, updated_at)
         VALUES ('image', 10, 0, 0, 0)",
        [],
    )
    .unwrap();
    let id = tx.last_insert_rowid() as u64;
    tx.execute(
        "INSERT INTO file_locations (asset_id, volume_id, rel_path, path_key, last_seen_at)
         VALUES (?1, 1, ?2, lower(?2), 0)",
        params![id as i64, name],
    )
    .unwrap();
    event(&tx, id, 1);
    tx.commit().unwrap();
    id
}

fn marker(env: &Env) -> std::path::PathBuf {
    env.seg_dir().with_file_name("segments.rebuild-requested")
}

/// 옛 구간이 색인된 뒤 SQLite 의 전사가 바뀐(백업 복원) 상태에서, 옛 핸들(blocker)의 리더가 폴더를 잡고 있어 교체(rename)가 거부되는 재시작.
fn blocked_restart(
    env: &Env,
) -> (
    mam_search::sync::SyncWorker,
    SegmentHandle,
    SegmentHandle,
    u64,
) {
    let id = add_asset(&env.conn, "a.mp4", &["옛 자막"]);
    let (w, blocker, _) = env.full();
    w.drain(&env.conn, &LATE).unwrap();
    drop(w);
    write_transcript(&env.conn, id, &["복원된 자막"]);
    let (mut w2, _) = env.worker();
    let handle2 = SegmentHandle::new();
    let report = w2
        .attach_segments(
            &env.conn,
            &env.seg_dir(),
            handle2.clone(),
            SegmentOptions::small(),
            true,
        )
        .expect("a failed rebuild must not fail the attach");
    assert!(report.is_none());
    (w2, handle2, blocker, id)
}

#[test]
fn t_moment_22_failed_rebuild_keeps_marker_and_next_start_rebuilds() {
    // Arrange / Act: 자산 색인이 재구축된 재시작에서 구간 교체가 실패한다
    let env = Env::new();
    let (w2, handle2, blocker, id) = blocked_restart(&env);

    // Assert: 붙어 있고(세션 안 재시도 가능) dirty + 표지 유지, 옛 색인은 그대로 검색된다
    let seg = w2
        .segments()
        .expect("attached even though the rebuild failed");
    assert!(seg.is_dirty());
    assert_eq!(seg.consecutive_failures(), 1);
    assert!(marker(&env).is_file(), "marker survives the failed rebuild");
    assert_eq!(hits(&handle2, "옛"), vec![(id, 0)]);
    drop(w2);
    drop(handle2);
    drop(blocker);

    // Act: 다음 기동 (자산 색인은 재구축 아님) - 표지만으로 재구축한다
    let (_w3, handle3, report) = env.full();

    // Assert
    assert_eq!(report.unwrap().reason, SegmentRebuildReason::Requested);
    assert_eq!(hits(&handle3, "복원"), vec![(id, 0)]);
    assert!(hits(&handle3, "옛").is_empty());
    assert!(!marker(&env).exists(), "marker removed only after success");
}

#[test]
fn t_moment_23_idle_retry_backs_off_with_injected_time_and_recovers() {
    // Arrange: 위와 같은 실패 상태
    let env = Env::new();
    let (w2, handle2, blocker, id) = blocked_restart(&env);
    let seg = w2.segments().unwrap();
    let attempts = seg.rebuild_attempts();
    let t1 = seg.next_attempt_ms();

    // Act / Assert: 다음 시도 시각 전에는 재구축을 시작하지 않는다
    assert!(seg.maintain_at(&env.conn, t1 - 1).unwrap().is_none());
    assert_eq!(
        seg.rebuild_attempts(),
        attempts,
        "no attempt before the due time"
    );

    // 시각이 되면 시도하고 (계속 실패) 대기가 두 배로 늘어난다: 10초 -> 20초
    assert!(seg.maintain_at(&env.conn, t1).is_err());
    assert_eq!(seg.consecutive_failures(), 2);
    assert_eq!(seg.next_attempt_ms(), t1 + 10_000);
    let t2 = seg.next_attempt_ms();
    assert!(seg.maintain_at(&env.conn, t2 - 1).unwrap().is_none());
    assert!(seg.maintain_at(&env.conn, t2).is_err());
    assert_eq!(seg.next_attempt_ms(), t2 + 20_000);
    assert!(seg.is_dirty() && marker(&env).is_file());

    // 원인이 사라지면 다음 시도에서 복구하고 실패 기록을 지운다
    drop(blocker);
    let t3 = seg.next_attempt_ms();
    let r = seg.maintain_at(&env.conn, t3).unwrap().unwrap();
    assert_eq!(r.reason, SegmentRebuildReason::Dirty);
    assert_eq!(seg.consecutive_failures(), 0);
    assert_eq!(seg.next_attempt_ms(), 0);
    assert!(!seg.is_dirty() && !marker(&env).exists());
    assert_eq!(hits(&handle2, "복원"), vec![(id, 0)]);
}

#[test]
fn t_moment_24_assets_without_segments_do_not_trigger_a_segment_commit() {
    // Arrange: 구간 commit 을 한 번 실패시키도록 걸어 둔다 - commit 이 일어나면 소비돼 dirty 가 된다
    let env = Env::new();
    let (w, handle, _) = env.full();
    let seg = w.segments().unwrap();
    seg.inject_commit_failures(1);

    // Act: 이미지와 전사 없는 동영상만 있는 배치
    for i in 0..5 {
        add_image(&env.conn, &format!("img{i}.jpg"));
    }
    add_asset(&env.conn, "silent.mp4", &[]);
    let r = w.drain(&env.conn, &LATE).unwrap();

    // Assert: 자산 색인은 반영했고 구간 commit 은 시도조차 하지 않았다 (주입한 실패가 그대로 남아 있다)
    assert!(r.error.is_none());
    assert_eq!(r.upserted, 6);
    assert!(!seg.is_dirty(), "no segment commit was attempted");
    assert_eq!(seg.num_docs(), 0);

    // 대조군: 구간이 있는 자산이 오면 commit 이 일어나 주입한 실패를 소비한다 -> dirty -> 점검이 복구
    let id = add_asset(&env.conn, "talk.mp4", &["대화 내용"]);
    w.drain(&env.conn, &LATE).unwrap();
    assert!(seg.is_dirty());
    seg.maintain_at(&env.conn, i64::MAX / 2).unwrap().unwrap();
    assert_eq!(hits(&handle, "대화"), vec![(id, 0)]);

    // 전사를 지운 자산은 (색인에 문서가 있으므로) 구간이 정상적으로 삭제된다
    let tx = env.conn.unchecked_transaction().unwrap();
    tx.execute("DELETE FROM transcript_segments", []).unwrap();
    tx.execute("DELETE FROM transcripts", []).unwrap();
    let rev = bump_revision(&tx, id);
    event(&tx, id, rev);
    tx.commit().unwrap();
    w.drain(&env.conn, &LATE).unwrap();
    assert_eq!(seg.num_docs(), 0);
}
