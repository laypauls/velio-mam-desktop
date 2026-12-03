//! 자산 정리와 구성 데이터 (T-pstruct-06) — `purge_assets` 가 소속·수정을 지우고 노드·재매핑·세대는 남긴다.
//!
//! 분류: Business rule (연결 표 목록·삭제 순서) / Boundary (다른 자산 행 보존) / Concurrency (반복 호출 멱등). 실제 SQLite + 마이그레이션.

use crate::struct_env::{PLUGIN, PROVIDER, SEnv};

use mam_core::purge::{LINKED_TABLES, purge_assets};
use mam_db::Priority;

#[test]
fn t_pstruct_06_purge_assets_removes_members_and_overrides_but_keeps_nodes_remaps_and_generations()
{
    // Arrange: 자산 2개, 노드 A·B 와 합치기 A -> B, 둘 다 소속·수정이 있다
    let e = SEnv::new();
    e.folder("lib", false, true);
    let (a, b) = (e.node(&["A"]), e.node(&["B"]));
    e.svc.merge_node(PLUGIN, PROVIDER, a, b).unwrap();
    let (gone, kept) = (e.asset("lib/gone.jpg"), e.asset("lib/kept.jpg"));
    for id in [gone, kept] {
        e.member(id, Some(a), "", 1.0);
        e.svc
            .move_assets(PLUGIN, PROVIDER, vec![id], Some(b))
            .unwrap();
    }
    let rows = |table: &str, id: i64| {
        e.count(&format!(
            "SELECT count(*) FROM {table} WHERE asset_id = {id}"
        ))
    };
    assert_eq!(
        (
            rows("plugin_struct_members", gone),
            rows("plugin_struct_overrides", gone)
        ),
        (1, 1)
    );
    let (nodes, remaps, gens) = (
        e.count("SELECT count(*) FROM plugin_struct_nodes"),
        e.count("SELECT count(*) FROM plugin_struct_remaps"),
        e.count("SELECT count(*) FROM plugin_struct_gens"),
    );

    // Act: 정리 (두 번 — 멱등)
    for _ in 0..2 {
        e.pool
            .write(Priority::High, move |c| {
                let tx = c.transaction()?;
                purge_assets(&tx, 99, &[gone])?;
                tx.commit()?;
                Ok(())
            })
            .unwrap();
    }

    // Assert: 그 자산의 소속·수정만 사라지고, 노드·재매핑·세대는 자산에 매이지 않으므로 그대로
    assert_eq!(
        (
            rows("plugin_struct_members", gone),
            rows("plugin_struct_overrides", gone)
        ),
        (0, 0)
    );
    assert_eq!(
        (
            rows("plugin_struct_members", kept),
            rows("plugin_struct_overrides", kept)
        ),
        (1, 1)
    );
    assert_eq!(e.count("SELECT count(*) FROM plugin_struct_nodes"), nodes);
    assert_eq!(e.count("SELECT count(*) FROM plugin_struct_remaps"), remaps);
    assert_eq!(e.count("SELECT count(*) FROM plugin_struct_gens"), gens);
    assert_eq!(
        e.count(&format!(
            "SELECT count(*) FROM media_assets WHERE asset_id = {gone} AND status = 'deleted'"
        )),
        1
    );
    assert_eq!(
        e.count(&format!(
            "SELECT count(*) FROM media_assets WHERE asset_id = {kept} AND status = 'active'"
        )),
        1
    );
}

#[test]
fn t_pstruct_06b_linked_tables_list_both_struct_tables_before_plugin_tasks_and_not_the_node_tables()
{
    // Arrange / Act
    let pos = |name: &str| LINKED_TABLES.iter().position(|t| *t == name);

    // Assert
    let (members, overrides, tasks) = (
        pos("plugin_struct_members").unwrap(),
        pos("plugin_struct_overrides").unwrap(),
        pos("plugin_tasks").unwrap(),
    );
    assert!(members < tasks && overrides < tasks);
    for table in [
        "plugin_struct_nodes",
        "plugin_struct_remaps",
        "plugin_struct_gens",
    ] {
        assert!(pos(table).is_none(), "{table} 는 자산에 매이지 않는다");
    }
}
