//! 보강 디스패처 (T-penrich-04 / 05 / 06 / 07 / 08 + 시드·양보) — 실제 SQLite(V39)·실제 게이트웨이·실제 TMDB 서비스(스텁 HTTP). 운영 경로는 `enrich_ops.rs`.
//! 보강 호출은 `TestInvoker::set_enrich` 의 대역이 대신하고, 대역은 실제 게이트웨이 `meta.*` 를 디스패처가 만든 **노드 범위**로 부른다.
//! 디스패처는 `enrich_tick()` 으로 스레드 없이 결정적으로 돈다.
//!
//! 분류: Concurrency(호출 중 touch·멱등 재처리) / Business rule(게이트·양보·시드 1회·표지) / External(node_gone·캐시 도착)

use crate::common_jobs;

use common_jobs::{E, Env, active_env, count, searching};
use mam_core::jobs::JobKind;
use mam_core::tmdb::dto::{Candidate, SearchBody};
use mam_core::tmdb::store;
use mam_db::enrich_tasks::{priority, touch_tasks};
use mam_db::tmdb::MediaType;
use mam_db::{Priority, plugin_registry};
use serde_json::json;

#[test]
fn t_penrich_07_gate_off_makes_no_invocation_and_no_requests_and_gate_on_invokes() {
    // Arrange — 동의 전(E 는 `meta.tmdb` 허용 없음). 레지스트리는 낡아서 "켜짐"이라고 해도 디스패처의 자체 게이트가 막아야 한다
    let env = Env::new();
    let t = env.attach_tmdb();
    env.install_enricher();
    env.add_node("forest", "Forest");
    env.set_registry(true, true);
    searching(&env);

    // Act 1 — 게이트 OFF
    env.jobs.enrich_tick();
    env.jobs.enrich_tick();

    // Assert 1 — 호출 0, TMDB 요청 0, 미스 기록 0, 작업은 건드리지 않았다
    assert_eq!(env.invoker.enrich_calls().len(), 0);
    assert_eq!(count(&env, "tmdb_requests"), 0);
    assert!(t.svc.miss().is_empty());
    assert_eq!(t.http.0.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert!(
        env.etasks()
            .iter()
            .all(|x| x.status == "pending" && x.attempts == 0)
    );

    // Act 2 — 동의 + 키 (게이트 ON)
    env.open_gate(&t);
    env.jobs.enrich_tick();

    // Assert 2 — 호출됐다. 입력은 노드뿐이다 (자산·경로 없음). 재처리 표지가 모든 작업을 한 번 더 touch(revision 2)했고 표지는 지워졌다
    let calls = env.invoker.enrich_calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].params,
        json!({"kind": "enrichment", "shape": "series",
               "node": {"key": "forest", "title": "Forest", "depth": 1, "attrs": {}}, "revision": 2})
    );
    assert_eq!(
        (
            calls[0].node.owner_plugin.as_str(),
            calls[0].node.owner_provider.as_str(),
            calls[0].node.key.as_str()
        ),
        (common_jobs::SM, common_jobs::SM_PROVIDER, "forest")
    );
    assert_eq!(
        count(
            &env,
            &format!("settings WHERE key = 'plugin_reprocess:{E}'")
        ),
        0
    );
    assert_eq!(env.etasks()[0].status, "done");
    // 미스의 대기자는 이 호출의 작업이다
    let entries = t.svc.miss().drain();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].tasks, vec![calls[0].node.task_id]);
    assert!(entries[0].assets.is_empty());
}

#[test]
fn t_penrich_04_a_touch_during_the_call_leaves_the_task_pending_and_it_runs_again() {
    // Arrange — 첫 호출 중에 구성 기록이 같은 노드를 touch 한다
    let (env, _t) = active_env();
    env.add_node("forest", "Forest");
    let (pool, clock) = (env.pool.clone(), env.clock.clone());
    env.invoker.set_enrich(move |c| {
        if c.params["revision"] == json!(1) {
            let (id, now) = (c.node.task_id, {
                use mam_db::Clock;
                clock.now_ms()
            });
            pool.write(Priority::High, move |conn| {
                Ok(touch_tasks(conn, &[id], priority::NODE_CHANGED, now)?)
            })
            .unwrap();
        }
        Ok(json!({}))
    });

    // Act 1
    let more = env.jobs.enrich_tick();

    // Assert 1 — 처리한 revision(1)까지만 완료, 새 revision(2)이 남아 pending
    assert!(!more);
    let row = env.etasks().remove(0);
    assert_eq!(
        (row.status.as_str(), row.done, row.target),
        ("pending", 1, 2)
    );
    assert_eq!(env.invoker.enrich_calls().len(), 1);

    // Act 2 — 다시 실행된다
    env.jobs.enrich_tick();

    // Assert 2
    let row = env.etasks().remove(0);
    assert_eq!((row.status.as_str(), row.done, row.target), ("done", 2, 2));
    assert_eq!(env.invoker.enrich_calls().len(), 2);
    assert_eq!(env.invoker.enrich_calls()[1].params["revision"], 2);
}

