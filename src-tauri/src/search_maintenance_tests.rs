// Categories: Happy (수동 부활) / Time (시작 직후 1회·1시간·24시간 주기, 고정 시계) / Business rule (알림·정리 보존) /
// Boundary (종료 신호)
//
// 실제 SQLite(마이그레이션 적용) + 실제 `DbPool`. 시계는 주입한 고정·전진 시계라 실제 시간을 기다리지 않는다.
use std::sync::atomic::{AtomicI64, AtomicUsize};

use mam_db::{Clock, DbPool, SystemClock, migrate, open};

use super::*;

const T0: i64 = 1_800_000_000_000;
const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;

struct TestClock(AtomicI64);

impl Clock for TestClock {
    fn now_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

struct Fx {
    _dir: tempfile::TempDir,
    pool: Arc<DbPool>,
    clock: Arc<TestClock>,
    shared: SharedClock,
    hook: OutboxHook,
    hook_calls: Arc<AtomicUsize>,
}

fn fixture() -> Fx {
    let dir = tempfile::TempDir::new().unwrap();
    let db = dir.path().join("mam.sqlite");
    let mut conn = open(&db).unwrap();
    migrate(&mut conn, &dir.path().join("backups"), &SystemClock).unwrap();
    drop(conn);
    let pool = Arc::new(DbPool::open(&db, 2).unwrap());
    let clock = Arc::new(TestClock(AtomicI64::new(T0)));
    let shared: SharedClock = clock.clone();
    let hook_calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&hook_calls);
    let hook: OutboxHook = Arc::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    });
    Fx {
        _dir: dir,
        pool,
        clock,
        shared,
        hook,
        hook_calls,
    }
}

impl Fx {
    fn exec(&self, sql: &str, args: Vec<rusqlite::types::Value>) {
        let sql = sql.to_owned();
        self.pool
            .write(Priority::High, move |c| {
                c.execute(&sql, rusqlite::params_from_iter(args))?;
                Ok(())
            })
            .unwrap();
    }

    fn count(&self, sql: &str) -> i64 {
        self.pool
            .read(|c| Ok(c.query_row(sql, [], |r| r.get(0))))
            .unwrap()
            .unwrap()
    }

    fn event(&self, status: &str, created_at: i64) {
        self.exec(
            "INSERT INTO search_outbox (asset_id, revision, event_type, status, attempts, created_at)
             VALUES (1, 1, 'upsert', ?1, 5, ?2)",
            vec![status.to_owned().into(), created_at.into()],
        );
    }

    fn advance(&self, ms: i64) {
        self.clock.0.fetch_add(ms, Ordering::SeqCst);
    }
}

#[test]
fn t_outbox_r05_revive_runs_at_start_then_hourly_and_notifies_only_when_rows_changed() {
    // Arrange: 실패 이벤트 1건
    let fx = fixture();
    fx.event("failed", T0);
    let mut m = Maintenance::default();

    // Act / Assert: 시작 직후 1회 — 대기로 되돌리고 알림 1회
    assert_eq!(
        m.revive_if_due(&fx.pool, &fx.shared, &fx.hook),
        Flow::Continue
    );
    assert_eq!(
        fx.count("SELECT COUNT(*) FROM search_outbox WHERE status = 'pending' AND attempts = 0"),
        1
    );
    assert_eq!(fx.hook_calls.load(Ordering::SeqCst), 1);

    // 59분 — 다시 실패해도 아직 시각이 아니다
    fx.exec(
        "UPDATE search_outbox SET status = 'failed', attempts = 5",
        vec![],
    );
    fx.advance(59 * 60_000);
    m.revive_if_due(&fx.pool, &fx.shared, &fx.hook);
    assert_eq!(
        fx.count("SELECT COUNT(*) FROM search_outbox WHERE status = 'failed'"),
        1
    );
    assert_eq!(fx.hook_calls.load(Ordering::SeqCst), 1);

    // 60분 — 다시 되돌린다
    fx.advance(60_000);
    m.revive_if_due(&fx.pool, &fx.shared, &fx.hook);
    assert_eq!(
        fx.count("SELECT COUNT(*) FROM search_outbox WHERE status = 'pending'"),
        1
    );
    assert_eq!(fx.hook_calls.load(Ordering::SeqCst), 2);

    // 실패 이벤트가 없으면 시각이 돼도 알리지 않는다 (요약을 쓸데없이 다시 만들지 않는다)
    fx.advance(HOUR);
    m.revive_if_due(&fx.pool, &fx.shared, &fx.hook);
    assert_eq!(fx.hook_calls.load(Ordering::SeqCst), 2);
}

