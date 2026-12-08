//! 보강 노드 대기자·housekeeping (T-penrich-db-03) — `tmdb_node_waiters` 의 CASCADE·정착 시각·정리, 끝난 작업 행의 노드 소멸 정리.
//!
//! 분류: Business rule (CASCADE·정착 지연·housekeeping 대상 판정) / Boundary (같은 시각·배치 크기 경계·키셋 끝) / Concurrency (중복 대기자 무시).
//! 픽스처는 `enrich_db.rs` 와 공유한다. 실제 SQLite 에 마이그레이션을 적용해 쓴다.

use crate::common::T0;
use crate::enrich_db::fx;
use crate::tmdb_support::{n, node};
use mam_db::enrich_tasks::{complete, fail, housekeeping_batch, priority};
use mam_db::tmdb::node_waiters::{
    node_waiter_add, node_waiters_delete_key, node_waiters_delete_older, node_waiters_sample_nodes,
    node_waiters_take,
};

#[test]
fn t_penrich_db_03a_deleting_a_task_cascades_its_node_waiters_and_leaves_others() {
    // Arrange: 작업 2개, 같은 요청 키를 두 작업이 기다린다
    let mut f = fx();
    f.touch("A", priority::BULK, T0);
    f.touch("B", priority::BULK, T0);
    let (a, b) = (f.task_id("A"), f.task_id("B"));
    let e_pr = f.e.plugin_ref;
    for t in [a, b] {
        assert_eq!(
            node_waiter_add(&f.db.conn, e_pr, "s1:tv:x", t, T0).unwrap(),
            1
        );
    }
    assert_eq!(
        node_waiter_add(&f.db.conn, e_pr, "s1:tv:x", a, T0 + 5).unwrap(),
        0,
        "중복은 무시"
    );
    node_waiter_add(&f.db.conn, e_pr, "d1:tv:9", a, T0).unwrap();

    // Act
    f.db.conn
        .execute("DELETE FROM plugin_enrich_tasks WHERE task_id = ?1", [a])
        .unwrap();

    // Assert: A 를 기다리던 두 행이 함께 지워지고 B 의 대기자만 남는다
    let left = node_waiters_take(&f.db.conn, e_pr, "s1:tv:x", T0 + 100, 10).unwrap();
    assert_eq!(left, vec![b]);
    assert_eq!(n(&f.db.conn, "SELECT COUNT(*) FROM tmdb_node_waiters"), 0);
}

#[test]
fn t_penrich_db_03b_take_honors_settle_time_and_limit_and_sample_reports_the_waiting_nodes() {
    // Arrange: 20초 전·방금 기록된 대기자
    let mut f = fx();
    for k in ["old1", "old2", "fresh"] {
        f.touch(k, priority::BULK, T0);
    }
    let e_pr = f.e.plugin_ref;
    for (k, at) in [("old1", T0), ("old2", T0), ("fresh", T0 + 20_000)] {
        let id = f.task_id(k);
        node_waiter_add(&f.db.conn, e_pr, "s1:tv:x", id, at).unwrap();
    }

    // Act + Assert: 표본은 요청 키의 대기 노드를 돌려준다
    let sample = node_waiters_sample_nodes(&f.db.conn, e_pr, "s1:tv:x", 50).unwrap();
    let mut keys: Vec<_> = sample.iter().map(|w| w.key_path.as_str()).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["fresh", "old1", "old2"]);
    assert!(
        sample
            .iter()
            .all(|w| (w.node_plugin_ref, w.node_provider_ref) == f.node)
    );
    assert!(
        node_waiters_sample_nodes(&f.db.conn, e_pr, "nope", 50)
            .unwrap()
            .is_empty()
    );

    // Act: 정착 시각(T0 + 10 s) 이전 것만, 한 번에 1개씩
    let first = node_waiters_take(&f.db.conn, e_pr, "s1:tv:x", T0 + 10_000, 1).unwrap();
    let second = node_waiters_take(&f.db.conn, e_pr, "s1:tv:x", T0 + 10_000, 1).unwrap();
    let third = node_waiters_take(&f.db.conn, e_pr, "s1:tv:x", T0 + 10_000, 1).unwrap();

    // Assert: 두 개를 꺼내면 어린 대기자는 남는다
    assert_eq!((first.len(), second.len(), third.len()), (1, 1, 0));
    assert_eq!(n(&f.db.conn, "SELECT COUNT(*) FROM tmdb_node_waiters"), 1);
}

