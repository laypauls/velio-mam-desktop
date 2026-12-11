//! 구성 사용자 수정·합치기 (mam-db 쪽) — T-pstruct-17(합치기·분리), T-pstruct-18(재매핑 전파), 수정(옮기기·되돌리기·제안 수락).
//!
//! 분류: Happy (합치기·분리·옮기기) / Business rule (하위 쌍·연쇄 펴기·orig_to 복원·재합치기·제안 수락 조건) /
//! Validation (같은 노드·깊이 다름·이미 합쳐진 하위·다른 구성의 노드) / Concurrency (되돌리기 멱등). 실제 SQLite.

use crate::common::{count, insert_asset};
use crate::plugin_struct::{Fx, fx, member, node_count, path};

use mam_db::plugin_registry::ensure_provider;
use mam_db::plugin_struct::edits::{
    accept_suggestions, merge_node, merged_origins, move_assets, reset_assets, unmerge_node,
};
use mam_db::plugin_struct::members::generation;
use mam_db::plugin_struct::nodes::{PathStep, ensure_path, get_node};
use mam_db::plugin_struct::{KEY_SEP, StructError};
use rusqlite::Connection;

const NOW: i64 = 7_000;

fn kp(c: &Connection, id: i64) -> String {
    c.query_row(
        "SELECT key_path FROM plugin_struct_nodes WHERE node_id = ?1",
        [id],
        |r| r.get::<_, String>(0),
    )
    .unwrap()
    .replace(KEY_SEP, "/")
}

/// (from, to, origin_from, orig_to) 를 key 경로 문자열로 — from 순
fn pairs(c: &Connection) -> Vec<(String, String, String, String)> {
    let mut stmt = c
        .prepare("SELECT from_node_id, to_node_id, origin_from, orig_to FROM plugin_struct_remaps")
        .unwrap();
    let mut rows: Vec<_> = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })
        .unwrap()
        .map(Result::unwrap)
        .map(|(a, b, c2, d)| (kp(c, a), kp(c, b), kp(c, c2), kp(c, d)))
        .collect();
    rows.sort();
    rows
}

fn p(a: &str, b: &str, c: &str, d: &str) -> (String, String, String, String) {
    (a.into(), b.into(), c.into(), d.into())
}

fn merge(f: &mut Fx, from: i64, to: i64) -> Result<i64, StructError> {
    let tx = f.db.conn.transaction().unwrap();
    let r = merge_node(&tx, f.pr, f.vr, from, to, NOW);
    if r.is_ok() {
        tx.commit().unwrap();
    }
    r
}

fn unmerge(f: &mut Fx, from: i64) -> Result<(), StructError> {
    let tx = f.db.conn.transaction().unwrap();
    let r = unmerge_node(&tx, f.pr, f.vr, from);
    if r.is_ok() {
        tx.commit().unwrap();
    }
    r
}

/// A(s1, s2) 와 B(s1), C — 각 노드에 자산 1개씩 (잎·루트 모두 소속이 있어 정리되지 않는다)
fn trio(f: &mut Fx) -> (i64, i64, i64) {
    for keys in [&["A", "s1"][..], &["A", "s2"], &["B", "s1"], &["C"]] {
        let n = path(f, keys);
        let a = insert_asset(&f.db.conn);
        member(f, a, Some(n), 1.0);
    }
    let (a, b, c) = (path(f, &["A"]), path(f, &["B"]), path(f, &["C"]));
    for root in [a, b] {
        let asset = insert_asset(&f.db.conn);
        member(f, asset, Some(root), 1.0);
    }
    (a, b, c)
}

