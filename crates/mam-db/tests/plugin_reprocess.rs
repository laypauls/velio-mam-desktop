//! 패키지 변경 뒤 재처리(`mam_db::plugin_reprocess`)와 강제 전체 실행(`run_all_batch_with`) 질의 계약 (T-preproc-db-*).
//!
//! 분류: Happy(배치 진행·완료) / Boundary(배치 경계·이어하기) / Business rule(since 보호·비활성·다른 플러그인 제외·실패 초기화) /
//! Performance 계약(EXPLAIN QUERY PLAN — 고유 인덱스 키셋, 전체 훑기 없음) / Validation(손상 표지).

use crate::common;

use common::{insert_asset, migrated_db, seed_task_done};
use mam_db::plugin_reprocess::{self, MARK_SQL, PAGE_SQL, start_raw, step};
use mam_db::plugin_settings::{self, REPROCESS};
use mam_db::plugin_tasks::{RUN_ALL_SQL, run_all_batch, run_all_batch_with};
use rusqlite::{Connection, params};

const P: &str = "com.example.rp";
const OTHER: &str = "com.example.other";
const NOW: i64 = 10_000;
const IMG: (&str, &[&str]) = ("meta.run", &["image"]);

fn with_tx<T>(conn: &mut Connection, f: impl FnOnce(&rusqlite::Transaction<'_>) -> T) -> T {
    let tx = conn.transaction().unwrap();
    let out = f(&tx);
    tx.commit().unwrap();
    out
}

fn put_marker(conn: &Connection, plugin: &str, since: i64) {
    plugin_settings::put(conn, REPROCESS, plugin, &start_raw(since)).unwrap();
}

fn statuses(conn: &Connection, plugin: &str) -> Vec<(i64, String)> {
    let mut st = conn
        .prepare("SELECT asset_id, status FROM plugin_tasks JOIN plugins USING (plugin_ref) WHERE plugin_id = ?1 ORDER BY asset_id")
        .unwrap();
    st.query_map([plugin], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn plan(conn: &Connection, sql: &str) -> String {
    let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
    let binds = (1..=9)
        .rev()
        .find(|n| sql.contains(&format!("?{n}")))
        .unwrap_or(0);
    stmt.query_map(
        rusqlite::params_from_iter(std::iter::repeat_n(1i64, binds)),
        |r| r.get::<_, String>(3),
    )
    .unwrap()
    .map(|r| r.unwrap())
    .collect::<Vec<_>>()
    .join(" | ")
}

#[test]
fn t_preproc_db_01_queries_use_the_unique_task_index_keyset_without_scanning_tasks() {
    // Arrange
    let db = migrated_db();

    // Act
    let page = plan(&db.conn, PAGE_SQL);
    let mark = plan(&db.conn, MARK_SQL);
    let forced = plan(&db.conn, RUN_ALL_SQL);

    // Assert: plugin_tasks 는 고유 인덱스 SEARCH, 어떤 질의도 plugin_tasks·media_assets 를 통째로 훑지 않는다
    assert!(page.contains("uq_plugin_tasks_key"), "{page}");
    assert!(mark.contains("uq_plugin_tasks_key"), "{mark}");
    for (name, p) in [("page", &page), ("mark", &mark), ("run-all", &forced)] {
        assert!(!p.contains("SCAN plugin_tasks"), "{name}: {p}");
        assert!(!p.contains("SCAN media_assets"), "{name}: {p}");
    }
}

#[test]
fn t_preproc_db_02_step_walks_batches_by_position_touches_each_row_once_and_clears_the_marker() {
    // Arrange: 10건 done(갱신 시각 0) + 다른 플러그인 3건 + 비활성 1건
    let mut db = migrated_db();
    let ids: Vec<i64> = (0..10).map(|_| insert_asset(&db.conn)).collect();
    ids.iter()
        .for_each(|a| seed_task_done(&db.conn, P, "meta.run", *a, 1, 1, "done"));
    let others: Vec<i64> = (0..3).map(|_| insert_asset(&db.conn)).collect();
    others
        .iter()
        .for_each(|a| seed_task_done(&db.conn, OTHER, "meta.run", *a, 1, 1, "done"));
    db.conn
        .execute(
            "UPDATE media_assets SET status = 'deleted' WHERE asset_id = ?1",
            [ids[4]],
        )
        .unwrap();
    put_marker(&db.conn, P, 5_000);

    // Act: 4행씩
    let mut seen = Vec::new();
    let mut done_flags = Vec::new();
    loop {
        let s = with_tx(&mut db.conn, |tx| step(tx, P, 4, NOW).unwrap()).expect("marker present");
        seen.extend(s.assets.clone());
        done_flags.push((s.scanned, s.marked, s.done));
        if s.done {
            break;
        }
    }

    // Assert: 4+4+2 행을 훑고(마지막이 짧아 끝), 비활성 1건·다른 플러그인은 제외, 표지 삭제
    assert_eq!(done_flags, vec![(4, 4, false), (4, 3, false), (2, 2, true)]);
    let expected: Vec<i64> = ids.iter().copied().filter(|a| *a != ids[4]).collect();
    assert_eq!(seen, expected);
    assert_eq!(plugin_settings::get(&db.conn, REPROCESS, P).unwrap(), None);
    assert!(
        statuses(&db.conn, OTHER).iter().all(|(_, s)| s == "done"),
        "another plugin is untouched"
    );
    assert_eq!(
        statuses(&db.conn, P)
            .iter()
            .filter(|(_, s)| s == "pending")
            .count(),
        9
    );
    // 표지가 없으면 할 일 없음
    assert_eq!(
        with_tx(&mut db.conn, |tx| step(tx, P, 4, NOW).unwrap()),
        None
    );
}

#[test]
fn t_preproc_db_03_since_guard_failed_rows_reset_and_pending_rows_untouched() {
    // Arrange: since = 5,000. 0 = 옛 done, 1 = 표지 뒤 새 결과(done, 6,000), 2 = 실패(시도 3), 3 = 이미 대기
    let mut db = migrated_db();
    let a: Vec<i64> = (0..4).map(|_| insert_asset(&db.conn)).collect();
    seed_task_done(&db.conn, P, "meta.run", a[0], 1, 1, "done");
    seed_task_done(&db.conn, P, "meta.run", a[1], 1, 1, "done");
    seed_task_done(&db.conn, P, "meta.run", a[2], 1, 0, "failed");
    seed_task_done(&db.conn, P, "meta.run", a[3], 2, 1, "pending");
    db.conn
        .execute(
            "UPDATE plugin_tasks SET updated_at = 6000 WHERE asset_id = ?1",
            [a[1]],
        )
        .unwrap();
    db.conn
        .execute(
            "UPDATE plugin_tasks SET attempts = 3, last_error = 'script_error' WHERE asset_id = ?1",
            [a[2]],
        )
        .unwrap();
    put_marker(&db.conn, P, 5_000);

    // Act
    let s = with_tx(&mut db.conn, |tx| step(tx, P, 100, NOW).unwrap()).unwrap();

    // Assert
    assert_eq!(s.assets, vec![a[0], a[2]]);
    let row = |id: i64| -> (String, i64, Option<String>, i64) {
        db.conn
            .query_row(
                "SELECT status, attempts, last_error, updated_at FROM plugin_tasks WHERE asset_id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap()
    };
    assert_eq!(row(a[0]), ("pending".to_owned(), 0, None, NOW));
    assert_eq!(row(a[1]), ("done".to_owned(), 0, None, 6_000));
    assert_eq!(
        row(a[2]),
        ("pending".to_owned(), 0, None, NOW),
        "failed -> pending with attempts and error reset"
    );
    assert_eq!(row(a[3]).0, "pending");
}

#[test]
fn t_preproc_db_04_corrupt_marker_and_unknown_plugin_are_removed() {
    // Arrange
    let mut db = migrated_db();
    plugin_settings::put(&db.conn, REPROCESS, P, "{nope").unwrap();
    put_marker(&db.conn, "com.example.unknown", 1);

    // Act
    let corrupt = with_tx(&mut db.conn, |tx| step(tx, P, 10, NOW).unwrap());
    let unknown = with_tx(&mut db.conn, |tx| {
        step(tx, "com.example.unknown", 10, NOW).unwrap()
    });

    // Assert: 둘 다 할 일 없음으로 끝나고 표지가 지워진다
    assert_eq!((corrupt, unknown), (None, None));
    assert!(
        plugin_reprocess::pending_plugins(&db.conn)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn t_preproc_db_05_forced_run_all_requeues_finished_rows_but_only_active_in_scope_assets() {
    // Arrange: 활성 3건(done 2 + failed 1), 삭제 1건 — 첫 실행으로 행을 만든 뒤 모두 끝난 상태로 만든다
    let mut db = migrated_db();
    let a: Vec<i64> = (0..4).map(|_| insert_asset(&db.conn)).collect();
    with_tx(&mut db.conn, |tx| {
        run_all_batch(tx, P, &[IMG], 0, 100, NOW).unwrap()
    });
    db.conn
        .execute(
            "UPDATE plugin_tasks SET status = 'done', done_revision = target_revision",
            [],
        )
        .unwrap();
    db.conn
        .execute(
            "UPDATE plugin_tasks SET status = 'failed', attempts = 3, last_error = 'x' WHERE asset_id = ?1",
            [a[2]],
        )
        .unwrap();
    db.conn
        .execute(
            "UPDATE media_assets SET status = 'deleted' WHERE asset_id = ?1",
            [a[3]],
        )
        .unwrap();

    // Act 1: 비강제는 끝난 행을 건드리지 않는다 (기존 계약)
    let soft = with_tx(&mut db.conn, |tx| {
        run_all_batch_with(tx, P, &[IMG], 0, 100, NOW, false).unwrap()
    });
    assert!(soft.pending.is_empty());

    // Act 2: 강제
    let forced = with_tx(&mut db.conn, |tx| {
        run_all_batch_with(tx, P, &[IMG], 0, 100, NOW, true).unwrap()
    });

    // Assert: 활성 3건이 모두 pending, 실패 행은 초기화, 삭제된 자산은 그대로
    assert_eq!(forced.pending, vec![a[0], a[1], a[2]]);
    let (attempts, err): (i64, Option<String>) = db
        .conn
        .query_row(
            "SELECT attempts, last_error FROM plugin_tasks WHERE asset_id = ?1",
            [a[2]],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((attempts, err), (0, None));
    assert_eq!(
        statuses(&db.conn, P)
            .into_iter()
            .map(|(_, s)| s)
            .collect::<Vec<_>>(),
        vec!["pending", "pending", "pending", "done"]
    );
    // 강제 재실행은 새 행을 늘리지 않는다 (멱등)
    let rows: i64 = db
        .conn
        .query_row("SELECT COUNT(*) FROM plugin_tasks", params![], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 4);
}
