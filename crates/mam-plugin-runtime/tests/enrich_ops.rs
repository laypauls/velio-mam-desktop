//! 보강 디스패처 운영 경로 (실패 매핑·백오프·권한 철회·전체 실행·스레드·shape 통과·고정 해제 touch) — `enrich_dispatch.rs` 와 같은 환경(실제 SQLite·게이트웨이, 보강 호출 대역).
//!
//! 분류: External(재시도·영구 실패 매핑·권한 철회) / Boundary(MAX_ATTEMPTS·백오프) / Concurrency(스레드 정지) / Business rule(전체 실행·shape 통과 회귀·RESET_LINK touch)

use crate::common_jobs;

use std::time::Duration;

use common_jobs::{E, Env, Plugin, active_env, count};
use mam_core::jobs::MAX_ATTEMPTS;
use mam_db::enrich_tasks::priority;
use mam_plugin_runtime::jobs::JobsTuning;
use mam_plugin_runtime::{AssetKind, InvokeError, Permission, ProviderKind, RunError};
use serde_json::{Value, json};

#[test]
fn t_penrich_failures_map_like_the_asset_executor_retry_then_fail_and_permanent_fail() {
    // Arrange — 백오프 없이 즉시 재시도
    let (env, _t) = active_env();
    env.jobs.set_tuning(JobsTuning {
        enrich_retry_base: Duration::ZERO,
        ..JobsTuning::default()
    });
    env.add_node("forest", "Forest");
    env.invoker
        .set_enrich(|_| Err(RunError::Invoke(InvokeError::Timeout)));

    // Act 1 — 일시 오류는 MAX_ATTEMPTS 번까지 대기로 남고, 한도에서 failed
    for i in 1..MAX_ATTEMPTS {
        env.jobs.enrich_tick();
        let row = env.etasks().remove(0);
        assert_eq!(
            (row.status.as_str(), row.attempts),
            ("pending", i),
            "attempt {i}"
        );
    }
    env.jobs.enrich_tick();

    // Assert 1
    let row = env.etasks().remove(0);
    assert_eq!(
        (row.status.as_str(), row.last_error.as_deref()),
        ("failed", Some("timeout"))
    );
    assert_eq!(env.invoker.enrich_calls().len() as i64, MAX_ATTEMPTS);
    env.jobs.enrich_tick();
    assert_eq!(
        env.invoker.enrich_calls().len() as i64,
        MAX_ATTEMPTS,
        "failed tasks are not fetched"
    );

    // Act 2 — 영구 오류는 바로 failed (스크립트 오류·잘못된 반환값)
    for (inject, code) in [
        (
            Err(RunError::Invoke(InvokeError::Script("boom".into()))),
            "script_error",
        ),
        (Ok(json!({"foo": 1})), "output_invalid"),
        (
            Ok(json!({"link": {"source": "imdb", "type": "tv", "id": 1}})),
            "output_invalid",
        ),
        (Err(RunError::Invoke(InvokeError::Oversize)), "oversize"),
    ] {
        env.exec(
            "UPDATE plugin_enrich_tasks SET status = 'pending', attempts = 0, last_error = NULL",
        );
        let r: Result<Value, RunError> = inject;
        let shared = std::sync::Mutex::new(Some(r));
        env.invoker.set_enrich(move |_| {
            shared
                .lock()
                .unwrap()
                .take()
                .unwrap_or_else(|| Ok(json!({})))
        });
        env.jobs.enrich_tick();

        // Assert 2
        let row = env.etasks().remove(0);
        assert_eq!(
            (row.status.as_str(), row.last_error.as_deref()),
            ("failed", Some(code)),
            "{code}"
        );
    }
}

#[test]
fn t_penrich_transient_errors_back_off_instead_of_hot_looping() {
    // Arrange — 기본 백오프(5초)
    let (env, _t) = active_env();
    env.add_node("forest", "Forest");
    env.invoker
        .set_enrich(|_| Err(RunError::Invoke(InvokeError::Timeout)));

    // Act — 틱을 연달아 돌려도
    env.jobs.enrich_tick();
    env.jobs.enrich_tick();
    env.jobs.enrich_tick();

    // Assert — 같은 작업을 다시 부르지 않는다 (시도 1, 대기 유지)
    assert_eq!(env.invoker.enrich_calls().len(), 1);
    let row = env.etasks().remove(0);
    assert_eq!((row.status.as_str(), row.attempts), ("pending", 1));
}