#[test]
fn t_pstruct_17_merge_pairs_the_subtree_flattens_chains_and_unmerge_restores_orig_to() {
    // Arrange
    let mut f = fx();
    let (a, b, c) = trio(&mut f);
    let nodes_before = node_count(&f.db.conn);

    // Act 1: A -> B (하위 노드도 짝지어진다 — 대상에 없던 s2 는 새로 만든다)
    let target = merge(&mut f, a, b).unwrap();

    // Assert 1
    assert_eq!(target, b);
    assert_eq!(
        node_count(&f.db.conn),
        nodes_before + 1,
        "B/s2 가 새로 생겼다"
    );
    assert_eq!(
        pairs(&f.db.conn),
        vec![
            p("A", "B", "A", "B"),
            p("A/s1", "B/s1", "A", "B/s1"),
            p("A/s2", "B/s2", "A", "B/s2"),
        ]
    );
    assert_eq!(
        merged_origins(&f.db.conn, f.pr, f.vr, b).unwrap(),
        vec![(a, "A".to_owned())]
    );

    // Act 2: B -> C — A 의 쌍이 끝 노드(C)로 펴진다. orig_to 는 유지
    let target = merge(&mut f, b, c).unwrap();

    // Assert 2
    assert_eq!(target, c);
    assert_eq!(
        pairs(&f.db.conn),
        vec![
            p("A", "C", "A", "B"),
            p("A/s1", "C/s1", "A", "B/s1"),
            p("A/s2", "C/s2", "A", "B/s2"),
            p("B", "C", "B", "C"),
            p("B/s1", "C/s1", "B", "C/s1"),
            p("B/s2", "C/s2", "B", "C/s2"),
        ]
    );
    let origins: Vec<i64> = merged_origins(&f.db.conn, f.pr, f.vr, c)
        .unwrap()
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    assert_eq!(origins, vec![a, b], "C 로 합쳐진 원래 노드는 A·B");
    let gen_before = generation(&f.db.conn, f.pr, f.vr).unwrap();

    // Act 3: B 분리 — A 의 쌍이 orig_to(B 쪽)로 복원되고, 대상 쪽 빈 노드(C/s1·C/s2)가 정리된다
    unmerge(&mut f, b).unwrap();

    // Assert 3
    assert_eq!(
        pairs(&f.db.conn),
        vec![
            p("A", "B", "A", "B"),
            p("A/s1", "B/s1", "A", "B/s1"),
            p("A/s2", "B/s2", "A", "B/s2"),
        ]
    );
    assert!(generation(&f.db.conn, f.pr, f.vr).unwrap() > gen_before);
    let keys: Vec<String> =
        f.db.conn
            .prepare("SELECT key_path FROM plugin_struct_nodes ORDER BY key_path")
            .unwrap()
            .query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .map(|r| r.unwrap().replace(KEY_SEP, "/"))
            .collect();
    assert!(
        keys.contains(&"C".to_owned()) && !keys.iter().any(|k| k.starts_with("C/")),
        "{keys:?}"
    );

    // Act 4: 분리 반복 → 합친 기록이 없으므로 NotFound (멱등하게 거부)
    assert!(matches!(unmerge(&mut f, b), Err(StructError::NotFound)));

    // Act 5: A 를 다른 대상(C)으로 다시 합치기 — 기존 쌍을 지우고 새로 만든다. 옛 대상의 빈 노드(B/s2)는 정리
    merge(&mut f, a, c).unwrap();
    assert_eq!(
        pairs(&f.db.conn),
        vec![
            p("A", "C", "A", "C"),
            p("A/s1", "C/s1", "A", "C/s1"),
            p("A/s2", "C/s2", "A", "C/s2"),
        ]
    );
    assert_eq!(
        count(
            &f.db.conn,
            "SELECT count(*) FROM plugin_struct_nodes WHERE key_path LIKE 'B%s2'"
        ),
        0
    );
}

#[test]
fn t_pstruct_17b_merge_rejects_invalid_requests_without_writing() {
    // Arrange
    let mut f = fx();
    let (a, b, _c) = trio(&mut f);
    let a_s1 = path(&mut f, &["A", "s1"]);
    let b_s1 = path(&mut f, &["B", "s1"]);
    let b_s2_setup = merge(&mut f, a, b).unwrap();
    assert_eq!(b_s2_setup, b);
    let snapshot = pairs(&f.db.conn);
    let other_vr = ensure_provider(&f.db.conn, f.pr, "other").unwrap();
    let foreign = {
        let tx = f.db.conn.transaction().unwrap();
        let id = ensure_path(
            &tx,
            f.pr,
            other_vr,
            &[PathStep {
                key: "X",
                title: "X",
                sort_key: None,
            }],
            NOW,
        )
        .unwrap();
        tx.commit().unwrap();
        id
    };

    // Act / Assert
    assert!(matches!(
        merge(&mut f, a, a),
        Err(StructError::Invalid("same_node"))
    ));
    assert!(
        matches!(merge(&mut f, b, a), Err(StructError::Invalid("same_node"))),
        "A 는 이미 B 로 합쳐져 순환"
    );
    assert!(matches!(
        merge(&mut f, b, a_s1),
        Err(StructError::Invalid("depth"))
    ));
    assert!(
        matches!(
            merge(&mut f, a_s1, b_s1),
            Err(StructError::Invalid("already_merged"))
        ),
        "A 의 하위 쌍은 따로 합칠 수 없다"
    );
    assert!(matches!(
        merge(&mut f, a, foreign),
        Err(StructError::NotFound)
    ));
    assert!(matches!(
        merge(&mut f, foreign, b),
        Err(StructError::NotFound)
    ));
    assert!(matches!(
        unmerge(&mut f, foreign),
        Err(StructError::NotFound)
    ));
    assert!(matches!(
        merge(&mut f, 9_999_999, b),
        Err(StructError::NotFound)
    ));
    assert_eq!(
        pairs(&f.db.conn),
        snapshot,
        "거부된 요청은 아무것도 바꾸지 않는다"
    );
}

