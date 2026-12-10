//! 사라진 구성(structure provider) 데이터 정리 `purge_removed_struct_providers` (T-pstruct-60 ~ 62).
//!
//! 분류: Happy (선언 밖 구성만 지움) / Boundary (배치 1행 — 반복 경로, 구성 표 비어 있음) / Business rule (레지스트리 행·선언된 구성·다른 플러그인 보존) /
//! External (중간 오류는 호출자 트랜잭션 롤백). 실제 SQLite + 마이그레이션.

use crate::common::{count, insert_asset};
use crate::plugin_struct::{fx, member, path};

use mam_db::plugin_data::purge_removed_struct_providers;
use mam_db::plugin_registry::{ensure, ensure_provider, lookup_provider};
use mam_db::plugin_struct::members::generation;
use std::collections::BTreeSet;

fn declared(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|s| (*s).to_owned()).collect()
}

fn rows(c: &rusqlite::Connection, vr: i64) -> i64 {
    ["members", "overrides", "remaps", "nodes", "gens"]
        .iter()
        .map(|t| {
            count(
                c,
                &format!("SELECT count(*) FROM plugin_struct_{t} WHERE provider_ref = {vr}"),
            )
        })
        .sum()
}

#[test]
fn t_pstruct_60_purge_deletes_only_undeclared_providers_in_one_row_batches_and_keeps_registry_rows()
{
    // Arrange — `tree`(선언 유지) 와 `gone`(선언 제거) 에 각각 노드·소속, `gone` 에는 수정·재매핑도
    let mut f = fx();
    let gone = ensure_provider(&f.db.conn, f.pr, "gone").unwrap();
    let a: Vec<i64> = (0..5).map(|_| insert_asset(&f.db.conn)).collect();
    let n1 = path(&mut f, &["show", "s01"]);
    for x in &a {
        member(&mut f, *x, Some(n1), 0.9);
    }
    let tree_rows = rows(&f.db.conn, f.vr);
    assert!(tree_rows > 0);
    f.db.conn
        .execute_batch(&format!(
            "INSERT INTO plugin_struct_nodes (plugin_ref, provider_ref, parent_id, depth, key_path, title, updated_at) VALUES
               ({pr}, {gone}, NULL, 1, 'a', 'a', 1), ({pr}, {gone}, NULL, 1, 'b', 'b', 1);
             INSERT INTO plugin_struct_nodes (plugin_ref, provider_ref, parent_id, depth, key_path, title, updated_at)
               SELECT {pr}, {gone}, node_id, 2, 'a' || char(31) || 'c', 'c', 1 FROM plugin_struct_nodes WHERE key_path = 'a' AND provider_ref = {gone};
             INSERT INTO plugin_struct_remaps (from_node_id, to_node_id, origin_from, orig_to, plugin_ref, provider_ref, created_at)
               SELECT x.node_id, y.node_id, x.node_id, y.node_id, {pr}, {gone}, 1
               FROM plugin_struct_nodes x, plugin_struct_nodes y WHERE x.key_path = 'a' AND y.key_path = 'b' AND x.provider_ref = {gone} AND y.provider_ref = {gone};
             INSERT INTO plugin_struct_gens (plugin_ref, provider_ref, generation) VALUES ({pr}, {gone}, 3);",
            pr = f.pr
        ))
        .unwrap();
    for x in &a {
        f.db.conn
            .execute(
                "INSERT INTO plugin_struct_members (plugin_ref, provider_ref, asset_id, node_id, updated_at)
                 VALUES (?1, ?2, ?3, (SELECT node_id FROM plugin_struct_nodes WHERE key_path = 'a' || char(31) || 'c'), 1)",
                rusqlite::params![f.pr, gone, x],
            )
            .unwrap();
    }
    f.db.conn
        .execute(
            "INSERT INTO plugin_struct_overrides (plugin_ref, provider_ref, asset_id, node_id, updated_at) VALUES (?1, ?2, ?3, NULL, 1)",
            rusqlite::params![f.pr, gone, a[0]],
        )
        .unwrap();
    assert_eq!(rows(&f.db.conn, gone), 11);
    let tree_gen = generation(&f.db.conn, f.pr, f.vr).unwrap();

    // Act — 배치 1행으로 반복
    let tx = f.db.conn.transaction().unwrap();
    let removed =
        purge_removed_struct_providers(&tx, "com.example.series", &declared(&["tree"]), 1).unwrap();
    tx.commit().unwrap();

    // Assert — `gone` 0행, `tree` 불변, 레지스트리 행(같은 ref) 보존, 지운 수 = 이전 합
    assert_eq!(removed, 11, "{removed}");
    assert_eq!(rows(&f.db.conn, gone), 0);
    assert_eq!(rows(&f.db.conn, f.vr), tree_rows);
    assert_eq!(generation(&f.db.conn, f.pr, f.vr).unwrap(), tree_gen);
    assert_eq!(
        lookup_provider(&f.db.conn, f.pr, "gone").unwrap(),
        Some(gone)
    );
    assert_eq!(
        lookup_provider(&f.db.conn, f.pr, "tree").unwrap(),
        Some(f.vr)
    );
    assert_eq!(
        count(&f.db.conn, "SELECT count(*) FROM pragma_foreign_key_check"),
        0
    );

    // Act — 멱등: 다시 불러도 0
    let tx = f.db.conn.transaction().unwrap();
    assert_eq!(
        purge_removed_struct_providers(&tx, "com.example.series", &declared(&["tree"]), 1).unwrap(),
        0
    );
    tx.commit().unwrap();
}

