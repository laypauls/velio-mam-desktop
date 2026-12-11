//! 1단 노드 변화 보고 (T-pnode-change-01) — `ensure_path_report` 가 생성·제목 변경·변화 없음을 구분한다.
//!
//! 분류: Happy (생성 → 같은 제목 → 제목 변경) / Boundary (정렬 키만 바뀜, 2단만 새로 생김) / Validation (잘못된 경로는 오류, 변화 없음) /
//! Concurrency (같은 경로 재기록은 멱등). 실제 SQLite(마이그레이션 적용).

use crate::common::migrated_db;
use crate::tmdb_support::ids;
use mam_db::plugin_struct::StructError;
use mam_db::plugin_struct::nodes::{
    NodeChange, PathOutcome, PathStep, ensure_path, ensure_path_report,
};
use rusqlite::Connection;

const NOW: i64 = 5_000;
const SEP: char = '\u{1f}';

fn step<'a>(key: &'a str, title: &'a str, sort: Option<&'a str>) -> PathStep<'a> {
    PathStep {
        key,
        title,
        sort_key: sort,
    }
}

fn report(
    c: &mut Connection,
    owner: (i64, i64),
    steps: &[PathStep<'_>],
) -> Result<PathOutcome, StructError> {
    let tx = c.transaction().unwrap();
    let out = ensure_path_report(&tx, owner.0, owner.1, steps, NOW)?;
    tx.commit().unwrap();
    Ok(out)
}

#[test]
fn t_pnode_change_01_root_change_is_created_then_none_then_retitled() {
    // Arrange
    let mut db = migrated_db();
    let owner = ids(&db.conn, "app.velio.series", "series");

    // Act + Assert: 새 1단 노드 → Created, key_path = 첫 단계 key
    let created = report(&mut db.conn, owner, &[step("A", "에이", None)]).unwrap();
    assert_eq!(created.root_change, Some(NodeChange::Created));
    assert_eq!(created.root_key_path, "A");

    // 같은 제목으로 다시 → 변화 없음 (멱등), 같은 노드
    let same = report(&mut db.conn, owner, &[step("A", "에이", None)]).unwrap();
    assert_eq!((same.root_change, same.node_id), (None, created.node_id));

    // 정렬 키만 바뀜 → 변화 없음 (보강 입력은 제목뿐이다) — 하지만 정렬 키는 갱신된다
    let sorted = report(&mut db.conn, owner, &[step("A", "에이", Some("0001"))]).unwrap();
    assert_eq!(sorted.root_change, None);
    let stored: Option<String> = db
        .conn
        .query_row(
            "SELECT sort_key FROM plugin_struct_nodes WHERE node_id = ?1",
            [created.node_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(stored.as_deref(), Some("0001"));

    // 제목 변경 → Retitled (마지막 기록이 이긴다)
    let retitled = report(
        &mut db.conn,
        owner,
        &[step("A", "에이 시리즈", Some("0001"))],
    )
    .unwrap();
    assert_eq!(retitled.root_change, Some(NodeChange::Retitled));
    assert_eq!(retitled.node_id, created.node_id);
}

#[test]
fn t_pnode_change_02_only_the_depth1_node_is_reported_for_deeper_paths() {
    // Arrange: 1단 노드 A 가 이미 있다
    let mut db = migrated_db();
    let owner = ids(&db.conn, "app.velio.series", "series");
    report(&mut db.conn, owner, &[step("A", "에이", None)]).unwrap();

    // Act: A 아래 새 2단 노드 (1단은 그대로)
    let child = report(
        &mut db.conn,
        owner,
        &[step("A", "에이", None), step("s1", "시즌 1", None)],
    )
    .unwrap();
    // Act: 2단 제목 변경 + 1단 제목 변경이 함께
    let both = report(
        &mut db.conn,
        owner,
        &[step("A", "에이2", None), step("s1", "시즌 일", None)],
    )
    .unwrap();
    // Act: 처음부터 새 두 단계
    let fresh = report(
        &mut db.conn,
        owner,
        &[step("B", "비", None), step("s1", "시즌 1", None)],
    )
    .unwrap();

    // Assert: 보고는 1단 노드만 — 2단의 생성·제목 변경은 보고하지 않는다
    assert_eq!(child.root_change, None);
    assert_eq!(child.root_key_path, "A");
    assert_eq!(both.root_change, Some(NodeChange::Retitled));
    assert_eq!(fresh.root_change, Some(NodeChange::Created));
    // 잎 id 는 2단 노드 (key_path = A SEP s1)
    let leaf_key: String = db
        .conn
        .query_row(
            "SELECT key_path FROM plugin_struct_nodes WHERE node_id = ?1",
            [child.node_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(leaf_key, format!("A{SEP}s1"));
}

#[test]
fn t_pnode_change_03_invalid_paths_error_and_ensure_path_keeps_returning_the_leaf_id() {
    // Arrange
    let mut db = migrated_db();
    let owner = ids(&db.conn, "app.velio.series", "series");

    // Act + Assert: 빈 경로·빈 key 는 Invalid (아무것도 쓰지 않는다)
    assert!(matches!(
        report(&mut db.conn, owner, &[]),
        Err(StructError::Invalid(_))
    ));
    assert!(matches!(
        report(&mut db.conn, owner, &[step("", "t", None)]),
        Err(StructError::Invalid(_))
    ));
    assert_eq!(
        db.conn
            .query_row("SELECT COUNT(*) FROM plugin_struct_nodes", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );

    // Act: 기존 API 는 같은 잎 id 를 돌려준다
    let tx = db.conn.transaction().unwrap();
    let id = ensure_path(&tx, owner.0, owner.1, &[step("A", "t", None)], NOW).unwrap();
    let again = ensure_path_report(&tx, owner.0, owner.1, &[step("A", "t", None)], NOW).unwrap();
    tx.commit().unwrap();

    // Assert
    assert_eq!(again.node_id, id);
    assert_eq!(again.root_change, None);
}