#[test]
fn t_pstruct_18_new_child_under_a_merged_parent_joins_the_target_automatically() {
    // Arrange: A -> B 합침
    let mut f = fx();
    let (a, b, _c) = trio(&mut f);
    merge(&mut f, a, b).unwrap();
    let base = pairs(&f.db.conn).len();

    // Act: 같은 key(s3) 의 새 회차가 A 아래로 들어온다 (깊이 3 까지)
    let leaf = path(&mut f, &["A", "s3", "e1"]);
    let again = path(&mut f, &["A", "s3", "e1"]);

    // Assert: A/s3·A/s3/e1 의 쌍과 B 쪽 짝 노드가 생겼다, 재실행은 중복을 만들지 않는다
    assert_eq!(leaf, again);
    let added: Vec<_> = pairs(&f.db.conn)
        .into_iter()
        .filter(|r| r.0.contains("s3"))
        .collect();
    assert_eq!(
        added,
        vec![
            p("A/s3", "B/s3", "A", "B/s3"),
            p("A/s3/e1", "B/s3/e1", "A", "B/s3/e1"),
        ]
    );
    assert_eq!(pairs(&f.db.conn).len(), base + 2);
    assert_eq!(
        count(
            &f.db.conn,
            "SELECT count(*) FROM plugin_struct_nodes WHERE key_path LIKE 'B%s3%'"
        ),
        2
    );

    // Act: A 분리 → 전파된 쌍도 origin A 라 함께 사라지고, 비어 있는 짝 노드(B/s3·B/s3/e1)가 정리된다
    unmerge(&mut f, a).unwrap();
    assert!(pairs(&f.db.conn).is_empty());
    assert_eq!(
        count(
            &f.db.conn,
            "SELECT count(*) FROM plugin_struct_nodes WHERE key_path LIKE 'B%s3%'"
        ),
        0
    );
    assert!(
        get_node(&f.db.conn, leaf).unwrap().is_some(),
        "원래 경로 노드는 소속이 있어 남는다"
    );
}

#[test]
fn t_pstruct_17c_merge_pairs_every_existing_child_at_merge_time() {
    // Arrange: A/s1·A/s2 가 먼저 있고, 그 뒤 A -> B 합치기 — 이미 있는 하위 노드의 쌍은 합치기가 만든다 (전파는 새 노드 몫)
    let mut f = fx();
    let (a, b, _c) = trio(&mut f);

    // Act
    merge(&mut f, a, b).unwrap();

    // Assert: s1·s2 모두 쌍이 있다
    let from_keys: Vec<String> = pairs(&f.db.conn).into_iter().map(|r| r.0).collect();
    assert_eq!(from_keys, vec!["A", "A/s1", "A/s2"]);
}

