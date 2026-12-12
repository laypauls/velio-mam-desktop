//! Outbox 유지보수 — 실패 이벤트 부활(T-outbox-r01~r04)과 `done` 행 정리(T-outbox-c01~c06).
//!
//! 분류: Happy (r01, c01) / Business rule (r02 역전 없음, c03 비활성 플러그인 커서·손상 커서, c05 EQP, c06 피드 보존) /
//! Concurrency·멱등 (r03) / Time (r04) / Boundary (c02 빈 표·최대 행, c04 창 초과).
//! 실제 SQLite(마이그레이션 적용) + 임시 디렉터리 Tantivy. 시계는 고정 값을 넘긴다.

use std::path::PathBuf;

use mam_db::Clock;
use mam_db::plugin_tasks::{feed_batch, pending_count};
use mam_search::sync::{
    DONE_KEEP_MS, FOLD_APPLIED_SQL, FULLTEXT_INDEX, HAS_FAILED_SQL, PURGE_EVERY_MS, PURGE_SQL,
    PURGE_WINDOW, PurgeState, REVIVE_EVERY_MS, REVIVE_SQL, Schedule, SyncConfig, SyncWorker,
    purge_done, purge_window, revive_failed,
};
use mam_search::{IndexOptions, SearchIndex};
use rusqlite::{Connection, params};
use tempfile::{TempDir, tempdir};

use crate::common::small;

const NOW: i64 = 1_800_000_000_000;
const DAY: i64 = 24 * 3_600_000;
const OLD: i64 = NOW - 8 * DAY;
const YOUNG: i64 = NOW - DAY;

struct LateClock;
impl Clock for LateClock {
    fn now_ms(&self) -> i64 {
        NOW
    }
}

struct Env {
    tmp: TempDir,
    conn: Connection,
}