#[test]
fn t_jobretry_20b_manual_revive_flips_failed_events_and_is_idempotent() {
    // Arrange: 실패 2건 + 완료 1건 (자산 1 의 revision 1 은 아직 색인되지 않았다)
    let fx = fixture();
    fx.event("failed", T0);
    fx.event("failed", T0);
    fx.event("done", T0);

    // Act
    let first = revive_now(&fx.pool).unwrap();
    let second = revive_now(&fx.pool).unwrap();

    // Assert
    assert_eq!((first, second), (2, 0));
    assert_eq!(
        fx.count("SELECT COUNT(*) FROM search_outbox WHERE status = 'pending'"),
        2
    );
    assert_eq!(
        fx.count("SELECT COUNT(*) FROM search_outbox WHERE status = 'done'"),
        1
    );
}

#[test]
fn t_outbox_c07_purge_runs_at_first_idle_then_daily_and_keeps_young_pending_failed_and_the_max_row()
{
    // Arrange: 8일 지난 완료 3건 + 대기 1 + 실패 1 + 젊은 완료 1 (마지막 = 최대 event_id)
    let fx = fixture();
    let old = T0 - 8 * DAY;
    for _ in 0..3 {
        fx.event("done", old);
    }
    fx.event("pending", old);
    fx.event("failed", old);
    fx.event("done", T0 - DAY);
    let max_before = fx.count("SELECT MAX(event_id) FROM search_outbox");
    let stop = AtomicBool::new(false);
    let mut m = Maintenance::default();

    // Act: 첫 유휴
    assert_eq!(m.purge_if_due(&fx.pool, &fx.shared, &stop), Flow::Continue);

    // Assert: 오래된 완료 3건만 지워졌고 나머지·최대 행은 그대로
    assert_eq!(fx.count("SELECT COUNT(*) FROM search_outbox"), 3);
    assert_eq!(
        fx.count("SELECT MAX(event_id) FROM search_outbox"),
        max_before
    );
    assert_eq!(
        fx.count("SELECT COUNT(*) FROM search_outbox WHERE status IN ('pending','failed')"),
        2
    );

    // 새로 쌓인 오래된 완료 행 2건 + 젊은 최대 행 — 23시간 뒤에는 시각이 아니다 / 24시간이 되면 다시 돈다
    for created in [T0 - 9 * DAY, T0 - 9 * DAY, T0] {
        fx.event("done", created);
    }
    assert_eq!(
        fx.count("SELECT COUNT(*) FROM search_outbox WHERE status = 'done'"),
        4
    );
    fx.advance(23 * HOUR);
    m.purge_if_due(&fx.pool, &fx.shared, &stop);
    assert_eq!(
        fx.count("SELECT COUNT(*) FROM search_outbox WHERE status = 'done'"),
        4
    );
    fx.advance(HOUR);
    m.purge_if_due(&fx.pool, &fx.shared, &stop);
    assert_eq!(
        fx.count("SELECT COUNT(*) FROM search_outbox WHERE status = 'done'"),
        2,
        "오래된 2건만 지워지고 젊은 행·최대 행은 남는다"
    );
}

#[test]
fn t_outbox_c08_a_stop_signal_ends_the_purge_without_deleting() {
    // Arrange
    let fx = fixture();
    fx.event("done", T0 - 8 * DAY);
    fx.event("done", T0 - 8 * DAY);
    let stop = AtomicBool::new(true);
    let mut m = Maintenance::default();

    // Act
    let flow = m.purge_if_due(&fx.pool, &fx.shared, &stop);

    // Assert: 종료 중이면 창을 시작하지 않는다
    assert_eq!(flow, Flow::Continue);
    assert_eq!(fx.count("SELECT COUNT(*) FROM search_outbox"), 2);
}

#[test]
fn t_outbox_r06b_periodic_revive_notifies_when_failed_rows_only_fold_into_done() {
    // Arrange: 실패 이벤트(자산 1 revision 1)가 이미 색인 반영됐다 -> 대기로 바뀌는 행은 0, 접히는 행은 1
    let fx = fixture();
    fx.exec(
        "INSERT INTO index_progress (index_name, asset_id, applied_revision) VALUES ('fulltext', 1, 1)",
        vec![],
    );
    fx.event("failed", T0);
    let mut m = Maintenance::default();

    // Act
    m.revive_if_due(&fx.pool, &fx.shared, &fx.hook);

    // Assert: 알림이 나가 요약이 낡지 않는다
    assert_eq!(
        fx.count("SELECT COUNT(*) FROM search_outbox WHERE status = 'done'"),
        1
    );
    assert_eq!(
        fx.count("SELECT COUNT(*) FROM search_outbox WHERE status = 'pending'"),
        0
    );
    assert_eq!(fx.hook_calls.load(Ordering::SeqCst), 1);
}
