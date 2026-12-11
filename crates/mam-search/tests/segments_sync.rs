//! 구간 색인 동기화 테스트 — 실제 SQLite(마이그레이션 적용) + 임시 디렉터리 Tantivy.
//! 분류: T-moment-01 Boundary(메타 불일치·손상) / T-moment-02 Business rule(재구축 대상) / T-moment-04 Business rule(재전사) /
//! T-moment-05 Concurrency(멱등) / T-moment-06 Concurrency(역전) / T-moment-07 Business rule(삭제) /
//! T-moment-08 External(쓰기 실패 격리) / T-moment-09·10 Business rule(연쇄·첫 기동 재구축) / T-moment-21 Business rule(쿼리 계획)

use crate::common::small;

use std::path::PathBuf;
use std::sync::Arc;

use mam_db::Clock;
use mam_search::IndexOptions;
use mam_search::segments::{SegmentHandle, SegmentOptions, meta_path};
use mam_search::sync::{
    FULLTEXT_INDEX, SegmentRebuildReason, SyncConfig, SyncWorker, request_segments_rebuild,
};
use rusqlite::{Connection, params};
use tempfile::{TempDir, tempdir};

pub(crate) struct FixedClock(pub(crate) i64);
impl Clock for FixedClock {
    fn now_ms(&self) -> i64 {
        self.0
    }
}
pub(crate) const LATE: FixedClock = FixedClock(1_000_000);

pub(crate) struct Env {
    pub(crate) tmp: TempDir,
    pub(crate) conn: Connection,
}

impl Env {
    pub(crate) fn new() -> Self {
        let tmp = tempdir().unwrap();
        let mut conn = mam_db::open(&tmp.path().join("t.db")).unwrap();
        mam_db::migrate(&mut conn, &tmp.path().join("backups"), &mam_db::SystemClock).unwrap();
        conn.execute(
            "INSERT INTO volumes (volume_id, kind, volume_key, last_seen_at) VALUES (1, 'fixed', 'v1', 0)",
            [],
        )
        .unwrap();
        Self { tmp, conn }
    }

    pub(crate) fn index_dir(&self) -> PathBuf {
        self.tmp.path().join("indexes").join("tantivy")
    }

    pub(crate) fn seg_dir(&self) -> PathBuf {
        self.index_dir().with_file_name("segments")
    }

    /// 자산 색인을 연다 (구간 색인은 아직 붙이지 않음).
    pub(crate) fn worker(&self) -> (SyncWorker, bool) {
        let (w, o) = SyncWorker::open(
            &self.conn,
            &self.index_dir(),
            small(IndexOptions::all()),
            SyncConfig::default(),
        )
        .unwrap();
        (w, o.rebuilt.is_some())
    }

    /// 자산 색인 + 구간 색인. 구간 재구축 보고를 함께 돌려준다.
    pub(crate) fn full(
        &self,
    ) -> (
        SyncWorker,
        SegmentHandle,
        Option<mam_search::sync::SegmentRebuildReport>,
    ) {
        let (mut w, rebuilt) = self.worker();
        let handle = SegmentHandle::new();
        let report = w
            .attach_segments(
                &self.conn,
                &self.seg_dir(),
                handle.clone(),
                SegmentOptions::small(),
                rebuilt,
            )
            .unwrap();
        (w, handle, report)
    }
}

