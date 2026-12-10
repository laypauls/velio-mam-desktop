//! 보강 노드 작업(V39 `plugin_enrich_tasks`) — T-penrich-db-01 ~ 03 (touch·가져오기·시드·완료·재시도). 노드 대기자·housekeeping 은 `enrich_waiters.rs`.
//!
//! 분류: Happy (touch·가져오기·시드·완료) / Boundary (key_path CHECK·32자 오류·배치 경계) / Business rule (revision 역전 방지·
//! 우선순위 규칙·failed 되살림) / Concurrency (touch 멱등·호출 중 touch). 실제 SQLite 에 마이그레이션을 적용해 쓴다.
//! 제거·철회·백업은 `enrich_purge.rs`, 연결 우선순위는 `enrich_links.rs`.

use crate::common::{T0, TestDb, migrated_db};
use crate::tmdb_support::{ids, n, node};
use mam_db::enrich_tasks::{
    EnrichTask, Enricher, NodeKey, close_done, complete, counts, fail, fetch_pending, priority,
    retry_later, seed_insert, seed_keys_page, touch_all_batch, touch_node,
};

pub struct Fx {
    pub db: TestDb,
    pub e: Enricher,
    /// 대상 구성 (node_plugin_ref, node_provider_ref)
    pub node: (i64, i64),
}

pub fn fx() -> Fx {
    let db = migrated_db();
    let (e_pr, e_vr) = ids(&db.conn, "app.velio.tmdb", "tmdb");
    let node = ids(&db.conn, "app.velio.series", "series");
    Fx {
        db,
        e: Enricher {
            plugin_ref: e_pr,
            provider_ref: e_vr,
        },
        node,
    }
}

impl Fx {
    pub fn key<'a>(&self, key: &'a str) -> NodeKey<'a> {
        NodeKey {
            plugin_ref: self.node.0,
            provider_ref: self.node.1,
            key_path: key,
        }
    }

    /// touch 한 번 (한 트랜잭션) — 새 target_revision
    pub fn touch(&mut self, key: &str, prio: i64, now: i64) -> i64 {
        let (e, k) = (self.e, self.key(key));
        let tx = self.db.conn.transaction().unwrap();
        let rev = touch_node(&tx, e, k, prio, now).unwrap();
        tx.commit().unwrap();
        rev
    }

    pub fn task_id(&self, key: &str) -> i64 {
        self.db
            .conn
            .query_row(
                "SELECT task_id FROM plugin_enrich_tasks WHERE key_path = ?1",
                [key],
                |r| r.get(0),
            )
            .unwrap()
    }

    /// `(target, done, status, priority, attempts, last_error, seasons)`
    pub fn row(&self, key: &str) -> (i64, i64, String, i64, i64, Option<String>, i64) {
        self.db
            .conn
            .query_row(
                "SELECT target_revision, done_revision, status, priority, attempts, last_error, seasons
                 FROM plugin_enrich_tasks WHERE key_path = ?1",
                [key],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                    ))
                },
            )
            .unwrap()
    }

    pub fn with_tx<T>(&mut self, f: impl FnOnce(&rusqlite::Transaction<'_>) -> T) -> T {
        let tx = self.db.conn.transaction().unwrap();
        let out = f(&tx);
        tx.commit().unwrap();
        out
    }
}

#[test]
fn t_penrich_db_01a_touch_is_idempotent_bumps_revision_and_keeps_one_row_per_node_and_enricher() {
    // Arrange
    let mut f = fx();

    // Act
    let first = f.touch("A", priority::NODE_CHANGED, T0);
    let second = f.touch("A", priority::NODE_CHANGED, T0 + 1);
    let other_node = f.touch("B", priority::NODE_CHANGED, T0);

    // Assert: 같은 (노드, 보강자) 는 1행 — revision 만 오른다. 다른 노드는 새 행
    assert_eq!((first, second, other_node), (1, 2, 1));
    assert_eq!(n(&f.db.conn, "SELECT COUNT(*) FROM plugin_enrich_tasks"), 2);
    let (target, done, status, prio, attempts, err, seasons) = f.row("A");
    assert_eq!(
        (target, done, status.as_str(), prio, attempts, err, seasons),
        (2, 0, "pending", priority::NODE_CHANGED, 0, None, 1)
    );
}

