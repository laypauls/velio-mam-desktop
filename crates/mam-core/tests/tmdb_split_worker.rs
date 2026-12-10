//! 분리 후 워커·철회 (T-tmdb-revoke-04, T-tmdb-repair-05, T-tmdb-split-waiter-01~03, T-tmdb-split-miss-01, T-tmdb-split-cleanup-01) —
//! 실제 SQLite·실제 `DbGroupScope`·스텁 HTTP. 메타 소유자 E 의 철회·보수·노드 대기자 소비를 노드 소유자 A 의 데이터와 대조한다.
//!
//! 분류: Business rule (철회는 작성자=E 의 auto 연결만, `seasons=0` 존중) / Concurrency (재소비 멱등, 재대기 1회) /
//! External (재대기 실패 → 대기자 유지 후 재시도) / Time (정착 20초) / Boundary (오래된 대기자·같은 키 병합).

use mam_core::tmdb::TargetTree;
use mam_core::tmdb::reqspec;
use mam_db::Priority;
use mam_db::enrich_tasks::complete;
use mam_db::tmdb::MediaType;
use mam_db::tmdb::links::{LinkState, link_set_user, link_upsert_auto};
use mam_db::tmdb::node_waiters::node_waiter_add;
use mam_db::tmdb::requests::ReqState;

use crate::tmdb_split_env::{A, A_PROVIDER, E, W, world};
use crate::tmdb_support::Q;

const TV: (MediaType, i64) = (MediaType::Tv, 1399);

/// `(plugin_ref, provider_ref)` 의 연결 개수 보조
fn link(w: &W, key: &str) -> i64 {
    let (a, v) = (w.s.pr, w.s.vr);
    w.links_of(&format!(
        "plugin_ref = {a} AND provider_ref = {v} AND key_path = '{key}'"
    ))
}

#[test]
fn t_tmdb_revoke_04_revoking_the_meta_owner_deletes_only_links_it_wrote() {
    // Arrange: A 의 노드 연결 — E 가 쓴 것(e1), 다른 보강자 Q 가 쓴 것(q1), 사용자 고정(pin), 레거시(legacy) + A 의 시즌 번호
    let w = world();
    for k in ["e1", "q1", "pin", "legacy"] {
        w.grouped_node(k);
    }
    w.enrich_link("e1", LinkState::Linked, Some(TV));
    let (q_ref, now, pr, vr) = (w.t.plugin_ref(Q), w.now(), w.s.pr, w.s.vr);
    let e_ref = w.e_ref();
    w.s.pool
        .write(Priority::High, move |c| {
            mam_db::tmdb::links::link_upsert_enrichment(
                c,
                q_ref,
                pr,
                vr,
                "q1",
                LinkState::Linked,
                Some(TV),
                now,
            )?;
            link_set_user(c, pr, vr, "pin", Some(TV), now)?;
            link_upsert_auto(c, pr, vr, "legacy", LinkState::Linked, Some(TV), now)?;
            Ok(())
        })
        .unwrap();
    w.season_ref("e1", "s1", 1);
    // E 쪽 파생 데이터: 캐시·요청·노드 대기자(작업은 유지돼야 한다)
    let task = w.task("e1");
    w.enqueue("e1", TV.0, TV.1, false);
    w.s.pool
        .write(Priority::High, move |c| {
            mam_core::tmdb::store::write_ok(c, e_ref, "d1:tv:5:ko-KR", "tv", "{\"x\":1}", now)?;
            node_waiter_add(c, e_ref, "s1:multi:ko-KR:x", task, now)?;
            Ok(())
        })
        .unwrap();
    let e = w.e_ref();
    assert_eq!(
        w.t.count(&format!(
            "SELECT COUNT(*) FROM tmdb_requests WHERE plugin_ref = {e}"
        )),
        1
    );

    // Act: E 가 동의를 철회한다
    w.t.service.set_consent(E, false).unwrap();

    // Assert: E 가 쓴 연결만 사라지고 다른 보강자·사용자·레거시 행과 A 의 시즌 번호·작업 행은 그대로
    assert_eq!(link(&w, "e1"), 0);
    assert_eq!(
        (link(&w, "q1"), link(&w, "pin"), link(&w, "legacy")),
        (1, 1, 1)
    );
    assert_eq!(w.s.count("SELECT COUNT(*) FROM tmdb_season_refs"), 1);
    assert_eq!(w.s.count("SELECT COUNT(*) FROM plugin_enrich_tasks"), 1);
    for table in [
        "tmdb_cache",
        "tmdb_requests",
        "tmdb_node_waiters",
        "tmdb_waiters",
    ] {
        assert_eq!(
            w.t.count(&format!(
                "SELECT COUNT(*) FROM {table} WHERE plugin_ref = {e}"
            )),
            0,
            "{table}"
        );
    }
    // 한 번 더 철회해도 안전하다 (멱등)
    w.t.service.set_consent(E, false).unwrap();
    assert_eq!(link(&w, "pin"), 1);
}