#[test]
fn t_penrich_disabled_or_revoked_during_the_call_is_not_counted_as_an_attempt() {
    // Arrange — 호출이 `Disabled`/권한 철회로 끝난다
    let (env, _t) = active_env();
    env.add_node("forest", "Forest");
    env.invoker.set_enrich(|_| Err(RunError::Disabled));

    // Act
    env.jobs.enrich_tick();
    env.invoker
        .set_enrich(|_| Err(RunError::PermissionDenied(Permission::MetaTmdb)));
    env.jobs.enrich_tick();

    // Assert — 시도 0 · 대기 유지 (켜지면 REPROCESS·시드가 다시 채운다)
    let row = env.etasks().remove(0);
    assert_eq!((row.status.as_str(), row.attempts), ("pending", 0));
}

#[test]
fn t_penrich_run_all_revives_failed_tasks_of_the_enricher() {
    // Arrange — 실패한 작업 2건
    let (mut env, _t) = active_env();
    env.add_node("a", "A");
    env.add_node("b", "B");
    env.invoker
        .set_enrich(|_| Err(RunError::Invoke(InvokeError::Script("x".into()))));
    env.jobs.enrich_tick();
    assert!(env.etasks().iter().all(|x| x.status == "failed"));

    // Act — 설정을 바꾼 뒤 "전체 실행" (보강 provider 도 거부되지 않는다)
    assert!(env.jobs.run_all(E, "tmdb").unwrap().started);
    env.wait_until("failed tasks revived", |e| {
        e.etasks().iter().all(|x| x.status == "pending")
    });
    env.restart(); // 스레드를 join 한다

    // Assert — 되살아났다 (시도·오류 초기화, 새 revision)
    let rows = env.etasks();
    assert!(rows.iter().all(|x| x.status == "pending"
        && x.attempts == 0
        && x.last_error.is_none()
        && x.target == 2));
    assert_eq!(
        rows.iter().map(|x| x.priority).collect::<Vec<_>>(),
        [priority::BULK; 2]
    );
}

#[test]
fn t_penrich_run_all_of_an_unknown_provider_or_disabled_plugin_is_rejected_like_other_kinds() {
    // Arrange
    let (env, _t) = active_env();

    // Act + Assert
    assert!(env.jobs.run_all(E, "no-such-provider").is_err());
    env.disable(E);
    assert!(env.jobs.run_all(E, "tmdb").is_err());
}

#[test]
fn t_penrich_thread_processes_pending_tasks_and_stops_promptly() {
    // Arrange — 스레드 하나 (`mam-plugin-enrich`)
    let (mut env, _t) = active_env();
    env.add_node("a", "A");
    env.add_node("b", "B");
    env.jobs.start_enrich();
    env.jobs.start_enrich(); // 두 번 불러도 스레드는 하나

    // Act
    env.wait_until("both tasks processed", |e| {
        let rows = e.etasks();
        rows.len() == 2 && rows.iter().all(|x| x.status == "done")
    });

    // Assert — 정지 신호에 곧 끝난다 (join 이 돌아온다)
    env.jobs.stop();
    assert_eq!(env.invoker.enrich_calls().len(), 2);
    env.restart();
}