#[test]
fn t_penrich_db_01b_second_enricher_gets_its_own_row_for_the_same_node() {
    // Arrange: 같은 대상 노드를 보강하는 두 번째 보강자
    let mut f = fx();
    let (e2_pr, e2_vr) = ids(&f.db.conn, "com.example.anime", "anime");
    let e2 = Enricher {
        plugin_ref: e2_pr,
        provider_ref: e2_vr,
    };
    let k = f.key("A");

    // Act
    f.touch("A", priority::BULK, T0);
    let rev = f.with_tx(|tx| touch_node(tx, e2, k, priority::BULK, T0).unwrap());

    // Assert
    assert_eq!(rev, 1, "보강자마다 revision 이 따로다");
    assert_eq!(n(&f.db.conn, "SELECT COUNT(*) FROM plugin_enrich_tasks"), 2);
}

#[test]
fn t_penrich_db_01c_priority_keeps_the_urgent_value_while_pending_and_resets_once_finished() {
    // Arrange
    let mut f = fx();
    f.touch("A", priority::NODE_CHANGED, T0);

    // Act + Assert: 대기 중에는 더 급한(작은) 쪽
    f.touch("A", priority::RESET_LINK, T0 + 1);
    assert_eq!(f.row("A").3, priority::RESET_LINK);
    f.touch("A", priority::BULK, T0 + 2);
    assert_eq!(
        f.row("A").3,
        priority::RESET_LINK,
        "대기 중에는 덜 급한 값으로 올리지 않는다"
    );

    // Act: 처리를 끝낸 뒤의 touch 는 이번 값
    let id = f.task_id("A");
    f.with_tx(|tx| complete(tx, id, 3, true, T0 + 3).unwrap());
    assert_eq!(f.row("A").2, "done");
    f.touch("A", priority::BULK, T0 + 4);

    // Assert
    assert_eq!(f.row("A").3, priority::BULK);
}

#[test]
fn t_penrich_db_01d_invalid_key_path_is_rejected_and_a_touch_revives_a_failed_row() {
    // Arrange
    let mut f = fx();
    let k = f.key("");
    let sep = f.key("a\u{1f}b");
    let e = f.e;

    // Act + Assert: 빈 key·구분자 포함 key 는 CHECK 위반 (양성 대조군은 이 파일의 다른 시험)
    for bad in [k, sep] {
        let tx = f.db.conn.transaction().unwrap();
        assert!(touch_node(&tx, e, bad, priority::BULK, T0).is_err());
    }
    assert_eq!(n(&f.db.conn, "SELECT COUNT(*) FROM plugin_enrich_tasks"), 0);

    // Act: 실패한 행도 새 touch 가 되살린다 (시도 횟수·오류 초기화)
    f.touch("A", priority::BULK, T0);
    let id = f.task_id("A");
    f.with_tx(|tx| {
        retry_later(tx, id, T0).unwrap();
        fail(tx, id, "output_invalid", T0).unwrap()
    });
    assert_eq!(f.row("A").2, "failed");
    f.touch("A", priority::NODE_CHANGED, T0 + 1);

    // Assert
    let (target, _, status, prio, attempts, err, _) = f.row("A");
    assert_eq!(
        (target, status.as_str(), prio, attempts, err),
        (2, "pending", priority::NODE_CHANGED, 0, None)
    );
}

