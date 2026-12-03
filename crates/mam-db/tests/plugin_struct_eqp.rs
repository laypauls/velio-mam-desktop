//! 구성 표의 쓰기·정리·FK 자식 검사 인덱스 계약 (T-pstruct-08) — EXPLAIN QUERY PLAN.
//!
//! 분류: Performance 계약 (100만 건 실측은 별도) / Validation (FK 자식 열마다 인덱스). 실제 SQLite 에 마이그레이션을 적용해 쓴다.
//! 표 전체 훑기(`SCAN plugin_struct_*`)가 나오면 실패다.

use crate::common::migrated_db;

use mam_db::plugin_data::{
    DELETE_STRUCT_SQLS, HAS_STRUCT_GENS_SQL, HAS_STRUCT_MEMBERS_SQL, HAS_STRUCT_OVERRIDES_SQL,
    HAS_STRUCT_SQL,
};
use mam_db::plugin_struct::nodes::{
    EMPTY_LEAVES_SQL, NODE_DELETE_SQL, NODE_PARENT_SQL, NODE_REFERENCED_SQL,
};
use mam_db::plugin_struct::requeue::{LAST_DIR_SQL, SIBLING_CHANGES_SQL, SIBLING_REQUEUE_SQL};
use rusqlite::Connection;
use std::collections::BTreeSet;

fn plan(conn: &Connection, sql: &str) -> Vec<String> {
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
    .map(Result::unwrap)
    .collect()
}

/// 구성 표(`plugin_struct_*`) 와 `plugin_tasks`·`file_locations`·`search_outbox` 의 전체 SCAN 이 없다
fn assert_no_table_scan(conn: &Connection, sql: &str) -> String {
    let details = plan(conn, sql);
    let joined = details.join(" | ");
    let scanned = |d: &String| {
        d.starts_with("SCAN")
            && [
                "plugin_struct_",
                "plugin_tasks",
                "file_locations",
                "search_outbox",
            ]
            .iter()
            .any(|t| d.contains(t))
    };
    assert!(
        !details.iter().any(scanned),
        "full scan in `{sql}`: {joined}"
    );
    joined
}

#[test]
fn t_pstruct_08_write_prune_and_cleanup_queries_never_scan_the_struct_tables() {
    // Arrange
    let db = migrated_db();
    let c = &db.conn;
    let sqls: Vec<&str> = [
        NODE_REFERENCED_SQL,
        NODE_PARENT_SQL,
        NODE_DELETE_SQL,
        EMPTY_LEAVES_SQL,
        HAS_STRUCT_SQL,
        HAS_STRUCT_MEMBERS_SQL,
        HAS_STRUCT_OVERRIDES_SQL,
        HAS_STRUCT_GENS_SQL,
        SIBLING_REQUEUE_SQL,
        LAST_DIR_SQL,
        "SELECT node_id FROM plugin_struct_members WHERE plugin_ref=?1 AND provider_ref=?2 AND asset_id=?3",
        "SELECT node_id FROM plugin_struct_nodes WHERE plugin_ref=?1 AND provider_ref=?2 AND key_path=?3",
        "SELECT count(*) FROM plugin_struct_nodes WHERE plugin_ref=?1 AND provider_ref=?2",
        "SELECT node_id FROM plugin_struct_nodes WHERE parent_id=?1",
        "SELECT to_node_id, origin_from FROM plugin_struct_remaps WHERE from_node_id=?1",
        "DELETE FROM plugin_struct_remaps WHERE origin_from=?1 RETURNING to_node_id, orig_to",
        "SELECT from_node_id, orig_to, to_node_id FROM plugin_struct_remaps WHERE plugin_ref=?1 AND provider_ref=?2",
        "DELETE FROM plugin_struct_overrides WHERE plugin_ref=?1 AND provider_ref=?2 AND asset_id=?3 RETURNING node_id",
    ]
    .into();

    // Act / Assert
    for sql in sqls {
        assert_no_table_scan(c, sql);
    }
    // 삭제 배치 5문장 (배치 삭제 계약 — 노드 삭제는 임시 정렬 허용)
    for sql in DELETE_STRUCT_SQLS {
        assert_no_table_scan(c, sql);
    }
    let remaps = plan(c, NODE_REFERENCED_SQL).join(" | ");
    for expected in [
        "idx_pstruct_members_node",
        "idx_pstruct_overrides_node",
        "idx_pstruct_remaps_to",
        "idx_pstruct_remaps_origin",
        "idx_pstruct_remaps_orig_to",
        "idx_pstruct_nodes_parent",
    ] {
        assert!(remaps.contains(expected), "{expected} not used: {remaps}");
    }
    let leaves = plan(c, EMPTY_LEAVES_SQL).join(" | ");
    assert!(leaves.contains("uq_pstruct_nodes_path"), "{leaves}");
}

