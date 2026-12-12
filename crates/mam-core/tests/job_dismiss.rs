//! 처리 대기 삭제 (T-dismiss-01 ~ 07) — `job_dismissals`(V41) 와 종류별 대기 삭제가 실제 SQLite 에서 도메인 상태를 바꾸는지 확인한다.
//!
//! 분류: Happy (01) / Business rule (02 ~ 06) / Concurrency·Boundary (07).
//! 실제 SQLite(마이그레이션 적용) + 수동 시계. 실행기는 돌지 않는다 (작업은 대기로 남는다).

use crate::common;
use crate::job_retry::{asset, image, seed_volumes, sql};

use common::env::Env;
use mam_core::jobs::JobKind;
use mam_core::jobs::dismiss::{DismissError, cancel_pending, cancel_pending_upto};
use mam_core::processing::backfill_jobs;
use mam_core::scan::IngestError;
use mam_db::Priority;

pub(crate) fn job(env: &Env, kind: &str, id: i64, status: &str) {
    sql(
        env,
        &format!(
            "INSERT INTO jobs (kind, asset_id, priority, status, created_at, updated_at)
             VALUES ('{kind}', {id}, 20, '{status}', 0, 0);"
        ),
    );
}

/// 표시가 있는 자산 id (오름차순)
pub(crate) fn marks(env: &Env, kind: &str, reason: &str) -> Vec<i64> {
    env.read(|c| {
        let mut stmt = c
            .prepare("SELECT asset_id FROM job_dismissals WHERE kind = ?1 AND reason = ?2 ORDER BY asset_id")
            .unwrap();
        stmt.query_map([kind, reason], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    })
}

pub(crate) fn jobs_of(env: &Env, kind: &str, status: &str) -> i64 {
    env.count(&format!(
        "SELECT COUNT(*) FROM jobs WHERE kind = '{kind}' AND status = '{status}'"
    ))
}

fn now(env: &Env) -> i64 {
    env.clock_now()
}

#[test]
fn t_dismiss_01_v41_table_checks_and_cascade() {
    // Arrange
    let env = Env::new();
    seed_volumes(&env);
    (1..=2).for_each(|i| image(&env, i));

    // Act: 정상 행 + CHECK 위반 (kind·reason) 시도
    sql(
        &env,
        "INSERT INTO job_dismissals VALUES ('meta', 1, 'cancelled', 5), ('ai', 2, 'dismissed', 5);",
    );
    let rejected = |stmt: &'static str| {
        env.pool
            .write(Priority::High, move |c| Ok(c.execute(stmt, []).is_err()))
            .unwrap()
    };

    // Assert: 표·보조 인덱스, CHECK 거부, 같은 (kind, asset) 중복 거부
    assert_eq!(
        env.count("SELECT COUNT(*) FROM sqlite_master WHERE name IN ('job_dismissals', 'idx_job_dismissals_asset')"),
        2
    );
    assert!(rejected(
        "INSERT INTO job_dismissals VALUES ('bogus', 1, 'cancelled', 0)"
    ));
    assert!(rejected(
        "INSERT INTO job_dismissals VALUES ('meta', 2, 'bogus', 0)"
    ));
    assert!(rejected(
        "INSERT INTO job_dismissals VALUES ('meta', 1, 'dismissed', 0)"
    ));
    assert!(
        rejected("INSERT INTO job_dismissals VALUES ('meta', 99, 'cancelled', 0)"),
        "FK: 없는 자산"
    );
    // 자산을 지우면 표시도 사라진다 (ON DELETE CASCADE)
    sql(
        &env,
        "DELETE FROM file_locations WHERE asset_id = 1; DELETE FROM media_assets WHERE asset_id = 1;",
    );
    assert_eq!(env.count("SELECT COUNT(*) FROM job_dismissals"), 1);
}