#[test]
fn t_penrich_db_02a_complete_never_regresses_and_stays_pending_when_touched_mid_run() {
    // Arrange: 작업을 가져와(rev 1) 호출 중에 touch 가 온다 (rev 2)
    let mut f = fx();
    f.touch("A", priority::BULK, T0);
    let task = fetch_pending(&f.db.conn, f.e.plugin_ref, 20)
        .unwrap()
        .remove(0);
    assert_eq!(task.target_revision, 1);
    f.touch("A", priority::NODE_CHANGED, T0 + 1);

    // Act: 옛 revision 으로 완료
    f.with_tx(|tx| complete(tx, task.task_id, task.target_revision, true, T0 + 2).unwrap());

    // Assert: done 은 1, target 2 > done 1 이라 pending 유지
    let (target, done, status, ..) = f.row("A");
    assert_eq!((target, done, status.as_str()), (2, 1, "pending"));

    // Act: 최신 revision 으로 완료한 뒤 옛 완료가 늦게 도착한다 (역전 시도)
    f.with_tx(|tx| complete(tx, task.task_id, 2, false, T0 + 3).unwrap());
    f.with_tx(|tx| complete(tx, task.task_id, 1, true, T0 + 4).unwrap());

    // Assert: done_revision 은 내려가지 않고 상태는 done 이다. seasons 는 마지막 결과
    let (target, done, status, _, _, _, seasons) = f.row("A");
    assert_eq!((target, done, status.as_str(), seasons), (2, 2, "done", 1));
    // 없는 작업의 완료는 false
    assert!(!f.with_tx(|tx| complete(tx, 9_999, 1, true, T0).unwrap()));
}

#[test]
fn t_penrich_db_02b_complete_records_seasons_and_close_done_gives_a_reason_only_when_closed() {
    // Arrange
    let mut f = fx();
    f.touch("A", priority::BULK, T0);
    f.touch("B", priority::BULK, T0);
    let (a, b) = (f.task_id("A"), f.task_id("B"));

    // Act
    f.with_tx(|tx| complete(tx, a, 1, false, T0 + 1).unwrap());
    f.with_tx(|tx| close_done(tx, b, 1, "node_gone", T0 + 1).unwrap());

    // Assert
    assert_eq!(f.row("A").6, 0, "seasons=false 가 기록된다");
    let (_, done, status, _, _, err, _) = f.row("B");
    assert_eq!(
        (done, status.as_str(), err.as_deref()),
        (1, "done", Some("node_gone"))
    );

    // Act: 호출 중 touch 가 오면 닫히지 않는다 — 사유도 남기지 않는다
    f.touch("B", priority::BULK, T0 + 2);
    f.touch("B", priority::BULK, T0 + 3);
    f.with_tx(|tx| close_done(tx, b, 2, "node_gone", T0 + 4).unwrap());
    let (target, done, status, _, _, err, _) = f.row("B");
    assert_eq!(
        (target, done, status.as_str(), err),
        (3, 2, "pending", None)
    );
}

#[test]
fn t_penrich_db_02c_retry_and_fail_keep_bookkeeping_and_clip_the_error_to_32_chars() {
    // Arrange
    let mut f = fx();
    f.touch("A", priority::BULK, T0);
    let id = f.task_id("A");

    // Act
    let first = f.with_tx(|tx| retry_later(tx, id, T0 + 1).unwrap());
    let second = f.with_tx(|tx| retry_later(tx, id, T0 + 2).unwrap());
    let missing = f.with_tx(|tx| retry_later(tx, 9_999, T0).unwrap());
    f.with_tx(|tx| fail(tx, id, &"x".repeat(80), T0 + 3).unwrap());

    // Assert
    assert_eq!((first, second, missing), (Some(1), Some(2), None));
    let (_, _, status, _, attempts, err, _) = f.row("A");
    assert_eq!((status.as_str(), attempts), ("failed", 2));
    assert_eq!(err.unwrap().chars().count(), 32);
    let c = counts(&f.db.conn, f.e.plugin_ref).unwrap();
    assert_eq!((c.pending, c.failed, c.total), (0, 1, 1));
}