#[test]
fn t_pstruct_08b_sibling_changes_uses_the_outbox_range_and_primary_keys() {
    // Arrange / Act
    let db = migrated_db();
    let joined = assert_no_table_scan(&db.conn, SIBLING_CHANGES_SQL);

    // Assert
    assert!(joined.contains("PRIMARY KEY"), "{joined}");
    assert!(
        joined.contains("uq_file_locations_active_asset"),
        "{joined}"
    );
}

/// 구성 표의 모든 FK 열 조합에 선두 열이 같은 인덱스(또는 PK)가 있다 — 부모 행 삭제·갱신 때 자식 검사가 전체 훑기가 되지 않는다
#[test]
fn t_pstruct_08c_every_struct_foreign_key_has_a_covering_child_index() {
    // Arrange
    let db = migrated_db();
    let c = &db.conn;
    let tables = [
        "plugin_struct_nodes",
        "plugin_struct_members",
        "plugin_struct_overrides",
        "plugin_struct_remaps",
        "plugin_struct_gens",
    ];

    for table in tables {
        // 인덱스 목록: PK(rowid 별칭 포함) + 일반 인덱스의 열 순서
        let mut indexes: Vec<Vec<String>> = Vec::new();
        let pk: Vec<(i64, String)> = {
            let mut s = c
                .prepare("SELECT pk, name FROM pragma_table_info(?1) WHERE pk > 0 ORDER BY pk")
                .unwrap();
            s.query_map([table], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        indexes.push(pk.into_iter().map(|(_, n)| n).collect());
        let index_names: Vec<String> = {
            let mut s = c.prepare("SELECT name FROM pragma_index_list(?1)").unwrap();
            s.query_map([table], |r| r.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        for name in index_names {
            let mut s = c
                .prepare("SELECT name FROM pragma_index_info(?1) ORDER BY seqno")
                .unwrap();
            indexes.push(
                s.query_map([&name], |r| r.get(0))
                    .unwrap()
                    .map(Result::unwrap)
                    .collect(),
            );
        }

        // FK: id 별 `from` 열 집합
        let fks: Vec<(i64, String)> = {
            let mut s = c
                .prepare("SELECT id, \"from\" FROM pragma_foreign_key_list(?1) ORDER BY id, seq")
                .unwrap();
            s.query_map([table], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        let ids: BTreeSet<i64> = fks.iter().map(|(i, _)| *i).collect();
        assert!(!ids.is_empty(), "{table} 에 FK 가 있다");
        for id in ids {
            let cols: BTreeSet<String> = fks
                .iter()
                .filter(|(i, _)| *i == id)
                .map(|(_, f)| f.clone())
                .collect();
            let covered = indexes.iter().any(|ix| {
                ix.len() >= cols.len()
                    && ix[..cols.len()].iter().cloned().collect::<BTreeSet<_>>() == cols
            });
            assert!(
                covered,
                "{table} FK {cols:?} 에 선두 인덱스가 없다 — indexes: {indexes:?}"
            );
        }
    }
}