impl Env {
    fn new() -> Self {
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

    fn worker(&self) -> SyncWorker {
        let dir: PathBuf = self.tmp.path().join("idx");
        let index = SearchIndex::open_or_create(&dir, small(IndexOptions::all())).unwrap();
        SyncWorker::new(
            index,
            &dir,
            small(IndexOptions::all()),
            SyncConfig::default(),
        )
    }

    /// 활성 이미지 자산 + 위치 (이벤트는 만들지 않는다). revision 은 1.
    fn asset(&self, rel: &str) -> i64 {
        self.conn
            .execute(
                "INSERT INTO media_assets (media_type, file_size, modified_at, created_at, updated_at)
                 VALUES ('image', 10, 0, 0, 0)",
                [],
            )
            .unwrap();
        let id = self.conn.last_insert_rowid();
        self.conn
            .execute(
                "INSERT INTO file_locations (asset_id, volume_id, rel_path, path_key, last_seen_at)
                 VALUES (?1, 1, ?2, lower(?2), 0)",
                params![id, rel],
            )
            .unwrap();
        id
    }

    fn event(&self, asset: i64, revision: i64, status: &str, created_at: i64) -> i64 {
        self.conn
            .execute(
                "INSERT INTO search_outbox (asset_id, revision, event_type, priority, status, attempts, last_error, created_at)
                 VALUES (?1, ?2, 'upsert', 1, ?3, 5, 'boom', ?4)",
                params![asset, revision, status, created_at],
            )
            .unwrap();
        self.conn.last_insert_rowid()
    }

    fn status(&self, event: i64) -> (String, i64) {
        self.conn
            .query_row(
                "SELECT status, attempts FROM search_outbox WHERE event_id = ?1",
                [event],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
    }

    fn n(&self, sql: &str) -> i64 {
        self.conn.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    fn progress(&self, asset: i64) -> Option<i64> {
        self.conn
            .query_row(
                "SELECT applied_revision FROM index_progress WHERE index_name = ?1 AND asset_id = ?2",
                params![FULLTEXT_INDEX, asset],
                |r| r.get(0),
            )
            .ok()
    }

    fn cursor(&self, plugin: &str, raw: &str) {
        self.conn
            .execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                params![format!("plugin_feed_cursor:{plugin}"), raw],
            )
            .unwrap();
    }

    fn done_old_rows(&self, n: i64) {
        let tx = self.conn.unchecked_transaction().unwrap();
        for _ in 0..n {
            tx.execute(
                "INSERT INTO search_outbox (asset_id, revision, event_type, status, created_at)
                 VALUES (1, 1, 'upsert', 'done', ?1)",
                [OLD],
            )
            .unwrap();
        }
        tx.commit().unwrap();
    }
}

#[test]
fn t_outbox_r01_revive_turns_failed_into_pending_and_folds_already_applied_revisions_into_done() {
    // Arrange: 자산 A 는 revision 1 이 이미 색인됨, 자산 B 는 아직
    let env = Env::new();
    let (a, b) = (env.asset("a.jpg"), env.asset("b.jpg"));
    env.conn
        .execute(
            "INSERT INTO index_progress (index_name, asset_id, applied_revision) VALUES (?1, ?2, 1)",
            params![FULLTEXT_INDEX, a],
        )
        .unwrap();
    let (ea, eb) = (
        env.event(a, 1, "failed", OLD),
        env.event(b, 1, "failed", OLD),
    );
    let done = env.event(b, 1, "done", OLD);

    // Act
    let revived = revive_failed(&env.conn).unwrap();

    // Assert: B 만 대기(시도 횟수 0, 진단용 last_error 유지), A 는 done, 이미 done 은 그대로
    assert_eq!(revived, 1);
    assert_eq!(env.status(eb), ("pending".into(), 0));
    assert_eq!(env.status(ea).0, "done");
    assert_eq!(env.status(done).0, "done");
    let err: String = env
        .conn
        .query_row(
            "SELECT last_error FROM search_outbox WHERE event_id = ?1",
            [eb],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(err, "boom");
    // 멱등 — 실패가 없으면 0
    assert_eq!(revive_failed(&env.conn).unwrap(), 0);
}

#[test]
fn t_outbox_r02_reviving_old_failures_never_rolls_the_index_back() {
    // Arrange: 자산 A 를 revision 3 까지 색인한다 (자산 상태가 원천)
    let env = Env::new();
    let a = env.asset("a.jpg");
    env.conn
        .execute(
            "UPDATE media_assets SET revision = 3 WHERE asset_id = ?1",
            [a],
        )
        .unwrap();
    env.event(a, 3, "pending", OLD);
    let worker = env.worker();
    worker.drain(&env.conn, &LateClock).unwrap();
    assert_eq!(env.progress(a), Some(3));
    // 낮은 revision 의 실패 이벤트 2건 (하나는 반영된 것보다 낮고, 하나는 같다)
    let (low, same) = (
        env.event(a, 2, "failed", OLD),
        env.event(a, 3, "failed", OLD),
    );

    // Act
    let revived = revive_failed(&env.conn).unwrap();
    let report = worker.drain(&env.conn, &LateClock).unwrap();

    // Assert: 둘 다 done 으로 접혀 다시 색인되지 않고, 진행 위치는 3 그대로
    assert_eq!(revived, 0);
    assert_eq!(
        (env.status(low).0, env.status(same).0),
        ("done".into(), "done".into())
    );
    assert_eq!(report.upserted, 0);
    assert_eq!(env.progress(a), Some(3));

    // 앞선(아직 반영 안 된) 실패는 되살아나 반영되고 위치가 오른다
    env.conn
        .execute(
            "UPDATE media_assets SET revision = 4 WHERE asset_id = ?1",
            [a],
        )
        .unwrap();
    let newer = env.event(a, 4, "failed", OLD);
    assert_eq!(revive_failed(&env.conn).unwrap(), 1);
    worker.drain(&env.conn, &LateClock).unwrap();
    assert_eq!(env.status(newer).0, "done");
    assert_eq!(env.progress(a), Some(4));
}

#[test]
fn t_outbox_r03_double_revive_with_duplicate_events_indexes_once_and_finishes_everything() {
    // Arrange: 같은 자산의 같은 revision 이벤트 2건이 모두 실패
    let env = Env::new();
    let a = env.asset("a.jpg");
    let (e1, e2) = (
        env.event(a, 1, "failed", OLD),
        env.event(a, 1, "failed", OLD),
    );

    // Act: 부활을 두 번 (두 번째는 아무 일도 없다) + 처리
    let first = revive_failed(&env.conn).unwrap();
    let second = revive_failed(&env.conn).unwrap();
    let report = env.worker().drain(&env.conn, &LateClock).unwrap();

    // Assert
    assert_eq!((first, second), (2, 0));
    assert_eq!(
        report.upserted, 1,
        "자산별 최신 revision 으로 접어 한 번만 색인"
    );
    assert_eq!(
        (env.status(e1).0, env.status(e2).0),
        ("done".into(), "done".into())
    );
    assert_eq!(
        env.n("SELECT COUNT(*) FROM search_outbox WHERE status <> 'done'"),
        0
    );
}

#[test]
fn t_outbox_r04_schedule_fires_at_start_then_exactly_every_hour_and_day() {
    // Arrange
    let mut s = Schedule::default();

    // Act / Assert: 시작 시 둘 다 실행 시각
    assert!(s.revive_due(NOW) && s.purge_due(NOW));
    s.revived(NOW);
    s.purged(NOW);
    // 부활은 59분 59초까지 안 하고 60분에 다시 한다
    assert!(!s.revive_due(NOW + REVIVE_EVERY_MS - 1));
    assert!(s.revive_due(NOW + REVIVE_EVERY_MS));
    assert_eq!(REVIVE_EVERY_MS, 3_600_000);
    // 정리는 24시간
    assert!(!s.purge_due(NOW + PURGE_EVERY_MS - 1));
    assert!(s.purge_due(NOW + PURGE_EVERY_MS));
    assert_eq!(PURGE_EVERY_MS, DAY);
    assert_eq!(DONE_KEEP_MS, 7 * DAY);
}

#[test]
fn t_outbox_c01_purge_removes_only_old_done_rows_at_or_below_every_feed_cursor() {
    // Arrange: 1~4 오래된 완료, 5 대기, 6 실패, 7 젊은 완료, 8 오래된 완료(최대 — 보존). 커서 A=3, B=5 → 최솟값 3
    let env = Env::new();
    let a = env.asset("a.jpg");
    let ids: Vec<i64> = [
        ("done", OLD),
        ("done", OLD),
        ("done", OLD),
        ("done", OLD),
        ("pending", OLD),
        ("failed", OLD),
        ("done", YOUNG),
        ("done", OLD),
    ]
    .iter()
    .map(|(s, t)| env.event(a, 1, s, *t))
    .collect();
    env.cursor("com.example.a", &ids[2].to_string());
    env.cursor("com.example.b", &ids[4].to_string());

    // Act
    let deleted = purge_done(&env.conn, NOW).unwrap();

    // Assert: 1~3 만 삭제 (4 는 커서 초과 — 플러그인이 아직 읽을 수 있다)
    assert_eq!(deleted, 3);
    let left: Vec<i64> = env
        .conn
        .prepare("SELECT event_id FROM search_outbox ORDER BY event_id")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(left, ids[3..].to_vec());

    // 커서가 아예 없으면 최대 행 바로 앞까지 (보존 조건은 나머지 셋: 완료·7일·최대 아님)
    env.conn.execute("DELETE FROM settings", []).unwrap();
    assert_eq!(
        purge_done(&env.conn, NOW).unwrap(),
        1,
        "4 번(오래된 완료)만 더 지워진다"
    );
    assert_eq!(
        env.n("SELECT COUNT(*) FROM search_outbox WHERE status IN ('pending','failed')"),
        2
    );
    assert_eq!(env.n("SELECT COUNT(*) FROM search_outbox"), 4);
}

#[test]
fn t_outbox_c02_empty_single_and_max_rows_are_safe_and_the_generation_constant_never_drops() {
    // Arrange / Act / Assert: 빈 표
    let env = Env::new();
    assert_eq!(purge_done(&env.conn, NOW).unwrap(), 0);
    // 행 1개 (조건을 모두 만족해도 최대 행이라 보존)
    let a = env.asset("a.jpg");
    env.event(a, 1, "done", OLD);
    assert_eq!(purge_done(&env.conn, NOW).unwrap(), 0);
    assert_eq!(env.n("SELECT COUNT(*) FROM search_outbox"), 1);
    // 행 2개 — 최대가 아닌 쪽만 지워지고 MAX(event_id) 는 그대로
    env.event(a, 1, "done", OLD);
    let max = env.n("SELECT MAX(event_id) FROM search_outbox");
    assert_eq!(purge_done(&env.conn, NOW).unwrap(), 1);
    assert_eq!(env.n("SELECT MAX(event_id) FROM search_outbox"), max);
    // 두 번째 정리는 할 일이 없다 (멱등)
    assert_eq!(purge_done(&env.conn, NOW).unwrap(), 0);
}

#[test]
fn t_outbox_c03_a_stalled_inactive_plugin_cursor_blocks_purging_and_a_corrupt_cursor_skips_it() {
    // Arrange: 오래된 완료 행 6개 (1~6, 6 이 최대) + 멈춘 플러그인 커서 0
    let env = Env::new();
    env.asset("a.jpg");
    env.done_old_rows(6);
    env.cursor("com.example.stalled", "0");
    env.cursor("com.example.live", "5");

    // Act / Assert: 최솟값 0 이하에는 행이 없다 — 아무것도 지우지 않는다 (현재와 같은 상태, 데이터 손실 없음)
    assert_eq!(purge_done(&env.conn, NOW).unwrap(), 0);
    assert_eq!(env.n("SELECT COUNT(*) FROM search_outbox"), 6);

    // 손상된 커서 (숫자 아님·음수) — 정리 전체를 건너뛴다
    for raw in ["garbage", "-5", ""] {
        env.cursor("com.example.stalled", raw);
        assert_eq!(purge_done(&env.conn, NOW).unwrap(), 0, "cursor {raw:?}");
    }
    assert_eq!(env.n("SELECT COUNT(*) FROM search_outbox"), 6);

    // 커서가 따라잡으면 그 이하만 지운다
    env.cursor("com.example.stalled", "4");
    assert_eq!(purge_done(&env.conn, NOW).unwrap(), 4);
}

#[test]
fn t_outbox_c04_more_rows_than_one_window_are_all_purged_across_windows() {
    // Arrange: 오래된 완료 12,000 + 젊은 완료 1 (최대)
    let env = Env::new();
    env.asset("a.jpg");
    env.done_old_rows(12_000);
    env.event(1, 1, "done", YOUNG);

    // Act: 창 단위로 센다
    let mut state = PurgeState::default();
    let (mut windows, mut deleted) = (0, 0);
    loop {
        let step = purge_window(&env.conn, NOW, &mut state).unwrap();
        windows += 1;
        deleted += step.deleted;
        if step.done {
            break;
        }
    }

    // Assert
    assert_eq!(deleted, 12_000);
    assert!(
        windows >= (12_000 / PURGE_WINDOW) as usize,
        "windows = {windows}"
    );
    assert_eq!(env.n("SELECT COUNT(*) FROM search_outbox"), 1);
}

#[test]
fn t_outbox_c05_maintenance_statements_use_the_expected_indexes() {
    // Arrange
    let env = Env::new();
    let plan = |sql: &str| -> String {
        let sql = sql
            .replace("?1", "'fulltext'")
            .replace("?2", "10")
            .replace("?3", "5");
        let mut stmt = env
            .conn
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap();
        let rows: Vec<String> = stmt
            .query_map([], |r| r.get::<_, String>(3))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        rows.join("\n")
    };

    // Act / Assert: 정리 창은 기본키 범위 탐색 (창마다 O(창 크기)) — 상태 인덱스를 훑지 않는다
    let purge = plan(&PURGE_SQL.replace("?1", "1"));
    assert!(purge.contains("INTEGER PRIMARY KEY"), "{purge}");
    assert!(!purge.contains("idx_search_outbox_pending"), "{purge}");
    // 부활 탐침·접기·되살리기는 상태 인덱스(`status=?`) 로 실패 행만 본다
    for sql in [HAS_FAILED_SQL, REVIVE_SQL, FOLD_APPLIED_SQL] {
        let p = plan(sql);
        assert!(p.contains("idx_search_outbox_pending"), "{sql}\n{p}");
        assert!(!p.lines().any(|l| l == "SCAN search_outbox"), "{sql}\n{p}");
    }
}

#[test]
fn t_outbox_c06_feed_still_receives_every_event_above_its_cursor_after_a_purge() {
    // Arrange: 자산 10개 이벤트 10개 (모두 오래된 완료). 플러그인 피드는 5 까지 읽었다
    let env = Env::new();
    let assets: Vec<i64> = (0..10).map(|i| env.asset(&format!("{i}.jpg"))).collect();
    let events: Vec<i64> = assets
        .iter()
        .map(|a| env.event(*a, 1, "done", OLD))
        .collect();
    let plugin = "com.example.feed";
    let providers: [(&str, &[&str]); 1] = [("meta", &["image"])];
    let tx = env.conn.unchecked_transaction().unwrap();
    let first = feed_batch(&tx, plugin, &providers, 0, events[4], NOW).unwrap();
    mam_db::plugin_tasks::set_feed_cursor(&tx, plugin, events[4]).unwrap();
    tx.commit().unwrap();
    assert_eq!(first.len(), 5);

    // Act: 정리 후 같은 커서에서 이어 읽는다
    assert_eq!(purge_done(&env.conn, NOW).unwrap(), 5);
    let cursor = mam_db::plugin_tasks::feed_cursor(&env.conn, plugin)
        .unwrap()
        .unwrap();
    let max = mam_db::plugin_tasks::max_event_id(&env.conn).unwrap();
    let tx = env.conn.unchecked_transaction().unwrap();
    let rest = feed_batch(&tx, plugin, &providers, cursor, max, NOW).unwrap();
    tx.commit().unwrap();

    // Assert: 커서 초과 이벤트 5개가 모두 남아 있었고 모든 자산이 작업이 됐다
    assert_eq!(rest, assets[5..].to_vec());
    assert_eq!(pending_count(&env.conn, plugin).unwrap(), 10);
    assert_eq!(max, events[9], "최대 event_id 는 정리 뒤에도 그대로");
}

#[test]
fn t_outbox_r06_report_counts_folded_rows_so_callers_notice_a_change_even_when_nothing_revives() {
    // Arrange: 모든 실패 이벤트가 이미 반영된 revision 이다 (전부 done 으로 접힌다)
    let env = Env::new();
    let a = env.asset("a.jpg");
    env.conn
        .execute(
            "INSERT INTO index_progress (index_name, asset_id, applied_revision) VALUES (?1, ?2, 1)",
            params![FULLTEXT_INDEX, a],
        )
        .unwrap();
    env.event(a, 1, "failed", OLD);

    // Act
    let r = mam_search::sync::revive_failed_report(&env.conn).unwrap();
    let again = mam_search::sync::revive_failed_report(&env.conn).unwrap();

    // Assert: 대기로 바뀐 행은 0 이지만 실패 수는 줄었다 / 두 번째는 변화 없음
    assert_eq!((r.folded, r.revived), (1, 0));
    assert!(r.changed());
    assert!(!again.changed());
}