#[test]
fn t_penrich_db_02d_fetch_pending_orders_by_priority_then_task_id_and_only_for_that_plugin() {
    // Arrange: 우선순위 섞어 5건 + 다른 보강자 1건 + 끝난 1건
    let mut f = fx();
    f.touch("slow1", 60, T0);
    f.touch("urgent", 10, T0);
    f.touch("slow2", 60, T0);
    f.touch("mid", 30, T0);
    f.touch("done", 10, T0);
    let done_id = f.task_id("done");
    f.with_tx(|tx| complete(tx, done_id, 1, true, T0).unwrap());
    let (e2_pr, e2_vr) = ids(&f.db.conn, "com.example.anime", "anime");
    let (e2, k) = (
        Enricher {
            plugin_ref: e2_pr,
            provider_ref: e2_vr,
        },
        f.key("other"),
    );
    f.with_tx(|tx| touch_node(tx, e2, k, 0, T0).unwrap());

    // Act
    let all: Vec<EnrichTask> = fetch_pending(&f.db.conn, f.e.plugin_ref, 20).unwrap();
    let two = fetch_pending(&f.db.conn, f.e.plugin_ref, 2).unwrap();

    // Assert
    let keys: Vec<&str> = all.iter().map(|t| t.key_path.as_str()).collect();
    assert_eq!(keys, ["urgent", "mid", "slow1", "slow2"]);
    assert_eq!(two.len(), 2);
    assert_eq!(all[0].provider_ref, f.e.provider_ref);
    assert_eq!((all[0].node_plugin_ref, all[0].node_provider_ref), f.node);
    assert!(all[0].seasons);
    assert!(fetch_pending(&f.db.conn, 9_999, 20).unwrap().is_empty());
}

#[test]
fn t_penrich_db_02e_touch_all_batches_by_task_id_and_only_force_revives_failed() {
    // Arrange: pending 1 + done 1 + failed 1
    let mut f = fx();
    for k in ["A", "B", "C"] {
        f.touch(k, priority::NODE_CHANGED, T0);
    }
    let (b, c) = (f.task_id("B"), f.task_id("C"));
    f.with_tx(|tx| complete(tx, b, 1, true, T0).unwrap());
    f.with_tx(|tx| fail(tx, c, "output_invalid", T0).unwrap());

    // Act: 배치 크기 2 로 끝까지 (failed 제외)
    let e_pr = f.e.plugin_ref;
    let (mut after, mut touched, mut pages) = (0, 0, 0);
    loop {
        let page = f.with_tx(|tx| {
            touch_all_batch(tx, e_pr, after, 2, priority::BULK, T0 + 1, false).unwrap()
        });
        let Some(last) = page.last else { break };
        (after, touched, pages) = (last, touched + page.touched, pages + 1);
    }

    // Assert: 3행을 2+1 로 훑고 failed 는 건드리지 않는다. 끝난 행은 pending 으로 되돌아가 revision 이 오른다
    assert_eq!((touched, pages), (2, 2));
    assert_eq!(f.row("A").0, 2);
    assert_eq!((f.row("B").0, f.row("B").2), (2, "pending".to_owned()));
    assert_eq!((f.row("C").0, f.row("C").2), (1, "failed".to_owned()));
    // 대기 중이던 A 는 더 급한 값(30)을 유지한다
    assert_eq!(f.row("A").3, priority::NODE_CHANGED);

    // Act: force
    let page =
        f.with_tx(|tx| touch_all_batch(tx, e_pr, 0, 100, priority::BULK, T0 + 2, true).unwrap());

    // Assert: failed 도 pending, 시도 횟수·오류 초기화
    assert_eq!(page.touched, 3);
    let (target, _, status, _, attempts, err, _) = f.row("C");
    assert_eq!(
        (target, status.as_str(), attempts, err),
        (2, "pending", 0, None)
    );
    // 다른 플러그인의 행은 건드리지 않는다
    assert_eq!(
        f.with_tx(|tx| touch_all_batch(tx, 9_999, 0, 100, 60, T0, true).unwrap()),
        mam_db::enrich_tasks::TouchPage::default()
    );
}

