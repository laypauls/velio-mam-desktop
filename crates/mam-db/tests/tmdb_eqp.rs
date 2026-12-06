//! TMDB 질의 계획 계약 (T-tmdb-db-10) — EXPLAIN QUERY PLAN.
//!
//! 분류: Performance 계약 (100만 건 실측은 별도). `SCAN`(표 전체 훑기)·`USE TEMP B-TREE`(정렬 단계)가 나오면 실패다.
//! 위치 인자 `?N` 에 정수 1 을 묶어 계획만 본다 — 실제 SQLite 에 마이그레이션을 적용한다.

use crate::common::migrated_db;
use crate::tmdb_support::plan;
use mam_db::tmdb::{DELETE_SQLS, DELETE_TMDB_IMAGES_SQL, HAS_SQLS, REVOKE_LINKS_SQL};
use mam_db::tmdb::{cache, links, refs, requests, waiters};

/// 표 전체 훑기·임시 정렬이 없다 (`json_each` 같은 표 반환 함수 훑기는 제외 — 입력 목록 자체다)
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
fn t_tmdb_db_10_every_tmdb_query_uses_an_index_and_needs_no_sort() {
    // Arrange
    let db = migrated_db();
    let c = &db.conn;

    // Act + Assert: 질의별 기대 인덱스 (§2.1)
    let expect: [(&str, &str, &[&str]); 32] = [
        ("cache_get", cache::GET_SQL, &["USING PRIMARY KEY"]),
        ("cache_put", cache::PUT_SQL, &[]),
        (
            "cache_set_poster",
            cache::SET_POSTER_SQL,
            &["USING PRIMARY KEY"],
        ),
        (
            "cache_expired",
            cache::EXPIRED_SQL,
            &["idx_tmdb_cache_expiry"],
        ),
        ("cache_delete", cache::DELETE_SQL, &["USING PRIMARY KEY"]),
        (
            "poster_refcount",
            cache::POSTER_REFCOUNT_SQL,
            &["COVERING INDEX idx_tmdb_cache_poster"],
        ),
        ("link_get", links::GET_SQL, &["USING PRIMARY KEY"]),
        ("link_upsert_auto", links::UPSERT_AUTO_SQL, &[]),
        ("link_set_user", links::SET_USER_SQL, &[]),
        (
            "link_clear_auto",
            links::CLEAR_AUTO_SQL,
            &["USING PRIMARY KEY"],
        ),
        (
            "link_reset_user",
            links::RESET_USER_SQL,
            &["USING PRIMARY KEY"],
        ),
        (
            "node_links_for",
            links::NODE_LINKS_SQL,
            &["INTEGER PRIMARY KEY", "SEARCH l USING PRIMARY KEY"],
        ),
        (
            "depth1_links",
            links::DEPTH1_LINKS_SQL,
            &["uq_pstruct_nodes_path"],
        ),
        (
            "linked_page",
            links::LINKED_PAGE_SQL,
            &["USING PRIMARY KEY"],
        ),
        ("season_get", refs::SEASON_GET_SQL, &["USING PRIMARY KEY"]),
        ("season_page", refs::SEASON_PAGE_SQL, &["USING PRIMARY KEY"]),
        ("episode_get", refs::EPISODE_GET_SQL, &["USING PRIMARY KEY"]),
        ("request_get", requests::GET_SQL, &["USING PRIMARY KEY"]),
        (
            "due_requests",
            requests::DUE_SQL,
            &["idx_tmdb_requests_due"],
        ),
        (
            "deferred_batch",
            requests::DEFERRED_SQL,
            &["idx_tmdb_requests_due"],
        ),
        ("claim_due", requests::CLAIM_SQL, &["idx_tmdb_requests_due"]),
        ("request_retry", requests::RETRY_SQL, &["USING PRIMARY KEY"]),
        (
            "expire_deferred",
            requests::EXPIRE_DEFERRED_SQL,
            &["idx_tmdb_requests_due"],
        ),
        (
            "request_counts",
            requests::COUNTS_SQL,
            &["USING PRIMARY KEY"],
        ),
        (
            "request_scope_count",
            requests::SCOPE_COUNT_SQL,
            &["USING PRIMARY KEY"],
        ),
        ("waiters_of", waiters::OF_SQL, &["USING PRIMARY KEY"]),
        (
            "waiters_ready_boot",
            waiters::READY_BOOT_SQL,
            &["idx_tmdb_waiters_created", "SEARCH c USING PRIMARY KEY"],
        ),
        (
            "waiter_delete_one",
            waiters::DELETE_ONE_SQL,
            &["USING PRIMARY KEY"],
        ),
        (
            "waiter_delete_key",
            waiters::DELETE_KEY_SQL,
            &["USING PRIMARY KEY"],
        ),
        ("revoke_links", REVOKE_LINKS_SQL, &["USING PRIMARY KEY"]),
        (
            "delete_tmdb_images",
            DELETE_TMDB_IMAGES_SQL,
            &["plugin_images"],
        ),
        (
            "retry_failed",
            requests::RETRY_FAILED_SQL,
            &["USING PRIMARY KEY (plugin_ref=?)"],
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
    // 삭제 배치·존재 확인은 모두 PK 접두 (SCAN 금지)
    for (i, sql) in DELETE_SQLS.iter().enumerate() {
        assert_indexed(c, &format!("delete_batch[{i}]"), sql);
    }
    for (i, sql) in HAS_SQLS.iter().enumerate() {
        let joined = assert_indexed(c, &format!("has[{i}]"), sql);
        assert!(joined.contains("SEARCH"), "has[{i}]: {joined}");
    }
}