#[test]
fn t_pstruct_61_purge_leaves_other_plugins_and_unknown_plugins_alone() {
    // Arrange — 같은 이름(`gone`)의 구성을 가진 다른 플러그인
    let mut f = fx();
    let other = ensure(&f.db.conn, "com.example.other").unwrap();
    let ovr = ensure_provider(&f.db.conn, other, "tree").unwrap();
    f.db.conn
        .execute(
            "INSERT INTO plugin_struct_nodes (plugin_ref, provider_ref, parent_id, depth, key_path, title, updated_at) VALUES (?1, ?2, NULL, 1, 'x', 'x', 1)",
            [other, ovr],
        )
        .unwrap();
    path(&mut f, &["a"]);

    // Act — 선언이 비어 있어도 대상 플러그인의 구성만 지운다. 레지스트리에 없는 플러그인은 0
    let tx = f.db.conn.transaction().unwrap();
    let n = purge_removed_struct_providers(&tx, "com.example.series", &declared(&[]), 10).unwrap();
    let none =
        purge_removed_struct_providers(&tx, "com.example.unknown", &declared(&[]), 10).unwrap();
    tx.commit().unwrap();

    // Assert
    assert!(n >= 1);
    assert_eq!(none, 0);
    assert_eq!(rows(&f.db.conn, f.vr), 0);
    assert_eq!(rows(&f.db.conn, ovr), 1, "other plugin untouched");
}

#[test]
fn t_pstruct_62_purge_error_propagates_and_the_callers_transaction_rolls_everything_back() {
    // Arrange — 소속 삭제를 막는 트리거
    let mut f = fx();
    let a = insert_asset(&f.db.conn);
    let n = path(&mut f, &["a"]);
    member(&mut f, a, Some(n), 0.9);
    let before = rows(&f.db.conn, f.vr);
    f.db.conn
        .execute_batch("CREATE TRIGGER boom BEFORE DELETE ON plugin_struct_members BEGIN SELECT RAISE(ABORT, 'boom'); END;")
        .unwrap();

    // Act
    let tx = f.db.conn.transaction().unwrap();
    let r = purge_removed_struct_providers(&tx, "com.example.series", &declared(&[]), 10);
    drop(tx); // 롤백

    // Assert
    assert!(r.is_err());
    assert_eq!(rows(&f.db.conn, f.vr), before);
}

#[test]
fn t_pstruct_63_provider_purge_queries_use_indexes_without_full_scans() {
    // Arrange
    let f = fx();

    // Act / Assert — EXPLAIN QUERY PLAN: 대상 표를 인덱스(PK·idx_pstruct_remaps_provider·uq_pstruct_nodes_path)로 찾는다
    for sql in mam_db::plugin_data::DELETE_PROVIDER_STRUCT_SQLS {
        let mut st =
            f.db.conn
                .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
                .unwrap();
        let plan: Vec<String> = st
            .query_map(rusqlite::params![f.pr, f.vr, 100], |r| {
                r.get::<_, String>(3)
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let text = plan.join(" | ");
        assert!(
            plan.iter()
                .all(|l| !l.starts_with("SCAN plugin_struct_") || l.contains("USING")),
            "full scan in: {text}"
        );
        assert!(text.contains("SEARCH"), "{text}");
    }
}