#[test]
fn t_penrich_shape_declared_structure_output_with_attrs_succeeds_end_to_end_and_touches_the_enricher()
 {
    // Arrange — `shape: "series"` 를 선언한 구성 provider(실제 워커·실행기). 보강자 E 는 켜짐으로 등록
    let env = Env::new();
    env.install(
        Plugin::new("com.example.sm", "scripted")
            .provider("meta.run", ProviderKind::Structure, &[AssetKind::Image])
            .shape("series"),
    );
    env.install_enricher();
    env.set_granted(E, &Permission::ALL);
    env.set_registry_for(true, "com.example.sm", "meta.run", true);
    let a = env.add_asset("image", "a.jpg");
    env.edit(a);
    env.jobs.feed_tick();
    env.invoker.script(vec![json!({"out": {
        "path": [{"key": "show", "title": "Show"}, {"key": "s1", "title": "S1", "attrs": {"season": 1}}],
        "attrs": {"season": 1, "episode": 2}
    }})]);

    // Act
    let done = env.run(1);

    // Assert — 이전에는 `attrs` 가 `output_invalid`(shape 없음)로 거부됐다. 이제 기록되고 시즌·회차 번호가 남는다
    assert!(
        matches!(done[0].outcome, Ok(mam_core::jobs::JobOutcome::Done)),
        "{done:?}"
    );
    let task = env.task("com.example.sm", "meta.run", a).unwrap();
    assert_eq!((task.status.as_str(), task.last_error), ("done", None));
    assert_eq!(count(&env, "tmdb_season_refs"), 1);
    assert_eq!(count(&env, "tmdb_episode_refs"), 1);
    // 같은 트랜잭션의 touch — 1단 노드 생성 → 보강 작업 1건 (우선순위 30)
    let rows = env.etasks();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (
            rows[0].key.as_str(),
            rows[0].priority,
            rows[0].status.as_str()
        ),
        ("show", priority::NODE_CHANGED, "pending")
    );
}

#[test]
fn t_penrich_without_a_declared_shape_the_same_attrs_output_is_rejected() {
    // Arrange — 같은 출력, `shape` 선언 없음 (대조군)
    let env = Env::new();
    env.install(Plugin::new("com.example.sm", "scripted").provider(
        "meta.run",
        ProviderKind::Structure,
        &[AssetKind::Image],
    ));
    let a = env.add_asset("image", "a.jpg");
    env.edit(a);
    env.jobs.feed_tick();
    env.invoker.script(vec![json!({"out": {
        "path": [{"key": "show", "title": "Show"}],
        "attrs": {"season": 1}
    }})]);

    // Act
    env.run(1);

    // Assert
    let task = env.task("com.example.sm", "meta.run", a).unwrap();
    assert_eq!(
        (task.status.as_str(), task.last_error.as_deref()),
        ("failed", Some("output_invalid"))
    );
    assert_eq!(
        count(&env, "tmdb_season_refs") + count(&env, "plugin_struct_nodes"),
        0
    );
}

#[test]
fn t_penrich_reset_link_touch_covers_only_depth1_nodes_of_enriched_trees() {
    // Arrange — 처리를 끝낸 작업 1건
    let (env, _t) = active_env();
    let node = env.add_node("forest", "Forest");
    env.jobs.enrich_tick();
    assert_eq!(env.etasks()[0].status, "done");

    // Act + Assert — 보강자가 맡은 트리의 1단 노드: 작업이 우선순위 10(RESET_LINK)으로 다시 대기한다
    assert_eq!(
        env.jobs
            .touch_enrichment_node(common_jobs::SM, common_jobs::SM_PROVIDER, node)
            .unwrap(),
        1
    );
    let row = env.etasks().remove(0);
    assert_eq!(
        (row.status.as_str(), row.priority, row.target),
        ("pending", priority::RESET_LINK, 2)
    );
    // 다른 구성 provider·없는 노드·다른 플러그인의 노드는 0 (자산 재대기를 쓰는 레거시 경로)
    assert_eq!(
        env.jobs
            .touch_enrichment_node(common_jobs::SM, "other", node)
            .unwrap(),
        0
    );
    assert_eq!(
        env.jobs
            .touch_enrichment_node(common_jobs::SM, common_jobs::SM_PROVIDER, 888_888)
            .unwrap(),
        0
    );
    assert_eq!(
        env.jobs
            .touch_enrichment_node("com.example.nobody", common_jobs::SM_PROVIDER, node)
            .unwrap(),
        0
    );
    // 보강자가 없으면(꺼짐) 0
    env.set_registry(false, true);
    assert_eq!(
        env.jobs
            .touch_enrichment_node(common_jobs::SM, common_jobs::SM_PROVIDER, node)
            .unwrap(),
        0
    );
    assert_eq!(env.etasks()[0].target, 2, "nothing else was touched");
}