#[test]
fn t_dismiss_02_cancel_pending_removes_only_pending_rows_and_keeps_running() {
    for (kind, name) in [
        (JobKind::Meta, "meta"),
        (JobKind::Thumb, "thumb"),
        (JobKind::Hash, "hash"),
    ] {
        // Arrange: 1~3 대기, 4 = 실행 중 + 같은 자산의 대기, 5 = 실패(대기 아님)
        let env = Env::new();
        seed_volumes(&env);
        (1..=5).for_each(|i| image(&env, i));
        (1..=4).for_each(|i| job(&env, name, i, "pending"));
        job(&env, name, 4, "running");
        job(&env, name, 5, "failed");

        // Act
        let removed = env.ingest.cancel_pending(kind).unwrap();

        // Assert: 대기 중 실행 중인 자산(4)의 것을 뺀 3건, 표시는 그 3건만, 실행·실패 행은 그대로
        assert_eq!(removed, 3, "{name}");
        assert_eq!(
            jobs_of(&env, name, "pending"),
            1,
            "{name}: 실행 중 자산의 대기는 남는다"
        );
        assert_eq!(jobs_of(&env, name, "running"), 1);
        assert_eq!(jobs_of(&env, name, "failed"), 1);
        assert_eq!(marks(&env, name, "cancelled"), vec![1, 2, 3], "{name}");
        // 멱등: 다시 눌러도 0
        assert_eq!(env.ingest.cancel_pending(kind).unwrap(), 0);
    }
}

#[test]
fn t_dismiss_03_cancelled_assets_are_not_re_registered_by_the_startup_backfill() {
    // Arrange: 1~3 은 메타·해시 대기를 지움, 4 는 대조(표시 없음)
    let env = Env::new();
    seed_volumes(&env);
    (1..=4).for_each(|i| image(&env, i));
    for i in 1..=3 {
        job(&env, "meta", i, "pending");
        job(&env, "hash", i, "pending");
    }
    env.ingest.cancel_pending(JobKind::Meta).unwrap();
    env.ingest.cancel_pending(JobKind::Hash).unwrap();
    assert_eq!(env.count("SELECT COUNT(*) FROM jobs"), 0);

    // Act: 재시작 백필 재현
    let clock = env.clock.clone();
    let report = backfill_jobs(&env.pool, move || mam_db::Clock::now_ms(&*clock)).unwrap();

    // Assert: 메타·해시는 대조 자산만, 표시 없는 썸네일은 전원 등록
    assert_eq!(report.meta, 1);
    assert_eq!(report.hash, 1);
    assert_eq!(report.thumb, 4);
    assert_eq!(
        env.count("SELECT COUNT(*) FROM jobs WHERE kind = 'meta' AND asset_id = 4"),
        1
    );
    assert_eq!(
        env.count("SELECT COUNT(*) FROM jobs WHERE kind = 'hash' AND asset_id = 4"),
        1
    );
    assert_eq!(
        env.count("SELECT COUNT(*) FROM jobs WHERE kind IN ('meta', 'hash') AND asset_id <= 3"),
        0
    );
}

#[test]
fn t_dismiss_05_scene_cancel_keeps_edited_rows_done_deletes_bare_rows_and_requeue_finds_nothing() {
    // Arrange: 1 = 사용자 컷이 있는 대기, 2 = 컷 없는 대기, 3 = 실행 중 (대기 행 유지)
    let env = Env::new();
    seed_volumes(&env);
    (1..=3).for_each(|i| asset(&env, i, "video", "active", 1));
    sql(
        &env,
        "INSERT INTO asset_scene_cuts (asset_id, state, user_cuts, updated_at, origin) VALUES
           (1, 'pending', X'0101000000', 0, 'manual'),
           (2, 'pending', NULL, 0, 'manual'),
           (3, 'pending', NULL, 0, 'manual');",
    );
    job(&env, "scene", 1, "pending");
    job(&env, "scene", 2, "pending");
    job(&env, "scene", 3, "running");

    // Act
    let removed = env.ingest.cancel_pending(JobKind::Scene).unwrap();

    // Assert
    assert_eq!(removed, 2);
    assert_eq!(
        env.count("SELECT COUNT(*) FROM asset_scene_cuts WHERE asset_id = 1 AND state = 'done'"),
        1,
        "편집이 있는 행은 done 으로 보존"
    );
    assert_eq!(
        env.count("SELECT COUNT(*) FROM asset_scene_cuts WHERE asset_id = 2"),
        0
    );
    assert_eq!(
        env.count("SELECT COUNT(*) FROM asset_scene_cuts WHERE asset_id = 3 AND state = 'pending'"),
        1
    );
    // requeue(재시작) 질의는 대기 행이 남은 자산(3)을 고르지만 그 자산은 실행 중이라 제외된다 → 0
    let ids: i64 = env.count(&format!(
        "SELECT COUNT(*) FROM ({})",
        mam_db::scene_cuts::REQUEUE_SQL
    ));
    assert_eq!(ids, 0);
    assert_eq!(jobs_of(&env, "scene", "running"), 1);
}