/// 활성 자산 + 활성 위치 + (선택) 전사 구간. 이벤트도 함께 기록한다 (앱의 쓰기 규칙 모사).
pub(crate) fn add_asset(conn: &Connection, name: &str, segs: &[&str]) -> u64 {
    let tx = conn.unchecked_transaction().unwrap();
    tx.execute(
        "INSERT INTO media_assets (media_type, file_size, modified_at, created_at, updated_at)
         VALUES ('video', 1234, 0, 0, 0)",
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
    if !segs.is_empty() {
        write_transcript(&tx, id, segs);
    }
    event(&tx, id, 1);
    tx.commit().unwrap();
    id
}

pub(crate) fn write_transcript(conn: &Connection, asset_id: u64, segs: &[&str]) {
    conn.execute(
        "DELETE FROM transcripts WHERE asset_id = ?1",
        [asset_id as i64],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO transcripts (asset_id, language, text, engine, model, created_at)
         VALUES (?1, 'ko', ?2, 'e', 'm', 0)",
        params![asset_id as i64, segs.join(" ")],
    )
    .unwrap();
    let tid = conn.last_insert_rowid();
    for (i, t) in segs.iter().enumerate() {
        conn.execute(
            "INSERT INTO transcript_segments (transcript_id, seq, start_ms, end_ms, text)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![tid, i as i64, i as i64 * 1000, i as i64 * 1000 + 900, t],
        )
        .unwrap();
    }
}

pub(crate) fn event(conn: &Connection, asset_id: u64, revision: u64) {
    conn.execute(
        "INSERT INTO search_outbox (asset_id, revision, event_type, priority, created_at)
         VALUES (?1, ?2, 'upsert', 0, 1000)",
        params![asset_id as i64, revision as i64],
    )
    .unwrap();
}

/// 재전사: 전사 교체 + revision 증가 + 이벤트 (한 트랜잭션).
pub(crate) fn retranscribe(conn: &Connection, asset_id: u64, segs: &[&str]) -> u64 {
    let tx = conn.unchecked_transaction().unwrap();
    write_transcript(&tx, asset_id, segs);
    let rev = bump_revision(&tx, asset_id);
    event(&tx, asset_id, rev);
    tx.commit().unwrap();
    rev
}

pub(crate) fn bump_revision(conn: &Connection, asset_id: u64) -> u64 {
    conn.execute(
        "UPDATE media_assets SET revision = revision + 1 WHERE asset_id = ?1",
        [asset_id as i64],
    )
    .unwrap();
    conn.query_row(
        "SELECT revision FROM media_assets WHERE asset_id = ?1",
        [asset_id as i64],
        |r| r.get::<_, i64>(0),
    )
    .unwrap() as u64
}

pub(crate) fn hits(h: &SegmentHandle, q: &str) -> Vec<(u64, u64)> {
    h.top_hits(q, Arc::new(|_| true), 1000)
        .unwrap()
        .hits
        .iter()
        .map(|x| (x.asset_id, x.seq))
        .collect()
}

pub(crate) fn progress(conn: &Connection, asset_id: u64) -> Option<u64> {
    conn.query_row(
        "SELECT applied_revision FROM index_progress WHERE index_name = ?1 AND asset_id = ?2",
        params![FULLTEXT_INDEX, asset_id as i64],
        |r| r.get::<_, i64>(0),
    )
    .ok()
    .map(|v| v as u64)
}

pub(crate) fn pending_events(conn: &Connection) -> i64 {
    conn.query_row(
        "SELECT count(*) FROM search_outbox WHERE status = 'pending'",
        [],
        |r| r.get(0),
    )
    .unwrap()
}

#[test]
fn t_moment_01_attach_creates_empty_index_and_rebuilds_on_mismatch_or_corruption() {
    // Arrange / Act: 빈 DB — 재구축 없이 빈 색인이 준비된다
    let env = Env::new();
    let (w, handle, report) = env.full();
    assert!(report.is_none());
    assert!(handle.is_ready());
    assert_eq!(w.segments().unwrap().num_docs(), 0);
    drop(w);
    drop(handle);

    // 전사가 생긴 뒤 메타 불일치 -> Mismatch 재구축
    let id = add_asset(&env.conn, "a.mp4", &["내년 예산을 확정"]);
    {
        let (w, _) = env.worker();
        w.drain(&env.conn, &LATE).unwrap();
    }
    std::fs::write(meta_path(&env.seg_dir()), "format_version=0\n").unwrap();
    let (w, handle, report) = env.full();
    let report = report.expect("mismatch must rebuild");
    assert!(matches!(report.reason, SegmentRebuildReason::Mismatch(_)));
    assert_eq!(report.docs, 1);
    assert_eq!(hits(&handle, "예산"), vec![(id, 0)]);
    drop(w);
    drop(handle);

    // 손상(Tantivy meta.json 이 쓰레기) -> OpenFailed 재구축
    std::fs::write(env.seg_dir().join("meta.json"), "{ not json").unwrap();
    let (_w, handle, report) = env.full();
    let report = report.expect("corruption must rebuild");
    assert!(
        matches!(report.reason, SegmentRebuildReason::OpenFailed(_)),
        "{:?}",
        report.reason
    );
    assert_eq!(hits(&handle, "예산"), vec![(id, 0)]);
}

#[test]
fn t_moment_02_rebuild_counts_only_active_located_non_empty_segments() {
    // Arrange: 활성 자산(빈 구간 1개 포함) / superseded / 위치 끊김 / 전사 없음
    let env = Env::new();
    let a = add_asset(&env.conn, "a.mp4", &["첫째 구간", "   ", "셋째 구간"]);
    let superseded = add_asset(&env.conn, "b.mp4", &["대체된 자산"]);
    let detached = add_asset(&env.conn, "c.mp4", &["위치 끊김"]);
    let _none = add_asset(&env.conn, "d.mp4", &[]);
    env.conn
        .execute(
            "UPDATE media_assets SET status = 'superseded' WHERE asset_id = ?1",
            [superseded as i64],
        )
        .unwrap();
    env.conn
        .execute(
            "UPDATE file_locations SET detached_at = 5 WHERE asset_id = ?1",
            [detached as i64],
        )
        .unwrap();

    // Act: 자산 색인 열기(문서 있음 -> 재구축) 후 구간 attach
    let (w, handle, report) = env.full();

    // Assert: 첫 기동(색인 비어 있음 + 전사 있음) 재구축 — 활성·위치 있음·비어 있지 않은 구간만
    let report = report.unwrap();
    assert_eq!(report.docs, 2);
    assert_eq!(w.segments().unwrap().num_docs(), 2);
    assert_eq!(hits(&handle, "구간"), vec![(a, 0), (a, 2)]);
    assert!(hits(&handle, "대체").is_empty());
    assert!(hits(&handle, "끊김").is_empty());
}

#[test]
fn t_moment_04_retranscription_leaves_no_old_segments() {
    // Arrange: 5 구간 색인
    let env = Env::new();
    let id = add_asset(
        &env.conn,
        "a.mp4",
        &["예산 하나", "예산 둘", "예산 셋", "예산 넷", "예산 다섯"],
    );
    let (w, handle, _) = env.full();
    w.drain(&env.conn, &LATE).unwrap();
    assert_eq!(hits(&handle, "예산").len(), 5);

    // Act: 재전사 5 -> 2 구간
    retranscribe(&env.conn, id, &["날씨 예보", "예산 보고"]);
    let r = w.drain(&env.conn, &LATE).unwrap();

    // Assert
    assert!(r.error.is_none());
    assert_eq!(w.segments().unwrap().num_docs(), 2);
    assert_eq!(hits(&handle, "예산"), vec![(id, 1)]);
    assert_eq!(hits(&handle, "날씨"), vec![(id, 0)]);
}

#[test]
fn t_moment_05_same_event_twice_is_idempotent() {
    // Arrange
    let env = Env::new();
    let id = add_asset(&env.conn, "a.mp4", &["예산 회의", "일정 논의"]);
    let (w, handle, _) = env.full();
    w.drain(&env.conn, &LATE).unwrap();
    let first = hits(&handle, "예산");
    let docs = w.segments().unwrap().num_docs();

    // Act: 같은 revision 의 이벤트를 다시 넣는다 (중복 이벤트 허용)
    event(&env.conn, id, 1);
    event(&env.conn, id, 1);
    let r = w.drain(&env.conn, &LATE).unwrap();

    // Assert
    assert!(r.error.is_none());
    assert_eq!(pending_events(&env.conn), 0);
    assert_eq!(hits(&handle, "예산"), first);
    assert_eq!(w.segments().unwrap().num_docs(), docs);
}

#[test]
fn t_moment_06_late_older_revision_event_does_not_revert_segments() {
    // Arrange: revision 2 까지 반영
    let env = Env::new();
    let id = add_asset(&env.conn, "a.mp4", &["옛 자막"]);
    let (w, handle, _) = env.full();
    w.drain(&env.conn, &LATE).unwrap();
    let rev = retranscribe(&env.conn, id, &["새 자막"]);
    w.drain(&env.conn, &LATE).unwrap();
    assert_eq!(progress(&env.conn, id), Some(rev));

    // Act: 낮은 revision 의 이벤트가 늦게 도착
    event(&env.conn, id, 1);
    let r = w.drain(&env.conn, &LATE).unwrap();

    // Assert
    assert!(r.error.is_none());
    assert_eq!(hits(&handle, "새"), vec![(id, 0)]);
    assert!(hits(&handle, "옛").is_empty());
}

#[test]
fn t_moment_07_deleted_and_purged_assets_leave_no_segments() {
    // Arrange
    let env = Env::new();
    let soft = add_asset(&env.conn, "a.mp4", &["소프트 삭제"]);
    let hard = add_asset(&env.conn, "b.mp4", &["영구 삭제"]);
    let keep = add_asset(&env.conn, "c.mp4", &["유지 자막"]);
    let (w, handle, _) = env.full();
    w.drain(&env.conn, &LATE).unwrap();
    assert_eq!(w.segments().unwrap().num_docs(), 3);

    // Act: 소프트 삭제(상태 변경 + revision) / 영구 삭제(행 삭제 -> 전사 CASCADE) + 이벤트
    let tx = env.conn.unchecked_transaction().unwrap();
    tx.execute(
        "UPDATE media_assets SET status = 'deleted' WHERE asset_id = ?1",
        [soft as i64],
    )
    .unwrap();
    let rev = bump_revision(&tx, soft);
    event(&tx, soft, rev);
    // 영구 삭제(purge) — 전사 행을 지우고 자산은 `deleted` + revision 증가 (`purge/linked.rs` 와 같은 순서)
    tx.execute(
        "DELETE FROM transcript_segments WHERE transcript_id IN
           (SELECT transcript_id FROM transcripts WHERE asset_id = ?1)",
        [hard as i64],
    )
    .unwrap();
    tx.execute("DELETE FROM transcripts WHERE asset_id = ?1", [hard as i64])
        .unwrap();
    tx.execute(
        "UPDATE media_assets SET status = 'deleted' WHERE asset_id = ?1",
        [hard as i64],
    )
    .unwrap();
    let rev = bump_revision(&tx, hard);
    event(&tx, hard, rev);
    tx.commit().unwrap();
    let r = w.drain(&env.conn, &LATE).unwrap();

    // Assert
    assert!(r.error.is_none());
    assert_eq!(w.segments().unwrap().num_docs(), 1);
    assert_eq!(hits(&handle, "삭제"), vec![]);
    assert_eq!(hits(&handle, "유지"), vec![(keep, 0)]);
}

#[test]
fn t_moment_08_segment_write_failure_is_isolated_and_recovered_by_maintain() {
    // Arrange
    let env = Env::new();
    let id = add_asset(&env.conn, "a.mp4", &["옛 자막"]);
    let (w, handle, _) = env.full();
    w.drain(&env.conn, &LATE).unwrap();
    let seg = w.segments().unwrap();
    assert!(!seg.is_dirty());

    // Act: 구간 commit 을 실패시킨 채 재전사 배치를 처리
    seg.inject_commit_failures(1);
    let rev = retranscribe(&env.conn, id, &["새 자막", "추가 자막"]);
    let r = w.drain(&env.conn, &LATE).unwrap();

    // Assert: 자산 색인은 정상 진행 — 진행률 상승·이벤트 done·배치 오류 없음 / 구간은 dirty + 표지
    assert!(r.error.is_none(), "{:?}", r.error);
    assert!(r.events_done > 0);
    assert_eq!(pending_events(&env.conn), 0);
    assert_eq!(progress(&env.conn, id), Some(rev));
    assert!(seg.is_dirty());
    assert!(
        env.seg_dir()
            .with_file_name("segments.rebuild-requested")
            .is_file()
    );
    assert_eq!(hits(&handle, "옛"), vec![(id, 0)], "stale until maintain");

    // Act: 유휴 점검
    let rebuilt = w.maintain_segments(&env.conn).unwrap().unwrap();

    // Assert: SQLite 기준으로 복구
    assert_eq!(rebuilt.reason, SegmentRebuildReason::Dirty);
    assert_eq!(rebuilt.docs, 2);
    assert!(!seg.is_dirty());
    assert!(
        !env.seg_dir()
            .with_file_name("segments.rebuild-requested")
            .exists()
    );
    assert!(hits(&handle, "옛").is_empty());
    assert_eq!(hits(&handle, "자막"), vec![(id, 0), (id, 1)]);
    // 점검은 dirty 가 아니면 아무것도 하지 않는다
    assert!(w.maintain_segments(&env.conn).unwrap().is_none());
}

#[test]
fn t_moment_08b_persisted_marker_forces_rebuild_on_next_open() {
    // Arrange: 구간이 색인된 상태에서 SQLite 만 바뀌고(구간 쓰기 실패) 표지가 남은 채 종료
    let env = Env::new();
    let id = add_asset(&env.conn, "a.mp4", &["옛 자막"]);
    {
        let (w, _, _) = env.full();
        w.drain(&env.conn, &LATE).unwrap();
    }
    write_transcript(&env.conn, id, &["새 자막"]);
    request_segments_rebuild(&env.seg_dir()).unwrap();

    // Act
    let (_w, handle, report) = env.full();

    // Assert
    assert_eq!(report.unwrap().reason, SegmentRebuildReason::Requested);
    assert_eq!(hits(&handle, "새"), vec![(id, 0)]);
    assert!(hits(&handle, "옛").is_empty());
}

#[test]
fn t_moment_09_fulltext_rebuild_cascades_to_segments() {
    // Arrange
    let env = Env::new();
    let id = add_asset(&env.conn, "a.mp4", &["예산 회의"]);
    let (w, handle, _) = env.full();
    w.drain(&env.conn, &LATE).unwrap();

    // 기동 시: 자산 색인이 재구축됐다고 알리면 구간도 재구축한다
    drop(w);
    drop(handle); // 옛 핸들의 리더가 폴더를 잡고 있으면 교체할 수 없다
    let (mut w2, _) = env.worker();
    let report = w2
        .attach_segments(
            &env.conn,
            &env.seg_dir(),
            SegmentHandle::new(),
            SegmentOptions::small(),
            true,
        )
        .unwrap()
        .unwrap();
    assert_eq!(report.reason, SegmentRebuildReason::FulltextRebuilt);
    assert_eq!(report.docs, 1);

    // 실행 중 자산 색인 재구축 -> 구간 dirty -> maintain 이 재구축
    w2.rebuild(&env.conn).unwrap();
    assert!(w2.segments().unwrap().is_dirty());
    write_transcript(&env.conn, id, &["예산 회의", "추가 구간"]);
    let r = w2.maintain_segments(&env.conn).unwrap().unwrap();
    assert_eq!(r.docs, 2);
}

#[test]
fn t_moment_10_first_start_after_update_builds_segments_from_sqlite() {
    // Arrange: 구간 색인 도입 전 버전이 남긴 전사 (segments 폴더 없음)
    let env = Env::new();
    let a = add_asset(&env.conn, "a.mp4", &["기존 전사 하나"]);
    let b = add_asset(&env.conn, "b.mp4", &["기존 전사 둘"]);
    {
        // 자산 색인은 이미 최신 (재구축 아님)
        let (w, _) = env.worker();
        w.drain(&env.conn, &LATE).unwrap();
    }
    assert!(!env.seg_dir().exists());

    // Act
    let (w, handle, report) = env.full();

    // Assert
    let report = report.unwrap();
    assert_eq!(report.reason, SegmentRebuildReason::EmptyWithData);
    assert_eq!(report.docs, 2);
    assert!(handle.is_ready());
    assert_eq!(hits(&handle, "전사"), vec![(a, 0), (b, 0)]);
    assert!(!w.segments().unwrap().is_dirty());

    // 다시 열면(색인에 문서가 있음) 재구축하지 않는다
    drop(w);
    drop(handle);
    let (_w, _h, report) = env.full();
    assert!(report.is_none());
}

#[test]
fn t_moment_21_query_plans_use_indexes_not_full_segment_scans() {
    // Arrange
    let env = Env::new();
    let plan = |sql: &str, p: &[&dyn rusqlite::ToSql]| -> String {
        let mut stmt = env
            .conn
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap();
        stmt.query_map(p, |r| r.get::<_, String>(3))
            .unwrap()
            .map(Result::unwrap)
            .collect::<Vec<_>>()
            .join(" | ")
    };

    // Act / Assert: 배치 로드 — json_each 가 구동, transcripts·segments 는 인덱스 탐색 (자동 인덱스·전체 스캔 없음)
    let batch = plan(
        mam_search::sync::segment_load::SEGMENTS_BY_IDS_SQL,
        &[&"[1,2,3]"],
    );
    assert!(batch.contains("VIRTUAL TABLE"), "{batch}");
    assert!(!batch.contains("AUTOMATIC"), "{batch}");
    assert!(
        !batch.contains("SCAN s") && !batch.contains("SCAN transcript_segments"),
        "{batch}"
    );
    assert!(
        batch.contains("SEARCH s") || batch.contains("SEARCH transcript_segments"),
        "{batch}"
    );

    // 재구축 스트림 — 구간은 전사 단위 인덱스 탐색 (구간 테이블을 거꾸로 전체 스캔하지 않는다), 자동 인덱스 없음
    let all = plan(mam_search::sync::segment_load::ALL_SEGMENTS_SQL, &[]);
    assert!(!all.contains("AUTOMATIC"), "{all}");
    assert!(
        !all.contains("SCAN s") && !all.contains("SCAN transcript_segments"),
        "{all}"
    );
    assert!(
        all.contains("SEARCH s") || all.contains("SEARCH transcript_segments"),
        "{all}"
    );
    // 정렬을 위한 임시 B-tree 없이 asset_id 순서로 흐른다
    assert!(!all.contains("TEMP B-TREE"), "{all}");

    // 첫 기동 점검 — EXISTS 라 하나를 찾으면 멈춘다
    let any = plan(mam_search::sync::segment_load::ANY_SEGMENT_SQL, &[]);
    assert!(!any.contains("AUTOMATIC"), "{any}");
}