#[test]
fn t_penrich_db_02f_seed_pages_depth1_keys_by_keyset_and_never_bumps_existing_rows() {
    // Arrange: 1단 노드 5개(+ 시즌 노드 2개 — 걸러져야 한다), 이미 한 건은 작업이 있다
    let mut f = fx();
    let (pr, vr) = f.node;
    let mut roots = Vec::new();
    for k in ["a", "b", "c", "d", "e"] {
        roots.push(node(&f.db.conn, pr, vr, k, None));
    }
    node(&f.db.conn, pr, vr, "a\u{1f}s1", Some(roots[0]));
    node(&f.db.conn, pr, vr, "c\u{1f}s1", Some(roots[2]));
    f.touch("b", priority::NODE_CHANGED, T0);
    f.touch("b", priority::NODE_CHANGED, T0);
    let id = f.task_id("b");
    f.with_tx(|tx| complete(tx, id, 2, true, T0).unwrap());

    // Act: 키셋 페이지 2 + 시드
    let (mut after, mut keys) = (String::new(), Vec::new());
    loop {
        let page = seed_keys_page(&f.db.conn, pr, vr, &after, 2).unwrap();
        let Some(last) = page.last().cloned() else {
            break;
        };
        keys.extend(page);
        after = last;
    }
    let e = f.e;
    let inserted =
        f.with_tx(|tx| seed_insert(tx, e, pr, vr, &keys, priority::BULK, T0 + 1).unwrap());
    let again = f.with_tx(|tx| seed_insert(tx, e, pr, vr, &keys, priority::BULK, T0 + 2).unwrap());

    // Assert: 1단만 정렬되어 나오고, 있는 행은 그대로 (revision 2·done 상태), 두 번째 시드는 0행
    assert_eq!(keys, ["a", "b", "c", "d", "e"]);
    assert_eq!((inserted, again), (4, 0));
    let (target, done, status, prio, ..) = f.row("b");
    assert_eq!(
        (target, done, status.as_str(), prio),
        (2, 2, "done", priority::NODE_CHANGED)
    );
    assert_eq!(f.row("a").2, "pending");
}

#[test]
fn t_penrich_db_02g_fetch_pending_for_provider_filters_by_provider_and_keeps_the_order() {
    // Arrange: 같은 보강 플러그인의 provider 둘 — 앞쪽(우선순위 0)이 디스패치할 수 없는 provider 의 작업이다
    let mut f = fx();
    let second =
        mam_db::plugin_registry::ensure_provider(&f.db.conn, f.e.plugin_ref, "other").unwrap();
    let (other, k) = (
        Enricher {
            plugin_ref: f.e.plugin_ref,
            provider_ref: second,
        },
        f.key("blocked"),
    );
    f.with_tx(|tx| touch_node(tx, other, k, 0, T0).unwrap());
    f.touch("b", 60, T0);
    f.touch("a", 30, T0);

    // Act
    let all = fetch_pending(&f.db.conn, f.e.plugin_ref, 1).unwrap();
    let mine = mam_db::enrich_tasks::fetch_pending_for_provider(
        &f.db.conn,
        f.e.plugin_ref,
        f.e.provider_ref,
        20,
    )
    .unwrap();

    // Assert: 플러그인 단위는 막힌 작업이 맨 앞, provider 단위는 자기 작업만 우선순위·task_id 순
    assert_eq!(all[0].key_path, "blocked");
    assert_eq!(
        mine.iter().map(|t| t.key_path.as_str()).collect::<Vec<_>>(),
        ["a", "b"]
    );
    assert!(
        mam_db::enrich_tasks::fetch_pending_for_provider(&f.db.conn, f.e.plugin_ref, 9_999, 20)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn t_penrich_db_02h_node_of_returns_the_depth1_node_title_and_hides_deeper_or_other_nodes() {
    // Arrange: 1단 노드 + 같은 key 접두의 2단 노드, 다른 구성의 같은 key
    let f = fx();
    let (pr, vr) = f.node;
    let root = node(&f.db.conn, pr, vr, "show", None);
    node(&f.db.conn, pr, vr, "show\u{1f}s1", Some(root));
    let (opr, ovr) = ids(&f.db.conn, "com.example.other", "series");
    node(&f.db.conn, opr, ovr, "elsewhere", None);

    // Act + Assert
    let got = mam_db::enrich_tasks::node_of(&f.db.conn, f.key("show")).unwrap();
    assert_eq!(got, Some((root, "t".to_owned())));
    assert!(
        mam_db::enrich_tasks::node_of(&f.db.conn, f.key("show\u{1f}s1"))
            .unwrap()
            .is_none(),
        "depth 2 is not a depth-1 node"
    );
    assert!(
        mam_db::enrich_tasks::node_of(&f.db.conn, f.key("elsewhere"))
            .unwrap()
            .is_none(),
        "another structure's node"
    );
    assert!(
        mam_db::enrich_tasks::node_of(&f.db.conn, f.key("missing"))
            .unwrap()
            .is_none()
    );
}