#[test]
fn t_penrich_06_a_vanished_node_closes_the_task_without_invoking_and_housekeeping_removes_it() {
    // Arrange — 한 번 처리해 둔다
    let (env, _t) = active_env();
    env.add_node("forest", "Forest");
    env.jobs.enrich_tick();
    assert_eq!(env.invoker.enrich_calls().len(), 1);
    // 노드가 비어 지워졌다. 그 사이 touch 가 와서 작업이 다시 대기한다
    env.delete_nodes();
    env.exec(
        "UPDATE plugin_enrich_tasks SET target_revision = target_revision + 1, status = 'pending'",
    );

    // Act 1
    env.jobs.enrich_tick();

    // Assert 1 — 호출하지 않고 `done(node_gone)`
    assert_eq!(env.invoker.enrich_calls().len(), 1);
    let row = env.etasks().remove(0);
    assert_eq!(
        (row.status.as_str(), row.last_error.as_deref()),
        ("done", Some("node_gone"))
    );

    // Act 2 — 할 일이 없는 틱이 하우스키핑을 돈다
    env.jobs.enrich_tick();

    // Assert 2 — 노드 없는 done 행이 지워졌다
    assert!(env.etasks().is_empty());
}

#[test]
fn t_penrich_08_a_miss_waits_on_the_node_task_a_cache_arrival_touches_it_and_the_link_is_written() {
    // Arrange — 게이트 ON, 캐시 비어 있음. (워커 flush·소비는 `mam-core` 시험이 보고, 여기서는 도착 뒤의 `touch_tasks` — `DbNodeRequeue` 가 하는 일 — 를 직접 부른다)
    let (env, t) = active_env();
    env.open_gate(&t);
    env.add_node("forest", "Forest");
    searching(&env);

    // Act 1 — 첫 호출은 미스 → 보류
    env.jobs.enrich_tick();

    // Assert 1 — 미스 대기자 = 작업, 연결은 아직 없다
    let task = env.invoker.enrich_calls()[0].node.task_id;
    let entries = t.svc.miss().drain();
    assert_eq!((entries.len(), entries[0].tasks.clone()), (1, vec![task]));
    assert!(env.link("forest").is_none());
    assert_eq!(env.etasks()[0].status, "done");

    // Act 2 — 검색 결과가 E 의 캐시에 도착 → 작업 touch(우선순위 20) → 다음 틱
    let body = serde_json::to_string(&SearchBody {
        results: vec![Candidate {
            id: 11,
            media_type: MediaType::Tv,
            title: "Forest".to_owned(),
            original_title: "Forest".to_owned(),
            original_language: "ko".to_owned(),
            year: Some(2020),
            origin_country: vec![],
            vote_count: 10,
            popularity: 1.0,
        }],
    })
    .unwrap();
    env.pool
        .write(Priority::High, move |c| {
            let pr = plugin_registry::ensure(c, E).unwrap();
            store::write_ok(
                c,
                pr,
                "s1:multi:ko-KR:forest",
                "search",
                &body,
                common_jobs::T0,
            )?;
            touch_tasks(c, &[task], priority::CACHE_ARRIVED, common_jobs::T0)?;
            Ok(())
        })
        .unwrap();
    assert_eq!(env.etasks()[0].priority, priority::CACHE_ARRIVED);
    env.jobs.enrich_tick();

    // Assert 2 — 연결이 노드 소유자(SM)의 키로 기록되고 E 의 상세 요청이 들어갔다. 사용자 고정이 아니다
    assert_eq!(
        env.link("forest"),
        Some(("auto".into(), "linked".into(), Some("tv".into()), Some(11)))
    );
    assert_eq!(
        env.count(&format!("SELECT COUNT(*) FROM tmdb_requests r JOIN plugins p ON p.plugin_ref = r.plugin_ref WHERE p.plugin_id = '{E}' AND r.request_key = 'd1:tv:11:ko-KR'")),
        1
    );
    assert_eq!(env.etasks()[0].status, "done");
}

