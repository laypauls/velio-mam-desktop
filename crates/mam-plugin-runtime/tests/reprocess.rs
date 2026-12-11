//! 플러그인 패키지 변경 뒤 재처리의 큐 계약 + 강제 "전체 실행" (T-preproc-06, 10 ~ 21).
//!
//! 분류: Business rule(적용 범위·비활성 자산 제외 · 꺼진 플러그인은 실행 안 함 · 실패 작업도 재시도 · 스캔 계열이 바쁘면 쉼) /
//! Boundary(배치 경계·이어하기) / Concurrency(백프레셔 — 대기가 상한 이상이면 쉰다) / Validation(손상 표지).
//! 실제 SQLite·실제 워커. 대기는 큐 condvar·채널뿐이다. 표지는 직접 쓰고 피드 틱이 진행하는 방식을 본다 —
//! 실제 설치가 표지를 쓰는지는 `reprocess_install.rs`(T-preproc-01 ~ 05).

use crate::common_jobs;

use common_jobs::{Env, Plugin};
use mam_db::plugin_reprocess::start_raw;
use mam_db::plugin_scope::{Scope, set_scope};
use mam_db::plugin_settings::{self, REPROCESS};
use mam_db::{Clock, Priority};
use mam_plugin_runtime::jobs::{JobsTuning, REPROCESS_PRIORITY};
use mam_plugin_runtime::{AssetKind, ProviderKind};

const P: &str = "com.example.reproc";
const PROVIDER: &str = "meta.extract";

fn writer() -> Plugin {
    Plugin::new(P, "ok_writer").provider(PROVIDER, ProviderKind::Metadata, &[AssetKind::Image])
}

fn marker(env: &Env) -> Option<String> {
    env.pool
        .read(|c| Ok(plugin_settings::get(c, REPROCESS, P)?))
        .unwrap()
}

fn start_marker(env: &Env) {
    let raw = start_raw(env.clock.now_ms());
    env.pool
        .write(Priority::High, move |c| {
            plugin_settings::put(c, REPROCESS, P, &raw).unwrap();
            Ok(())
        })
        .unwrap();
}

fn tune(env: &Env, f: impl FnOnce(&mut JobsTuning)) {
    let mut t = JobsTuning::default();
    f(&mut t);
    env.jobs.set_tuning(t);
}

/// 이미지 자산 `n` 개와 "이미 끝난" 작업(`done`, 목표 = 완료 revision 1)을 SQL 로 만든다. 러너를 쓰지 않으므로 이후 단언 사이에
/// 재등록된 작업이 몰래 처리되지 않는다 — 실제 실행이 필요한 시험이 `env.run` 으로 러너를 켠다.
fn processed(env: &Env, n: usize) -> Vec<i64> {
    let assets: Vec<i64> = (0..n)
        .map(|i| env.add_asset("image", &format!("a{i}.jpg")))
        .collect();
    assets
        .iter()
        .for_each(|a| env.seed_task(P, PROVIDER, *a, 1, "done", None));
    env.exec("UPDATE plugin_tasks SET done_revision = target_revision WHERE status = 'done'");
    assert_eq!((env.pending_tasks(P), env.plugin_jobs()), (0, 0));
    assets
}