/// 보수 시험 준비: show1(시즌 2개)·show2(시즌 1개, 작업 seasons=0)·show3(사용자 고정, 작업 seasons=0), 대상 밖 provider 의 링크 하나
fn repair_world() -> W {
    let w = world();
    // 작품은 노드마다 다르다 (요청 키가 겹치지 않게): show1=1399, show2=7, show3=8
    for (k, id) in [("show1", 1399), ("show2", 7), ("show3", 8)] {
        w.grouped_node(k);
        w.enrich_link(k, LinkState::Linked, Some((MediaType::Tv, id)));
        w.task(k);
    }
    w.season_ref("show1", "a", 1);
    w.season_ref("show1", "b", 2);
    w.season_ref("show2", "a", 1);
    w.season_ref("show3", "a", 1);
    // show2·show3 의 작업은 마지막 결과가 seasons=0
    for k in ["show2", "show3"] {
        let id = w.task(k);
        w.s.pool
            .write(Priority::High, move |c| {
                let tx = c.transaction()?;
                // touch 로 올라간 revision 까지 처리한 것으로 닫는다
                let target: i64 = tx.query_row(
                    "SELECT target_revision FROM plugin_enrich_tasks WHERE task_id = ?1",
                    [id],
                    |r| r.get(0),
                )?;
                complete(&tx, id, target, false, 1)?;
                tx.commit()?;
                Ok(())
            })
            .unwrap();
    }
    // show3 는 사용자 고정 (작성자 NULL) — seasons=0 이어도 시즌을 받는다
    let (pr, vr, now) = (w.s.pr, w.s.vr, w.now());
    w.s.pool
        .write(Priority::High, move |c| {
            link_set_user(c, pr, vr, "show3", Some((MediaType::Tv, 8)), now)?;
            Ok(())
        })
        .unwrap();
    // 대상 트리(tree) 밖 provider 의 연결
    let other = w.s.provider("other");
    w.s.node_in(other, &["out1"]);
    let e = w.e_ref();
    w.s.pool
        .write(Priority::High, move |c| {
            mam_db::tmdb::links::link_upsert_enrichment(
                c,
                e,
                pr,
                other,
                "out1",
                LinkState::Linked,
                Some((MediaType::Tv, 9)),
                now,
            )?;
            Ok(())
        })
        .unwrap();
    w
}

#[test]
fn t_tmdb_repair_05_repair_walks_the_meta_owners_target_tree_and_respects_the_seasons_flag() {
    // Arrange
    let w = repair_world();

    // Act
    let report = w.t.core.repair();

    // Assert: 상세 3(show1~3, 대상 밖 provider 제외), 시즌 = show1 의 1·2 + 사용자 고정 show3 의 1 (show2 는 seasons=0 이라 없음)
    assert_eq!((report.detail, report.season), (3, 3));
    let e = w.e_ref();
    let keys: Vec<String> =
        w.s.pool
            .read(|c| {
                let mut stmt = c.prepare(
                "SELECT request_key FROM tmdb_requests WHERE plugin_ref = ?1 ORDER BY request_key",
            )?;
                let rows = stmt
                    .query_map([e], |r| r.get::<_, String>(0))?
                    .collect::<rusqlite::Result<_>>()?;
                Ok(rows)
            })
            .unwrap();
    for want in [
        "d1:tv:1399:ko-KR",
        "d1:tv:7:ko-KR",
        "d1:tv:8:ko-KR",
        "n1:1399:1:ko-KR",
        "n1:1399:2:ko-KR",
        "n1:8:1:ko-KR",
    ] {
        assert!(keys.contains(&want.to_owned()), "{want} in {keys:?}");
    }
    assert!(
        !keys.iter().any(|k| k.starts_with("n1:7:")),
        "seasons=0 → 시즌 요청 없음: {keys:?}"
    );
    assert!(
        !keys.iter().any(|k| k.contains(":9:")),
        "대상 밖 provider 는 훑지 않는다: {keys:?}"
    );
    assert_eq!(keys.len(), 6);
    // 요청은 모두 E 의 것 — A 에는 요청이 없고, 노드 기원 `g` 는 A
    let a = w.s.pr;
    assert_eq!(
        w.t.count(&format!(
            "SELECT COUNT(*) FROM tmdb_requests WHERE plugin_ref = {a}"
        )),
        0
    );
    let row = w.t.request(E, "n1:1399:1:ko-KR").unwrap();
    let n = reqspec::parse(&row.params).unwrap().n.unwrap();
    assert_eq!((n.g.as_deref(), n.p.as_str()), (Some(A), A_PROVIDER));
    assert_eq!(row.state, ReqState::Deferred);
    // 다시 돌려도 요청이 늘지 않는다 (멱등 — 같은 키는 무시)
    w.t.core.repair();
    assert_eq!(
        w.t.count(&format!(
            "SELECT COUNT(*) FROM tmdb_requests WHERE plugin_ref = {e}"
        )),
        i64::try_from(keys.len()).unwrap()
    );
}