#[test]
fn t_penrich_05_reprocessing_an_identical_result_writes_nothing_more() {
    // Arrange — 항상 같은 연결을 돌려준다
    let (env, _t) = active_env();
    env.add_node("forest", "Forest");
    env.invoker
        .set_enrich(|_| Ok(json!({"link": {"source": "tmdb", "type": "tv", "id": 5}})));
    env.jobs.enrich_tick();
    let (links, reqs) = (count(&env, "tmdb_links"), count(&env, "tmdb_requests"));
    let first = env.link("forest");
    env.exec(
        "UPDATE plugin_enrich_tasks SET target_revision = target_revision + 1, status = 'pending'",
    );

    // Act
    env.jobs.enrich_tick();

    // Assert — 두 번 호출했지만 연결·요청은 그대로
    assert_eq!(env.invoker.enrich_calls().len(), 2);
    assert_eq!(
        (count(&env, "tmdb_links"), count(&env, "tmdb_requests")),
        (links, reqs)
    );
    assert_eq!(env.link("forest"), first);
    assert_eq!(env.etasks()[0].status, "done");
}

#[test]
fn t_penrich_seed_inserts_tasks_for_preexisting_nodes_exactly_once_and_is_idempotent_across_restarts()
 {
    // Arrange — 이미 있는 노드 3개 (구성 기록을 거치지 않아 touch 가 없었다)
    let (mut env, _t) = active_env();
    for (k, title) in [("a", "A"), ("b", "B"), ("c", "C")] {
        env.add_node(k, title);
    }

    // Act 1 — 처음 틱: 시드 → 3건 처리
    env.jobs.enrich_tick();
    let first = env.etasks();

    // Assert 1 — 노드마다 정확히 1행 (revision 1), 모두 처리됨. 한 번 더 틱해도 그대로
    assert_eq!(
        first.iter().map(|x| x.key.as_str()).collect::<Vec<_>>(),
        ["a", "b", "c"]
    );
    assert!(
        first
            .iter()
            .all(|x| x.target == 1 && x.done == 1 && x.status == "done")
    );
    env.jobs.enrich_tick();
    assert_eq!(env.etasks(), first);
    assert_eq!(env.invoker.enrich_calls().len(), 3);

    // Act 2 — 앱 재시작(새 디스패처 상태) 후 다시 시드
    env.restart();
    env.jobs.enrich_tick();

    // Assert 2 — `ON CONFLICT DO NOTHING`: 행·revision·상태 불변, 재호출 없음
    assert_eq!(env.etasks(), first);
    assert_eq!(env.invoker.enrich_calls().len(), 3);
}

#[test]
fn t_penrich_seed_runs_again_when_the_pair_disappears_and_comes_back() {
    // Arrange
    let (env, _t) = active_env();
    env.add_node("a", "A");
    env.jobs.enrich_tick();
    // 보강자가 꺼졌다가(쌍이 사라진다) 그 사이 새 노드가 생기고(touch 없음) 다시 켜졌다
    env.set_registry(false, true);
    env.jobs.enrich_tick();
    env.add_node("b", "B");

    // Act
    env.set_registry(true, true);
    env.jobs.enrich_tick();

    // Assert — 다시 켜지면 시드가 빠진 노드를 채운다
    assert_eq!(
        env.etasks()
            .iter()
            .map(|x| x.key.as_str())
            .collect::<Vec<_>>(),
        ["a", "b"]
    );
    assert!(env.etasks().iter().all(|x| x.status == "done"));
}

#[test]
fn t_penrich_dispatcher_yields_to_structure_jobs_pause_and_scan_family() {
    // Arrange — 대기 작업 1건
    let (env, _t) = active_env();
    env.add_node("forest", "Forest");
    let asset = env.add_asset("image", "a.jpg");
    let enqueue = |kind: &str| {
        // 같은 종류의 `jobs` 행 1건 (대기) — 구성·메타 작업이 남아 있는 상태
        env.exec(&format!(
            "INSERT INTO jobs (kind, asset_id, priority, status, created_at, updated_at, not_before) VALUES ('{kind}', {asset}, 70, 'pending', 1, 1, 0)"
        ));
    };

    // Act + Assert 1 — 플러그인(구성 포함) 작업이 대기 중 → 비켜 준다
    enqueue("plugin");
    env.jobs.enrich_tick();
    assert_eq!(
        env.invoker.enrich_calls().len(),
        0,
        "structure/plugin jobs pending"
    );
    env.exec("DELETE FROM jobs");

    // 스캔 계열(메타·썸네일·해시)이 바쁘면 비켜 준다
    enqueue("thumb");
    env.jobs.enrich_tick();
    assert_eq!(env.invoker.enrich_calls().len(), 0, "scan family busy");
    env.exec("DELETE FROM jobs");

    // 플러그인 작업 일시정지 중에도 쉰다
    env.queue.pause(Some(JobKind::Plugin)).unwrap();
    env.jobs.enrich_tick();
    assert_eq!(env.invoker.enrich_calls().len(), 0, "plugin jobs paused");
    env.queue.resume(Some(JobKind::Plugin)).unwrap();

    // Act 2 — 모두 풀렸다
    env.jobs.enrich_tick();

    // Assert 2
    assert_eq!(env.invoker.enrich_calls().len(), 1);
}
