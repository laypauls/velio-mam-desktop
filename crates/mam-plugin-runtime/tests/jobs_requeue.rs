//! 자산 단위 재대기 `PluginJobs::requeue_assets` (T-preq-01 ~ 04) — TMDB 워커·연결 해제가 쓴다. 실제 SQLite, 러너 없음(대기 작업이 몰래 처리되지 않는다).
//!
//! 분류: Business rule(모든 provider 의 `done` 만·작업 행 없는 자산은 만들지 않음·멱등) / Boundary(빈 목록·200개 경계 넘김) /
//! Concurrency(백프레셔) / Validation(제거된 플러그인)

use crate::common_jobs;

use common_jobs::{Env, Plugin};
use mam_plugin_runtime::jobs::JobsTuning;
use mam_plugin_runtime::{AssetKind, ProviderKind, RequeueError};

const P: &str = "com.example.requeue";
const A: &str = "series";
const B: &str = "extra";
const PRIORITY: i64 = 90;

fn env() -> Env {
    let env = Env::new();
    env.install(
        Plugin::new(P, "ok_writer")
            .provider(A, ProviderKind::Metadata, &[AssetKind::Image])
            .provider(B, ProviderKind::Metadata, &[AssetKind::Image]),
    );
    env
}

/// `done` 작업을 이미 끝난 상태(완료 revision = 목표)로 만든다
fn done(env: &Env, provider: &str, asset: i64) {
    env.seed_task(P, provider, asset, 1, "done", None);
    env.exec("UPDATE plugin_tasks SET done_revision = target_revision WHERE status = 'done'");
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

#[test]
fn t_preq_01_requeues_done_tasks_of_every_provider_once_per_asset_at_the_given_priority() {
    // Arrange: 자산 a 는 두 provider 에서, b 는 한 곳에서 끝남. c 는 목록에 없다
    let env = env();
    let (a, b, c) = (
        env.add_asset("image", "a.jpg"),
        env.add_asset("image", "b.jpg"),
        env.add_asset("image", "c.jpg"),
    );
    done(&env, A, a);
    done(&env, B, a);
    done(&env, A, b);
    done(&env, A, c);
    assert_eq!((env.pending_tasks(P), env.plugin_jobs()), (0, 0));

    // Act
    let n = env.jobs.requeue_assets(P, &[a, b], PRIORITY).unwrap();
    let again = env.jobs.requeue_assets(P, &[a, b], PRIORITY).unwrap();

    // Assert: 자산 2개(작업 3개), 지정한 우선순위, 목록 밖 자산·두 번째 호출은 0
    assert_eq!((n, again), (2, 0));
    assert_eq!((env.pending_tasks(P), env.plugin_jobs()), (3, 2));
    assert_eq!(job_priorities(&env), [PRIORITY]);
}

#[test]
fn t_preq_02_failed_pending_and_missing_tasks_are_left_alone_and_empty_input_is_a_noop() {
    // Arrange: 실패(오류 있음)·이미 pending 인 작업, 작업 행이 없는 자산
    let env = env();
    let (failed, pending, bare) = (
        env.add_asset("image", "f.jpg"),
        env.add_asset("image", "p.jpg"),
        env.add_asset("image", "n.jpg"),
    );
    env.seed_task(P, A, failed, 1, "failed", Some("script_error"));
    env.seed_task(P, A, pending, 1, "pending", None);
    let rows_before = env.task_rows(P);

    // Act
    let n = env
        .jobs
        .requeue_assets(P, &[failed, pending, bare], PRIORITY)
        .unwrap();
    let empty = env.jobs.requeue_assets(P, &[], PRIORITY).unwrap();

    // Assert: 아무것도 다시 대기시키지 않고 작업 행도 만들지 않는다
    assert_eq!((n, empty), (0, 0));
    assert_eq!(env.task_rows(P), rows_before);
    assert_eq!(env.plugin_jobs(), 0);
}

#[test]
fn t_preq_03_backpressure_writes_nothing_and_a_removed_plugin_is_not_installed() {
    // Arrange: 대기 작업 상한을 2 로 낮추고 pending 2건 + 끝난 작업 1건
    let env = env();
    let t = JobsTuning {
        pending_cap: 2,
        ..JobsTuning::default()
    };
    env.jobs.set_tuning(t);
    let (x, y, z) = (
        env.add_asset("image", "x.jpg"),
        env.add_asset("image", "y.jpg"),
        env.add_asset("image", "z.jpg"),
    );
    env.seed_task(P, A, x, 1, "pending", None);
    env.seed_task(P, A, y, 1, "pending", None);
    done(&env, A, z);

    // Act
    let busy = env.jobs.requeue_assets(P, &[z], PRIORITY);
    let gone = env.jobs.requeue_assets("com.example.gone", &[z], PRIORITY);

    // Assert
    assert!(matches!(busy, Err(RequeueError::Backpressure)));
    assert_eq!(env.pending_tasks(P), 2, "아무것도 쓰지 않았다");
    assert!(matches!(gone, Err(RequeueError::NotInstalled)));
}

#[test]
fn t_preq_04_a_list_larger_than_one_chunk_is_requeued_completely() {
    // Arrange: 200개 경계를 넘는 450개
    let env = env();
    let assets: Vec<i64> = (0..450)
        .map(|i| env.add_asset("image", &format!("a{i}.jpg")))
        .collect();
    for a in &assets {
        env.seed_task(P, A, *a, 1, "done", None);
    }
    env.exec("UPDATE plugin_tasks SET done_revision = target_revision WHERE status = 'done'");

    // Act
    let n = env.jobs.requeue_assets(P, &assets, PRIORITY).unwrap();

    // Assert
    assert_eq!(n, 450);
    assert_eq!((env.pending_tasks(P), env.plugin_jobs()), (450, 450));
}