#[test]
fn t_penrich_db_03c_delete_older_and_delete_key_remove_only_what_they_name() {
    // Arrange
    let mut f = fx();
    f.touch("A", priority::BULK, T0);
    f.touch("B", priority::BULK, T0);
    let (a, b) = (f.task_id("A"), f.task_id("B"));
    let e_pr = f.e.plugin_ref;
    node_waiter_add(&f.db.conn, e_pr, "k1:aaa", a, T0).unwrap();
    node_waiter_add(&f.db.conn, e_pr, "k2:bbb", a, T0 + 10).unwrap();
    node_waiter_add(&f.db.conn, e_pr, "k2:bbb", b, T0 + 10).unwrap();

    // Act + Assert: T0 + 5 미만만 (경계: 같은 시각은 남는다)
    assert_eq!(node_waiters_delete_older(&f.db.conn, T0, 10).unwrap(), 0);
    assert_eq!(
        node_waiters_delete_older(&f.db.conn, T0 + 5, 10).unwrap(),
        1
    );
    assert_eq!(
        node_waiters_delete_key(&f.db.conn, e_pr, "k2:bbb").unwrap(),
        2
    );
    assert_eq!(
        node_waiters_delete_key(&f.db.conn, e_pr, "k2:bbb").unwrap(),
        0
    );
    assert_eq!(n(&f.db.conn, "SELECT COUNT(*) FROM tmdb_node_waiters"), 0);
}

#[test]
fn t_penrich_db_03d_housekeeping_deletes_only_finished_rows_whose_depth1_node_is_gone() {
    // Arrange: 1단 노드 A 는 있고 B 는 없다 (A 아래 2단 노드는 무관). 둘 다 done, 그리고 pending 인 C·failed 인 D(노드 없음)
    let mut f = fx();
    let (pr, vr) = f.node;
    let a_node = node(&f.db.conn, pr, vr, "A", None);
    node(&f.db.conn, pr, vr, "A\u{1f}s1", Some(a_node));
    for k in ["A", "B", "C", "D"] {
        f.touch(k, priority::BULK, T0);
    }
    let (a, b, d) = (f.task_id("A"), f.task_id("B"), f.task_id("D"));
    for id in [a, b] {
        f.with_tx(|tx| complete(tx, id, 1, true, T0).unwrap());
    }
    f.with_tx(|tx| fail(tx, d, "output_invalid", T0).unwrap());
    node_waiter_add(&f.db.conn, f.e.plugin_ref, "s1:tv:x", b, T0).unwrap();

    // Act: 배치 크기 2 로 끝까지
    let (mut after, mut deleted) = (0, 0);
    loop {
        let page = housekeeping_batch(&f.db.conn, after, 2).unwrap();
        let Some(last) = page.last else { break };
        (after, deleted) = (last, deleted + page.deleted);
    }

    // Assert: 노드 없는 done(B) 만 지워지고, 노드 있는 done(A)·pending·failed 는 남는다. 노드 대기자는 CASCADE
    assert_eq!(deleted, 1);
    for k in ["A", "C", "D"] {
        f.task_id(k);
    }
    assert_eq!(n(&f.db.conn, "SELECT COUNT(*) FROM plugin_enrich_tasks"), 3);
    assert_eq!(n(&f.db.conn, "SELECT COUNT(*) FROM tmdb_node_waiters"), 0);
    assert_eq!(
        housekeeping_batch(&f.db.conn, i64::MAX, 500).unwrap().last,
        None
    );
}