fn job_priorities(env: &Env) -> Vec<i64> {
    env.pool
        .read(|c| {
            let mut st = c.prepare(
                "SELECT DISTINCT priority FROM jobs WHERE kind = 'plugin' ORDER BY priority",
            )?;
            let rows = st.query_map([], |r| r.get::<_, i64>(0))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .unwrap()
}

/// 관리 폴더 `keep` 을 만들고 플러그인 범위를 그 폴더로 한정한다 (`jobs_scope.rs` 와 같은 구성)
fn limit_to_keep(env: &Env) {
    env.pool
        .write(Priority::High, |c| {
            c.execute(
                "INSERT INTO managed_folders (volume_id, rel_root, path_key, display_path, created_at)
                 SELECT volume_id, 'keep', 'keep', 'keep', 1 FROM volumes LIMIT 1",
                [],
            )?;
            let folder = c.last_insert_rowid();
            let tx = c.transaction()?;
            set_scope(&tx, P, &Scope::Folders(vec![folder]), 1)
                .map_err(|e| mam_db::DbError::Io(std::io::Error::other(e.to_string())))?;
            tx.commit()?;
            Ok(())
        })
        .unwrap();
}

fn move_to_keep(env: &Env, asset: i64) {
    env.exec(&format!(
        "UPDATE file_locations SET rel_path = 'keep/{asset}.jpg', path_key = 'keep/{asset}.jpg' WHERE asset_id = {asset}"
    ));
}

// ── DB 표지 경로 (Env) ──────────────────────────────────────────────

#[test]
fn t_preproc_10_marker_requeues_done_and_failed_tasks_at_low_priority_and_the_plugin_recomputes() {
    // Arrange: 6건 처리 완료 + 1건은 실패(시도 3회)
    let env = Env::new();
    env.install(writer());
    let assets = processed(&env, 6);
    assert_eq!(env.invoker.call_count(), 0);
    env.exec(&format!(
        "UPDATE plugin_tasks SET status = 'failed', attempts = 3, last_error = 'script_error' WHERE asset_id = {}",
        assets[0]
    ));

    // Act: 패키지가 바뀌었다는 표지 -> 피드 한 번
    start_marker(&env);
    env.jobs.feed_tick();

    // Assert 1: 모두 pending(재처리 표시 — 목표 revision 은 그대로), 실패 작업은 시도·오류가 초기화, jobs 는 피드(70)보다 뒤 우선순위, 표지 삭제
    assert_eq!((env.pending_tasks(P), env.plugin_jobs()), (6, 6));
    let t = env.task(P, PROVIDER, assets[0]).unwrap();
    let rev = env.revision(assets[0]);
    assert_eq!(
        (
            t.status.as_str(),
            t.attempts,
            t.last_error,
            t.target,
            t.done
        ),
        ("pending", 0, None, rev, rev)
    );
    assert_eq!(job_priorities(&env), vec![REPROCESS_PRIORITY]);
    assert_eq!(REPROCESS_PRIORITY, 80);
    assert_eq!(marker(&env), None);

    // Act 2 + Assert 2: 실제 실행기가 새로 계산한다 — provider 가 다시 6번 불리고 모두 done
    env.run(6);
    assert_eq!(env.invoker.call_count(), 6);
    assert_eq!((env.pending_tasks(P), env.plugin_jobs()), (0, 0));
    assert_eq!(env.task(P, PROVIDER, assets[3]).unwrap().status, "done");
}

#[test]
fn t_preproc_11_scope_inactive_assets_and_fresh_results_are_not_requeued() {
    // Arrange: 5건 처리 완료. 범위를 keep 폴더로 좁히고 0·1번만 폴더 안에 둔다. 2번은 삭제, 3번은 표지 뒤 새 코드로 끝난 결과
    let env = Env::new();
    env.install(writer());
    let a = processed(&env, 5);
    limit_to_keep(&env);
    move_to_keep(&env, a[0]);
    move_to_keep(&env, a[1]);
    move_to_keep(&env, a[2]);
    move_to_keep(&env, a[3]);
    env.set_status(a[2], "deleted");
    start_marker(&env);
    env.clock.advance(5_000);
    env.exec(&format!(
        "UPDATE plugin_tasks SET updated_at = {} WHERE asset_id = {}",
        env.clock.now_ms(),
        a[3]
    ));

    // Act
    env.jobs.feed_tick();

    // Assert: 범위 안·활성·표지 이전 결과인 0·1번만 다시 대기
    let status = |i: usize| env.task(P, PROVIDER, a[i]).unwrap().status;
    assert_eq!(
        (status(0), status(1), status(2), status(3), status(4)),
        (
            "pending".to_owned(),
            "pending".to_owned(),
            "done".to_owned(),
            "done".to_owned(),
            "done".to_owned()
        )
    );
    assert_eq!(env.plugin_jobs(), 2);
}

#[test]
fn t_preproc_12_batches_resume_after_a_restart_and_touch_every_row_exactly_once() {
    // Arrange: 10건 처리 완료, 한 배치 3행, 갱신 횟수를 세는 트리거
    let mut env = Env::new();
    env.install(writer());
    processed(&env, 10);
    env.exec("CREATE TABLE t_touch (n INTEGER); CREATE TRIGGER t_touch_upd AFTER UPDATE ON plugin_tasks BEGIN INSERT INTO t_touch VALUES (1); END");
    let small = |t: &mut JobsTuning| t.reprocess_batch = 3;
    tune(&env, small);
    start_marker(&env);

    // Act / Assert: 한 틱 = 한 배치. 두 번째 배치 뒤 "앱 종료" -> 같은 DB 로 새로 시작해도 표지가 이어 간다
    assert!(env.jobs.feed_tick(), "more batches remain");
    assert_eq!(env.pending_tasks(P), 3);
    let mid = marker(&env).expect("marker keeps the position");
    assert!(
        mid.contains(PROVIDER) && mid.contains("\"a\":"),
        "position is recorded by name: {mid}"
    );
    assert!(env.jobs.feed_tick());
    assert_eq!(env.pending_tasks(P), 6);
    env.restart();
    tune(&env, small);
    assert!(env.jobs.feed_tick());
    assert_eq!(env.pending_tasks(P), 9);
    // 10 행은 3+3+3+1 — 마지막 배치(1행 < 3)가 끝을 알리고 표지를 지운다
    assert!(!env.jobs.feed_tick(), "the short last batch ends the run");
    assert_eq!(marker(&env), None);

    // Assert: 모든 행이 한 번씩만 갱신됐다 (이어하기가 앞 행을 다시 훑지 않는다)
    assert_eq!(env.pending_tasks(P), 10);
    assert_eq!(env.count("SELECT COUNT(*) FROM t_touch"), 10);
    assert_eq!(env.plugin_jobs(), 10);
}

#[test]
fn t_preproc_13_a_disabled_plugin_is_not_executed_and_resumes_when_enabled() {
    // Arrange
    let env = Env::new();
    env.install(writer());
    processed(&env, 4);
    let calls = env.invoker.call_count();
    env.disable(P);
    start_marker(&env);

    // Act 1: 꺼진 동안 피드 틱 — 아무것도 하지 않는다 (표지는 남는다)
    env.jobs.feed_tick();

    // Assert 1
    assert_eq!((env.pending_tasks(P), env.plugin_jobs()), (0, 0));
    assert!(marker(&env).is_some());
    assert_eq!(
        env.invoker.call_count(),
        calls,
        "nothing ran while disabled"
    );

    // Act 2: 켜고 다시 틱 -> 재처리가 이어지고 실제로 실행된다
    env.enable(P);
    env.jobs.feed_tick();
    env.run(4);

    // Assert 2
    assert_eq!(marker(&env), None);
    assert_eq!(env.invoker.call_count(), calls + 4);
    assert_eq!(env.pending_tasks(P), 0);
}

#[test]
fn t_preproc_14_backpressure_waits_while_the_backlog_is_at_the_cap() {
    // Arrange: 대기 상한 2. 6건 처리 완료 뒤 2건이 새 변경으로 대기 중(백로그)
    let env = Env::new();
    env.install(writer());
    let a = processed(&env, 6);
    tune(&env, |t| t.pending_cap = 2);
    env.exec(&format!(
        "UPDATE plugin_tasks SET status = 'pending', target_revision = 3 WHERE asset_id IN ({}, {})",
        a[0], a[1]
    ));
    start_marker(&env);

    // Act 1: 백로그가 상한 이상 -> 표지를 진행하지 않는다
    env.jobs.feed_tick();

    // Assert 1
    assert_eq!(env.pending_tasks(P), 2);
    assert_eq!(marker(&env), Some(start_raw(env.clock.now_ms())));

    // Act 2: 백로그가 빠지면 진행한다
    env.exec("UPDATE plugin_tasks SET status = 'done', done_revision = target_revision");
    env.jobs.feed_tick();

    // Assert 2
    assert_eq!(env.pending_tasks(P), 6);
    assert_eq!(marker(&env), None);
}

#[test]
fn t_preproc_15_corrupt_marker_and_empty_plugin_are_cleared_without_touching_tasks() {
    // Arrange: 손상된 표지
    let env = Env::new();
    env.install(writer());
    let a = processed(&env, 2);
    env.pool
        .write(Priority::High, |c| {
            plugin_settings::put(c, REPROCESS, P, "{not json").unwrap();
            Ok(())
        })
        .unwrap();

    // Act
    env.jobs.feed_tick();

    // Assert 1: 표지만 사라진다 — 작업은 그대로
    assert_eq!(marker(&env), None);
    assert_eq!(env.task(P, PROVIDER, a[0]).unwrap().status, "done");

    // Arrange 2: 작업이 하나도 없는 플러그인의 표지
    let other = "com.example.reproc-empty";
    env.install(Plugin::new(other, "ok_writer").provider(
        PROVIDER,
        ProviderKind::Metadata,
        &[AssetKind::Image],
    ));
    let raw = start_raw(env.clock.now_ms());
    env.pool
        .write(Priority::High, move |c| {
            plugin_settings::put(c, REPROCESS, other, &raw).unwrap();
            Ok(())
        })
        .unwrap();
    env.jobs.feed_tick();

    // Assert 2: 끝난 것으로 보고 지운다
    let left = env
        .pool
        .read(move |c| Ok(plugin_settings::get(c, REPROCESS, other)?))
        .unwrap();
    assert_eq!(left, None);
}

// ── 강제 "전체 실행" ────────────────────────────────────────────────

#[test]
fn t_preproc_20_run_all_requeues_already_processed_and_failed_assets() {
    // Arrange: 6건 처리 완료 + 1건 실패
    let env = Env::new();
    env.install(writer());
    let a = processed(&env, 6);
    env.exec(&format!(
        "UPDATE plugin_tasks SET status = 'failed', attempts = 3, last_error = 'plugin_error' WHERE asset_id = {}",
        a[5]
    ));

    // Act
    assert!(env.jobs.run_all(P, PROVIDER).unwrap().started);
    env.wait_until("6 plugin jobs", |e| e.plugin_jobs() == 6);

    // Assert 1: 끝난 행도 pending, 실패 행은 시도·오류 초기화
    assert_eq!(env.pending_tasks(P), 6);
    let failed = env.task(P, PROVIDER, a[5]).unwrap();
    assert_eq!(
        (failed.status.as_str(), failed.attempts, failed.last_error),
        ("pending", 0, None)
    );

    // Act 2 + Assert 2: 실제로 다시 실행된다
    env.run(6);
    assert_eq!(env.invoker.call_count(), 6);
    assert_eq!(env.pending_tasks(P), 0);
}

#[test]
fn t_preproc_21_run_all_respects_the_scope_and_skips_inactive_assets() {
    // Arrange: 5건 처리 완료, 범위는 keep — 0·1 만 안, 2 는 안이지만 삭제
    let env = Env::new();
    env.install(writer());
    let a = processed(&env, 5);
    limit_to_keep(&env);
    [0, 1, 2].iter().for_each(|i| move_to_keep(&env, a[*i]));
    env.set_status(a[2], "deleted");

    // Act
    assert!(env.jobs.run_all(P, PROVIDER).unwrap().started);
    env.wait_until("2 plugin jobs", |e| e.plugin_jobs() == 2);
    env.jobs.stop();

    // Assert
    assert_eq!(env.pending_tasks(P), 2);
    assert_eq!(env.task(P, PROVIDER, a[4]).unwrap().status, "done");
    assert_eq!(env.task(P, PROVIDER, a[2]).unwrap().status, "done");
}

#[test]
fn t_preproc_06_marker_waits_for_the_scan_pipeline_like_the_feed() {
    // Arrange: 처리 완료 2건 + 표지 + 스캔 계열 작업(hash) 대기
    let env = Env::new();
    env.install(writer());
    processed(&env, 2);
    start_marker(&env);
    env.exec("INSERT INTO jobs (kind, asset_id, priority, created_at, updated_at) VALUES ('hash', NULL, 30, 1, 1)");

    // Act: 스캔 계열이 바쁘면 피드 틱 전체가 쉰다
    env.jobs.feed_tick();

    // Assert
    assert_eq!(env.pending_tasks(P), 0);
    assert!(marker(&env).is_some());

    // Act 2: 스캔 계열이 끝나면 진행
    env.exec("DELETE FROM jobs WHERE kind = 'hash'");
    env.jobs.feed_tick();
    assert_eq!(env.pending_tasks(P), 2);
}