#[test]
fn t_pstruct_move_reset_and_accept_edit_overrides_without_touching_members() {
    // Arrange
    let mut f = fx();
    let n_a = path(&mut f, &["A"]);
    let n_b = path(&mut f, &["B"]);
    let low = insert_asset(&f.db.conn);
    let high = insert_asset(&f.db.conn);
    let none_member = insert_asset(&f.db.conn);
    let deleted = insert_asset(&f.db.conn);
    f.db.conn
        .execute(
            "UPDATE media_assets SET status = 'deleted' WHERE asset_id = ?1",
            [deleted],
        )
        .unwrap();
    member(&mut f, low, Some(n_a), 0.4);
    member(&mut f, high, Some(n_a), 0.95);
    member(&mut f, none_member, None, 1.0);
    let other_vr = ensure_provider(&f.db.conn, f.pr, "other").unwrap();
    let foreign = {
        let tx = f.db.conn.transaction().unwrap();
        let id = ensure_path(
            &tx,
            f.pr,
            other_vr,
            &[PathStep {
                key: "X",
                title: "X",
                sort_key: None,
            }],
            NOW,
        )
        .unwrap();
        tx.commit().unwrap();
        id
    };
    let overrides = |c: &Connection| -> Vec<(i64, Option<i64>)> {
        let mut s = c
            .prepare("SELECT asset_id, node_id FROM plugin_struct_overrides ORDER BY asset_id")
            .unwrap();
        s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    let members_before = count(&f.db.conn, "SELECT count(*) FROM plugin_struct_members");

    // Act 1: 옮기기 — 삭제된 자산은 건너뛰고, 중복 id 는 한 번만 센다
    let g0 = generation(&f.db.conn, f.pr, f.vr).unwrap();
    let tx = f.db.conn.transaction().unwrap();
    let updated = move_assets(
        &tx,
        f.pr,
        f.vr,
        &[high, high, deleted, none_member],
        Some(n_b),
        NOW,
    )
    .unwrap();
    tx.commit().unwrap();

    // Assert 1
    assert_eq!(updated, 2);
    assert_eq!(
        overrides(&f.db.conn),
        vec![(high, Some(n_b)), (none_member, Some(n_b))]
    );
    assert!(generation(&f.db.conn, f.pr, f.vr).unwrap() > g0);
    assert_eq!(
        count(&f.db.conn, "SELECT count(*) FROM plugin_struct_members"),
        members_before,
        "소속은 그대로"
    );

    // Act 2: 구성에서 제외(None) 로 바꾸면 옛 노드 B 는 참조가 없어져 정리된다
    let tx = f.db.conn.transaction().unwrap();
    move_assets(&tx, f.pr, f.vr, &[high, none_member], None, NOW).unwrap();
    tx.commit().unwrap();
    assert_eq!(
        overrides(&f.db.conn),
        vec![(high, None), (none_member, None)]
    );
    assert!(get_node(&f.db.conn, n_b).unwrap().is_none());

    // Act 3: 다른 구성의 노드로는 옮길 수 없다 (아무것도 쓰지 않음)
    let tx = f.db.conn.transaction().unwrap();
    assert!(matches!(
        move_assets(&tx, f.pr, f.vr, &[low], Some(foreign), NOW),
        Err(StructError::NotFound)
    ));
    drop(tx);
    assert_eq!(overrides(&f.db.conn).len(), 2);

    // Act 4: 되돌리기(reset) — 수정이 지워지고 두 번째 호출은 0 (멱등)
    let tx = f.db.conn.transaction().unwrap();
    let removed = reset_assets(&tx, f.pr, f.vr, &[high, none_member, low, high]).unwrap();
    let again = reset_assets(&tx, f.pr, f.vr, &[high, none_member]).unwrap();
    tx.commit().unwrap();
    assert_eq!((removed, again), (2, 0));
    assert!(overrides(&f.db.conn).is_empty());

    // Act 5: 제안 수락 — 확인 필요(low)만. 신뢰도 충분(high)·구성 밖(none_member)·삭제는 건너뛴다
    let tx = f.db.conn.transaction().unwrap();
    let accepted = accept_suggestions(
        &tx,
        f.pr,
        f.vr,
        &[low, high, none_member, deleted],
        0.6,
        NOW,
    )
    .unwrap();
    let twice = accept_suggestions(&tx, f.pr, f.vr, &[low], 0.6, NOW).unwrap();
    tx.commit().unwrap();
    assert_eq!(accepted, 1);
    assert_eq!(twice, 0, "이미 수정이 있으면 확인 필요가 아니다");
    assert_eq!(overrides(&f.db.conn), vec![(low, Some(n_a))]);
}

#[test]
fn t_pstruct_accept_follows_remaps_to_the_final_node() {
    // Arrange: A -> B 합침, 자산은 A 소속(낮은 신뢰도)
    let mut f = fx();
    let (a, b, _c) = trio(&mut f);
    merge(&mut f, a, b).unwrap();
    let asset = insert_asset(&f.db.conn);
    member(&mut f, asset, Some(a), 0.1);

    // Act
    let tx = f.db.conn.transaction().unwrap();
    let n = accept_suggestions(&tx, f.pr, f.vr, &[asset], 0.6, NOW).unwrap();
    tx.commit().unwrap();

    // Assert: 수정은 합쳐진 대상(B)을 가리킨다
    assert_eq!(n, 1);
    let node: i64 =
        f.db.conn
            .query_row(
                "SELECT node_id FROM plugin_struct_overrides WHERE asset_id = ?1",
                [asset],
                |r| r.get(0),
            )
            .unwrap();
    assert_eq!(node, b);
}