#[test]
fn t_tmdb_repair_05b_repair_needs_the_meta_owners_gate_and_a_known_target() {
    // Arrange: E 의 게이트를 닫는다
    let w = repair_world();
    w.t.service.set_consent(E, false).unwrap();
    let e = w.e_ref();

    // Act + Assert: 게이트가 닫히면 아무것도 만들지 않는다
    assert_eq!(w.t.core.repair().total(), 0);

    // Arrange: 게이트를 다시 열되 대상 트리가 알려지지 않은 플러그인뿐
    w.t.open_gate();
    w.t.targets
        .set(E, vec![TargetTree::plugin("com.example.nobody")]);

    // Act + Assert: 레지스트리에 없는 대상은 건너뛴다 (연결은 A 에 있지만 E 의 대상이 아니다)
    assert_eq!(w.t.core.repair().total(), 0);
    assert_eq!(
        w.t.count(&format!(
            "SELECT COUNT(*) FROM tmdb_requests WHERE plugin_ref = {e}"
        )),
        0
    );
}

fn waiting_world() -> (W, i64) {
    let w = world();
    w.grouped_node("k1");
    let task = w.task("k1");
    (w, task)
}

fn node_miss(w: &W, task: i64, norm: &str) {
    let spec = reqspec::search("ko-KR", norm).unwrap();
    w.t.miss.push_task_miss(E, &spec, task, w.now());
}

#[test]
fn t_tmdb_split_waiter_01_a_node_waiter_is_requeued_exactly_once_after_the_cache_arrives() {
    // Arrange: 노드 작업이 검색 미스를 낸다 (E 이름으로)
    let (w, task) = waiting_world();
    w.t.http.set(
        "/3/search/multi",
        None,
        crate::tmdb_support::ok(crate::tmdb_support::body::multi(vec![
            crate::tmdb_support::body::tv(1399, "x", "2011-04-17"),
        ])),
    );
    node_miss(&w, task, "x");

    // Act: flush → 노드 대기자 기록
    let flushed = w.t.core.flush();
    let e = w.e_ref();

    // Assert: 요청은 deferred, 대기자는 작업 id
    assert_eq!(
        (flushed.requests, flushed.node_waiters, flushed.waiters),
        (1, 1, 0)
    );
    assert_eq!(
        w.t.count(&format!(
            "SELECT COUNT(*) FROM tmdb_node_waiters WHERE plugin_ref = {e} AND task_id = {task}"
        )),
        1
    );

    // Act: 정착 뒤 승격(대기 노드가 그룹 안) → 조회 → 도착 → 소비
    w.t.advance(21_000);
    w.t.core.tick();

    // Assert: 검색은 1번, 재대기는 그 작업 id 로 정확히 한 번, 대기자는 지워졌다
    assert_eq!(w.t.http.count_path("/3/search/multi"), 1);
    assert_eq!(*w.t.node_requeue.calls.lock().unwrap(), vec![vec![task]]);
    assert_eq!(w.t.count("SELECT COUNT(*) FROM tmdb_node_waiters"), 0);
    // 다시 돌려도 (멱등) 재대기는 늘지 않는다
    w.t.advance(60_000);
    w.t.core.consume_waiters();
    w.t.core.tick();
    assert_eq!(w.t.node_requeue.calls.lock().unwrap().len(), 1);
    // 자산 재대기는 없었다
    assert!(w.t.requeue.calls.lock().unwrap().is_empty());
}

