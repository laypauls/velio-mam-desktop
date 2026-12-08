//! 보강 작업·노드 대기자·작성자 연결 질의 계획 계약 (T-penrich-eqp-01) — EXPLAIN QUERY PLAN.
//!
//! 분류: Performance 계약 (100만 건 실측은 별도). 명세 §4.2 의 모든 질의가 `SCAN`(표 전체 훑기)·`USE TEMP B-TREE`(정렬 단계) 없이
//! 기대한 인덱스를 쓴다. 위치 인자 `?N` 에 정수 1 을 묶어 계획만 본다 — 실제 SQLite 에 마이그레이션을 적용한다.

use crate::common::migrated_db;
use crate::tmdb_support::plan;
use mam_db::enrich_tasks as et;
use mam_db::tmdb::links::UPSERT_ENRICH_SQL;
use mam_db::tmdb::node_waiters as nw;
use mam_db::tmdb::{DELETE_SQLS, HAS_SQLS, REVOKE_LINKS_SQL, REVOKE_WRITER_LINKS_SQL};

/// 표 전체 훑기·임시 정렬이 없다 (`json_each` 같은 표 반환 함수 훑기는 제외). 계획 한 줄 요약을 돌려준다
fn assert_indexed(conn: &rusqlite::Connection, name: &str, sql: &str) -> String {
    let details = plan(conn, sql);
    let joined = details.join(" | ");
    for d in &details {
        assert!(
            !d.starts_with("SCAN") || d.contains("json_each"),
            "{name}: full scan: {joined}"
        );
        assert!(
            !d.contains("USE TEMP B-TREE"),
            "{name}: temp b-tree: {joined}"
        );
    }
    joined
}

#[test]
fn t_penrich_eqp_01_every_enrich_query_uses_an_index_and_needs_no_sort() {
    // Arrange
    let db = migrated_db();
    let c = &db.conn;

    // Act + Assert: (이름, SQL, 계획에 있어야 하는 조각들)
    let expect: [(&str, &str, &[&str]); 30] = [
        ("touch_node", et::TOUCH_SQL, &[]),
        (
            "touch_all_page",
            et::TOUCH_ALL_PAGE_SQL,
            &["INTEGER PRIMARY KEY"],
        ),
        ("touch_all", et::TOUCH_ALL_SQL, &["INTEGER PRIMARY KEY"]),
        ("seed_keys", et::SEED_KEYS_SQL, &["uq_pstruct_nodes_path"]),
        ("seed_insert", et::SEED_INSERT_SQL, &[]),
        (
            "fetch_pending",
            et::FETCH_PENDING_SQL,
            &["idx_penrich_pending (plugin_ref=?)"],
        ),
        (
            "fetch_pending_provider",
            et::FETCH_PENDING_PROVIDER_SQL,
            &["idx_penrich_pending (plugin_ref=?)"],
        ),
        ("node_of", et::NODE_SQL, &["uq_pstruct_nodes_path"]),
        ("complete", et::COMPLETE_SQL, &["INTEGER PRIMARY KEY"]),
        ("close_done", et::CLOSE_DONE_SQL, &["INTEGER PRIMARY KEY"]),
        ("retry_later", et::RETRY_LATER_SQL, &["INTEGER PRIMARY KEY"]),
        ("fail", et::FAIL_SQL, &["INTEGER PRIMARY KEY"]),
        (
            "delete_by_plugin",
            et::DELETE_BY_PLUGIN_SQL,
            &["idx_penrich_plugin"],
        ),
        (
            "delete_by_node_plugin",
            et::DELETE_BY_NODE_PLUGIN_SQL,
            &["uq_penrich_node"],
        ),
        (
            "has_by_plugin",
            et::HAS_BY_PLUGIN_SQL,
            &["idx_penrich_plugin"],
        ),
        (
            "has_by_node_plugin",
            et::HAS_BY_NODE_PLUGIN_SQL,
            &["uq_penrich_node"],
        ),
        (
            "housekeeping_page",
            et::HOUSEKEEPING_PAGE_SQL,
            &["INTEGER PRIMARY KEY"],
        ),
        (
            "housekeeping_delete",
            et::HOUSEKEEPING_DELETE_SQL,
            &["INTEGER PRIMARY KEY", "uq_pstruct_nodes_path"],
        ),
        (
            "pending_count",
            et::PENDING_COUNT_SQL,
            &["idx_penrich_pending"],
        ),
        (
            "failed_count",
            et::FAILED_COUNT_SQL,
            &["idx_penrich_failed"],
        ),
        ("total_count", et::TOTAL_COUNT_SQL, &["idx_penrich_plugin"]),
        ("node_waiter_insert", nw::INSERT_SQL, &[]),
        (
            "node_waiters_take",
            nw::TAKE_SQL,
            &["USING PRIMARY KEY (plugin_ref=? AND request_key=?)"],
        ),
        (
            "node_waiters_delete_key",
            nw::DELETE_KEY_SQL,
            &["USING PRIMARY KEY"],
        ),
        (
            "node_waiters_delete_older",
            nw::DELETE_OLDER_SQL,
            &["idx_tmdb_node_waiters_created"],
        ),
        (
            "node_waiters_sample_nodes",
            nw::SAMPLE_NODES_SQL,
            &[
                "USING PRIMARY KEY (plugin_ref=? AND request_key=?)",
                "INTEGER PRIMARY KEY",
            ],
        ),
        ("link_upsert_enrichment", UPSERT_ENRICH_SQL, &[]),
        (
            "revoke_writer_links",
            REVOKE_WRITER_LINKS_SQL,
            &["idx_tmdb_links_writer"],
        ),
        (
            "revoke_links_legacy",
            REVOKE_LINKS_SQL,
            &["USING PRIMARY KEY"],
        ),
        (
            "link_upsert_auto",
            mam_db::tmdb::links::UPSERT_AUTO_SQL,
            &[],
        ),
    ];
    for (name, sql, needles) in expect {
        let joined = assert_indexed(c, name, sql);
        for needle in needles {
            assert!(
                joined.contains(needle),
                "{name}: expected `{needle}` in: {joined}"
            );
        }
    }
    // 삭제 배치·존재 확인에 추가된 node_waiters 항목도 PK 접두 (SCAN 금지) — 일곱 표 전부
    assert_eq!((DELETE_SQLS.len(), HAS_SQLS.len()), (7, 7));
    for (i, sql) in DELETE_SQLS.iter().enumerate() {
        assert_indexed(c, &format!("delete_batch[{i}]"), sql);
    }
    for (i, sql) in HAS_SQLS.iter().enumerate() {
        let joined = assert_indexed(c, &format!("has[{i}]"), sql);
        assert!(joined.contains("SEARCH"), "has[{i}]: {joined}");
    }
}
