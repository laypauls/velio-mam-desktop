//! 플러그인 적용 범위가 실행 시점에 닿는 경로 (T-pscope-20 ~ 21) — 실행기의 `out_of_scope` 닫기.
//!
//! 분류: Business rule (범위 밖 자산은 호출 없이 done(out_of_scope), 결과 유지, 범위 안으로 돌아오면 다시 처리) /
//! Concurrency (범위 변경이 대기 작업을 만든 뒤에 일어난다). 실제 SQLite·실제 워커.

use crate::common_jobs;

use common_jobs::{Env, Plugin};
use mam_core::jobs::JobOutcome;
use mam_db::Priority;
use mam_db::plugin_scope::{Scope, set_scope};
use mam_plugin_runtime::{AssetKind, ProviderKind};

const P: &str = "com.example.scope";

fn writer() -> Plugin {
    Plugin::new(P, "ok_writer").provider(
        "meta.extract",
        ProviderKind::Metadata,
        &[AssetKind::Image],
    )
}

/// 관리 폴더 `keep` (자산 위치 `keep/…` 가 안) 을 만들고 플러그인 범위를 그 폴더로 한정한다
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

fn move_to(env: &Env, asset: i64, path_key: &str) {
    env.exec(&format!(
        "UPDATE file_locations SET rel_path = '{path_key}', path_key = '{path_key}' WHERE asset_id = {asset}"
    ));
}

#[test]
fn t_pscope_20_out_of_scope_task_is_closed_without_invoking_keeps_results_and_requeues_when_back_in_scope()
 {
    // Arrange: 범위 전체에서 대기 작업이 올라갔고(러너 시작 전), 이전 실행이 남긴 KV 가 있다
    let env = Env::new();
    env.install(writer());
    let asset = env.add_asset("image", "a.jpg");
    env.edit(asset);
    env.jobs.feed_tick();
    env.exec(&format!(
        "INSERT INTO plugin_kv (plugin_ref, asset_id, key, value, updated_at)
         SELECT plugin_ref, {asset}, 'prev', '1', 1 FROM plugins WHERE plugin_id = '{P}'"
    ));
    let kv = env.kv_rows();
    assert_eq!(
        env.task(P, "meta.extract", asset).unwrap().status,
        "pending"
    );

    // Act 1: 범위가 `keep` 폴더로 좁혀진 뒤 실행 (자산은 폴더 밖)
    limit_to_keep(&env);
    let done = env.run(1);

    // Assert 1: 호출 없이 done(out_of_scope), 기존 KV 유지, 대기 job 없음
    assert!(matches!(done[0].outcome, Ok(JobOutcome::Done)));
    assert_eq!(env.invoker.call_count(), 0, "범위 밖은 호출하지 않는다");
    let t = env.task(P, "meta.extract", asset).unwrap();
    assert_eq!(
        (t.status.as_str(), t.last_error.as_deref(), t.done),
        ("done", Some("out_of_scope"), t.target)
    );
    assert_eq!(env.kv_rows(), kv, "기존 결과는 그대로");
    assert!(env.jobs_rows().is_empty());

    // Act 2: 범위 밖에서 편집해도 피드가 작업을 만들지 않는다
    env.edit(asset);
    env.jobs.feed_tick();
    let still = env.task(P, "meta.extract", asset).unwrap();
    assert_eq!(
        still.status, "done",
        "범위 밖 편집은 대기로 되살리지 않는다"
    );

    // Act 3: 폴더 안으로 이동 (스캐너는 revision 을 올리고 outbox 이벤트를 남긴다)
    move_to(&env, asset, "keep/a.jpg");
    env.edit(asset);
    env.jobs.feed_tick();
    let done = env.run(1);

    // Assert 3: 범위 안으로 들어오면 다시 처리된다
    assert!(matches!(done[0].outcome, Ok(JobOutcome::Done)));
    assert_eq!(env.invoker.call_count(), 1);
    let t = env.task(P, "meta.extract", asset).unwrap();
    assert_eq!((t.status.as_str(), t.last_error), ("done", None));
}

#[test]
fn t_pscope_21_in_scope_asset_runs_normally_when_the_plugin_is_limited_to_its_folder() {
    // Arrange: 자산이 `keep` 폴더 안, 범위도 `keep`
    let env = Env::new();
    env.install(writer());
    let asset = env.add_asset("image", "b.jpg");
    move_to(&env, asset, "keep/b.jpg");
    limit_to_keep(&env);
    env.edit(asset);
    env.jobs.feed_tick();

    // Act
    env.run(1);

    // Assert
    assert_eq!(env.invoker.call_count(), 1);
    assert_eq!(env.task(P, "meta.extract", asset).unwrap().status, "done");
    assert!(env.kv_rows() > 0);
}