#[test]
fn t_tmdb_split_waiter_02_the_settle_delay_and_a_failed_requeue_keep_the_waiter() {
    // Arrange: 캐시가 이미 신선하다 — 미스 flush 가 곧바로 소비 대상으로 올린다
    let (w, task) = waiting_world();
    let (e, now) = (w.e_ref(), w.now());
    let spec = reqspec::search("ko-KR", "y").unwrap();
    let key = spec.key.clone();
    w.s.pool
        .write(Priority::High, move |c| {
            mam_core::tmdb::store::write_ok(c, e, &key, "search", "{\"results\":[]}", now)?;
            Ok(())
        })
        .unwrap();
    node_miss(&w, task, "y");
    w.t.core.flush();

    // Act + Assert: 정착 지연(20초) 안에는 재대기하지 않는다
    assert_eq!(w.t.core.consume_waiters(), 0);
    assert!(w.t.node_requeue.calls.lock().unwrap().is_empty());
    assert_eq!(w.t.count("SELECT COUNT(*) FROM tmdb_node_waiters"), 1);

    // Act: 정착 뒤 재대기가 실패한다 (외부 실패)
    w.t.node_requeue
        .fail
        .store(true, std::sync::atomic::Ordering::SeqCst);
    w.t.advance(21_000);
    assert_eq!(w.t.core.consume_waiters(), 0);

    // Assert: 대기자는 남아 있고 백오프 뒤에 다시 시도한다
    assert_eq!(w.t.count("SELECT COUNT(*) FROM tmdb_node_waiters"), 1);
    w.t.node_requeue
        .fail
        .store(false, std::sync::atomic::Ordering::SeqCst);
    w.t.advance(31_000);
    assert_eq!(w.t.core.consume_waiters(), 1);
    assert_eq!(*w.t.node_requeue.calls.lock().unwrap(), vec![vec![task]]);
    assert_eq!(w.t.count("SELECT COUNT(*) FROM tmdb_node_waiters"), 0);
}

#[test]
fn t_tmdb_split_waiter_03_a_search_waited_only_by_a_node_outside_every_group_is_deferred_with_zero_http()
 {
    // Arrange: 그룹 밖 노드의 작업이 검색 미스를 낸다
    let w = world();
    w.outside_node("k2");
    let task = w.task("k2");
    w.t.http.set(
        "/3/search/multi",
        None,
        crate::tmdb_support::ok(crate::tmdb_support::body::multi(vec![])),
    );
    node_miss(&w, task, "z");
    w.t.core.flush();
    w.t.advance(21_000);

    // Act
    let promoted = w.t.core.promote();
    w.t.core.tick();

    // Assert: scope 로 남고 HTTP 0, 재대기도 없다
    assert_eq!((promoted.queued, promoted.scope), (0, 1));
    assert_eq!(w.t.http.count(), 0);
    let row = w.t.request(E, "s1:multi:ko-KR:z").unwrap();
    assert_eq!(row.state, ReqState::Deferred);
    assert!(w.t.node_requeue.calls.lock().unwrap().is_empty());
    // 같은 키를 그룹 안 노드의 작업도 기다리면 통과한다 (하나라도 적격이면 승격)
    w.grouped_node("k1");
    let inside = w.task("k1");
    node_miss(&w, inside, "z");
    w.t.core.flush();
    w.t.advance(601_000);
    w.t.core.tick();
    assert_eq!(w.t.http.count_path("/3/search/multi"), 1);
}

#[test]
fn t_tmdb_split_miss_01_task_and_asset_waiters_merge_under_one_entry_and_budget_counts_once() {
    // Arrange
    let (w, task) = waiting_world();
    let spec = reqspec::search("ko-KR", "same").unwrap();
    let asset = w.t.asset();

    // Act: 같은 키에 작업·자산·같은 작업 재기록
    w.t.miss.push_task_miss(E, &spec, task, 0);
    w.t.miss.push_miss(E, &spec, asset, 0);
    w.t.miss.push_task_miss(E, &spec, task, 0);
    let entries = w.t.miss.drain();

    // Assert: 항목 하나에 대기자 둘 (중복 작업은 한 번)
    assert_eq!(entries.len(), 1);
    assert_eq!(
        (entries[0].tasks.clone(), entries[0].assets.clone()),
        (vec![task], vec![asset])
    );
    // 철회가 대기 항목을 버린다 (작업 대기자도 센다)
    w.t.miss.push_task_miss(E, &spec, task, 0);
    w.t.miss.forget_plugin(E);
    assert!(w.t.miss.is_empty());
}

#[test]
fn t_tmdb_split_cleanup_01_old_node_waiters_are_removed_and_young_ones_stay() {
    // Arrange: 31일 전·방금 기록된 노드 대기자
    let (w, task) = waiting_world();
    let e = w.e_ref();
    let day = 86_400_000_i64;
    w.t.advance(40 * day);
    let now = w.now();
    w.s.pool
        .write(Priority::High, move |c| {
            node_waiter_add(c, e, "old", task, now - 31 * day)?;
            node_waiter_add(c, e, "young", task, now)?;
            Ok(())
        })
        .unwrap();

    // Act
    let report = w.t.core.cleanup();

    // Assert
    assert_eq!(report.node_waiters, 1);
    assert_eq!(
        w.t.count("SELECT COUNT(*) FROM tmdb_node_waiters WHERE request_key = 'old'"),
        0
    );
    assert_eq!(
        w.t.count("SELECT COUNT(*) FROM tmdb_node_waiters WHERE request_key = 'young'"),
        1
    );
}