#[test]
fn t_dismiss_06_plugin_cancel_closes_pending_tasks_and_keeps_running_assets() {
    // Arrange: 플러그인 레지스트리 + 대기 작업 (1, 2) + 실행 중 (3)
    let env = Env::new();
    seed_volumes(&env);
    (1..=3).for_each(|i| image(&env, i));
    sql(
        &env,
        "INSERT INTO plugins (plugin_ref, plugin_id) VALUES (1, 'com.example.p');
         INSERT INTO plugin_providers (provider_ref, plugin_ref, name) VALUES (1, 1, 'prov');
         INSERT INTO plugin_tasks (plugin_ref, provider_ref, asset_id, target_revision, status, updated_at) VALUES
           (1, 1, 1, 2, 'pending', 0), (1, 1, 2, 2, 'pending', 0), (1, 1, 3, 2, 'pending', 0);",
    );
    job(&env, "plugin", 1, "pending");
    job(&env, "plugin", 2, "pending");
    job(&env, "plugin", 3, "running");

    // Act
    let removed = env.ingest.cancel_pending(JobKind::Plugin).unwrap();

    // Assert: 대기 작업은 끝난 것으로 닫히고(`done_revision = target_revision`), 실행 중 자산은 그대로
    assert_eq!(removed, 2);
    assert_eq!(
        env.count("SELECT COUNT(*) FROM plugin_tasks WHERE asset_id IN (1, 2) AND status = 'done' AND done_revision = 2 AND last_error = 'user_cancelled'"),
        2
    );
    assert_eq!(
        env.count("SELECT COUNT(*) FROM plugin_tasks WHERE asset_id = 3 AND status = 'pending'"),
        1
    );
    // 재시작이 대기 작업(`pending`)에서 작업을 다시 만들어도 닫힌 작업은 없다 (새 revision 은 `target_revision > done_revision` 으로 다시 열린다 — 피드 SQL 이 담당)
    assert_eq!(
        env.count(
            "SELECT COUNT(*) FROM plugin_tasks WHERE status = 'pending' AND asset_id IN (1, 2)"
        ),
        0
    );
}

#[test]
fn t_dismiss_07_cancel_works_while_paused_and_leaves_rows_after_the_snapshot() {
    // Arrange: 일시정지 중 대기 3건
    let env = Env::new();
    seed_volumes(&env);
    (1..=5).for_each(|i| image(&env, i));
    (1..=3).for_each(|i| job(&env, "thumb", i, "pending"));
    env.ingest.pause_jobs(None).unwrap();
    let snapshot: i64 = env.count("SELECT MAX(job_id) FROM jobs");
    // 스냅샷 이후에 들어온 대기 (시작 뒤의 새 사건)
    job(&env, "thumb", 4, "pending");

    // Act
    let removed = cancel_pending_upto(&env.pool, now(&env), JobKind::Thumb, snapshot).unwrap();

    // Assert: 스냅샷 이하만 지워지고 이후 행은 남는다. 일시정지와 무관하게 동작한다
    assert_eq!(removed, 3);
    assert_eq!(
        env.count("SELECT COUNT(*) FROM jobs WHERE kind = 'thumb' AND asset_id = 4"),
        1
    );
    assert_eq!(marks(&env, "thumb", "cancelled"), vec![1, 2, 3]);
    assert!(env.ingest.summary().unwrap().paused);
    // 경계: scan·index 는 invalid_input 이고 0건 종류는 0
    for kind in [JobKind::Scan, JobKind::Index] {
        assert!(matches!(
            cancel_pending(&env.pool, 0, kind),
            Err(DismissError::InvalidInput(_))
        ));
        assert!(matches!(
            env.ingest.cancel_pending(kind),
            Err(IngestError::InvalidInput(_))
        ));
    }
    assert_eq!(env.ingest.cancel_pending(JobKind::Hash).unwrap(), 0);
}
