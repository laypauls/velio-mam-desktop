//! 플러그인 구성 데이터(V35 `plugin_struct_*`) — T-pstruct-01 ~ 05, 07.
//!
//! 분류: Happy (빈 DB·ensure·소속·정리) / Boundary (구성당 노드 상한·작은 배치) / Validation (CHECK·UNIQUE·잘못된 경로·신뢰도) /
//! Business rule (참조된 노드 보존·형제 재대기 규칙·업그레이드 데이터 보존) / Concurrency (멱등 재실행). 실제 SQLite + 마이그레이션.

use crate::common;

use common::{
    FixedClock, T0, TestDb, count, insert_asset, insert_location, insert_volume, migrated_db,
    seed_task_done, shipped_migrations,
};
use mam_db::plugin_data::{
    data_plugin_ids, delete_plugin_batch, purge_uninstalled_with, struct_tables_exist,
};
use mam_db::plugin_registry::{ensure, ensure_provider};
use mam_db::plugin_struct::members::{MemberRecord, generation, record_member};
use mam_db::plugin_struct::nodes::{PathStep, ensure_path, get_node, prune_chain, prune_empty};
use mam_db::plugin_struct::requeue::{requeue_done, sibling_changes};
use mam_db::plugin_struct::{MAX_NODES_PER_PROVIDER, StructError};
use mam_db::plugin_tasks::{complete, enqueue_jobs_tx};
use mam_db::{migrate_with, open};
use rusqlite::Connection;
use std::collections::BTreeSet;
use tempfile::TempDir;

const NOW: i64 = 5_000;

pub struct Fx {
    pub db: TestDb,
    pub pr: i64,
    pub vr: i64,
}

pub fn fx() -> Fx {
    let db = migrated_db();
    let pr = ensure(&db.conn, "com.example.series").unwrap();
    let vr = ensure_provider(&db.conn, pr, "tree").unwrap();
    Fx { db, pr, vr }
}

/// 키 = 제목인 경로를 ensure 한다 (한 트랜잭션)
pub fn path(f: &mut Fx, keys: &[&str]) -> i64 {
    let steps: Vec<PathStep<'_>> = keys
        .iter()
        .map(|k| PathStep {
            key: k,
            title: k,
            sort_key: None,
        })
        .collect();
    let tx = f.db.conn.transaction().unwrap();
    let id = ensure_path(&tx, f.pr, f.vr, &steps, NOW).unwrap();
    tx.commit().unwrap();
    id
}

pub fn member(f: &mut Fx, asset: i64, node: Option<i64>, confidence: f64) {
    let tx = f.db.conn.transaction().unwrap();
    record_member(
        &tx,
        f.pr,
        f.vr,
        asset,
        &MemberRecord {
            node_id: node,
            sort_key: "",
            label: None,
            confidence,
            seen: None,
        },
        NOW,
    )
    .unwrap();
    tx.commit().unwrap();
}

pub fn node_count(c: &Connection) -> i64 {
    count(c, "SELECT count(*) FROM plugin_struct_nodes")
}

fn strict(c: &Connection, table: &str) -> bool {
    c.query_row("SELECT strict FROM pragma_table_list(?1)", [table], |r| {
        r.get(0)
    })
    .unwrap()
}

#[test]
fn t_pstruct_01_empty_db_has_five_strict_tables_and_v34_data_survives_the_upgrade() {
    // Arrange / Act: 빈 DB
    let db = migrated_db();

    // Assert
    assert_eq!(mam_db::latest_version(), 35);
    for t in [
        "plugin_struct_nodes",
        "plugin_struct_members",
        "plugin_struct_overrides",
        "plugin_struct_remaps",
        "plugin_struct_gens",
    ] {
        assert!(strict(&db.conn, t), "{t} must be STRICT");
        assert_eq!(count(&db.conn, &format!("SELECT count(*) FROM {t}")), 0);
    }
    assert!(struct_tables_exist(&db.conn).unwrap());
    let violations: i64 = count(&db.conn, "SELECT count(*) FROM pragma_foreign_key_check");
    assert_eq!(violations, 0);

    // Arrange: V34 까지만 적용한 DB 에 플러그인 데이터를 심는다
    let dir = TempDir::new().unwrap();
    let backup_dir = dir.path().join("backups");
    let mut conn = open(&dir.path().join("mam.sqlite")).unwrap();
    let upto34: Vec<_> = shipped_migrations()
        .into_iter()
        .filter(|m| m.version() <= 34)
        .collect();
    migrate_with(&mut conn, &upto34, &backup_dir, &FixedClock(T0)).unwrap();
    assert!(!struct_tables_exist(&conn).unwrap());
    let vol = insert_volume(&conn, "v");
    let a = insert_asset(&conn);
    insert_location(&conn, a, vol, "x/a.jpg").unwrap();
    let pr = ensure(&conn, "p").unwrap();
    let vr = ensure_provider(&conn, pr, "meta").unwrap();
    seed_task_done(&conn, "p", "meta", a, 3, 3, "done");
    conn.execute(
        "INSERT INTO plugin_kv (plugin_ref, asset_id, key, value, updated_at) VALUES (?1, ?2, 'k', '1', 0)",
        (pr, a),
    )
    .unwrap();
    let before = (
        count(&conn, "SELECT count(*) FROM plugin_tasks"),
        count(&conn, "SELECT count(*) FROM plugin_kv"),
        count(&conn, "SELECT count(*) FROM media_assets"),
    );

    // Act: 최신으로 올린다
    migrate_with(
        &mut conn,
        &shipped_migrations(),
        &backup_dir,
        &FixedClock(T0 + 1),
    )
    .unwrap();

    // Assert: 기존 행 불변, 새 표 비어 있음, 레지스트리 키 유지
    let after = (
        count(&conn, "SELECT count(*) FROM plugin_tasks"),
        count(&conn, "SELECT count(*) FROM plugin_kv"),
        count(&conn, "SELECT count(*) FROM media_assets"),
    );
    assert_eq!(before, after);
    assert!(struct_tables_exist(&conn).unwrap());
    assert_eq!(count(&conn, "SELECT count(*) FROM plugin_struct_nodes"), 0);
    assert_eq!(ensure(&conn, "p").unwrap(), pr);
    assert_eq!(ensure_provider(&conn, pr, "meta").unwrap(), vr);
}

#[test]
fn t_pstruct_02_ensure_is_idempotent_updates_titles_and_enforces_depth_and_uniqueness() {
    // Arrange
    let mut f = fx();

    // Act
    let leaf = path(&mut f, &["A", "s1", "e1"]);
    let again = path(&mut f, &["A", "s1", "e1"]);
    let sibling = path(&mut f, &["A", "s1", "e2"]);

    // Assert: 같은 key 경로 = 같은 노드, 부모 공유
    assert_eq!(leaf, again);
    assert_ne!(leaf, sibling);
    assert_eq!(node_count(&f.db.conn), 4); // A, A/s1, e1, e2
    assert_eq!(
        get_node(&f.db.conn, leaf).unwrap().unwrap().parent_id,
        get_node(&f.db.conn, sibling).unwrap().unwrap().parent_id
    );

    // Act: 제목·정렬 키 갱신 (마지막 기록이 이긴다)
    let tx = f.db.conn.transaction().unwrap();
    let same = ensure_path(
        &tx,
        f.pr,
        f.vr,
        &[PathStep {
            key: "A",
            title: "에이 시리즈",
            sort_key: Some("0001"),
        }],
        NOW + 1,
    )
    .unwrap();
    tx.commit().unwrap();
    let n = get_node(&f.db.conn, same).unwrap().unwrap();
    assert_eq!(
        (n.title.as_str(), n.sort_key.as_deref()),
        ("에이 시리즈", Some("0001"))
    );
    assert_eq!(node_count(&f.db.conn), 4, "갱신은 새 노드를 만들지 않는다");

    // Assert: CHECK·UNIQUE (원시 삽입)
    let c = &f.db.conn;
    let raw = |depth: i64, parent: Option<i64>, key: &str| {
        c.execute(
            "INSERT INTO plugin_struct_nodes (plugin_ref, provider_ref, parent_id, depth, key_path, title, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 't', 0)",
            (f.pr, f.vr, parent, depth, key),
        )
    };
    assert!(raw(5, Some(leaf), "deep").is_err(), "depth 5 거부");
    assert!(
        raw(2, None, "orphan").is_err(),
        "깊이 2 인데 부모 없음 거부"
    );
    assert!(
        raw(1, Some(leaf), "rooted").is_err(),
        "깊이 1 인데 부모 있음 거부"
    );
    assert!(raw(1, None, "A").is_err(), "같은 key_path 거부");
    assert!(raw(1, None, "").is_err(), "빈 key_path 거부");

    // Validation: 잘못된 경로는 아무것도 쓰지 않는다
    let tx = f.db.conn.transaction().unwrap();
    let step = |k| PathStep {
        key: k,
        title: "t",
        sort_key: None,
    };
    for steps in [
        vec![],
        vec![step("a"), step("b"), step("c"), step("d"), step("e")],
        vec![step("")],
        vec![step("a\u{1f}b")],
        vec![PathStep {
            key: "k",
            title: "",
            sort_key: None,
        }],
    ] {
        let err = ensure_path(&tx, f.pr, f.vr, &steps, NOW).unwrap_err();
        assert!(matches!(err, StructError::Invalid(_)), "{err:?}");
    }
    drop(tx);
    assert_eq!(node_count(&f.db.conn), 4);
}

#[test]
fn t_pstruct_02b_node_quota_rejects_new_nodes_but_allows_existing_ones() {
    // Arrange: 구성 하나를 상한까지 채운다 (재귀 CTE — 레지스트리 키는 실제 값)
    let mut f = fx();
    f.db.conn
        .execute(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?3)
             INSERT INTO plugin_struct_nodes (plugin_ref, provider_ref, parent_id, depth, key_path, title, updated_at)
             SELECT ?1, ?2, NULL, 1, 'k' || i, 't', 0 FROM n",
            (f.pr, f.vr, MAX_NODES_PER_PROVIDER),
        )
        .unwrap();

    // Act
    let tx = f.db.conn.transaction().unwrap();
    let step = |k| PathStep {
        key: k,
        title: "t",
        sort_key: None,
    };
    let fresh = ensure_path(&tx, f.pr, f.vr, &[step("brand-new")], NOW);
    let existing = ensure_path(&tx, f.pr, f.vr, &[step("k7")], NOW);
    drop(tx);

    // Assert
    assert!(
        matches!(fresh, Err(StructError::QuotaExceeded)),
        "{fresh:?}"
    );
    assert!(existing.is_ok(), "이미 있는 노드는 상한과 무관");
    assert_eq!(node_count(&f.db.conn), MAX_NODES_PER_PROVIDER);
}

#[test]
fn t_pstruct_03_member_upsert_records_seen_folder_and_bumps_the_generation_each_time() {
    // Arrange
    let mut f = fx();
    let vol = insert_volume(&f.db.conn, "v");
    let a = insert_asset(&f.db.conn);
    insert_location(&f.db.conn, a, vol, "lib/a.mkv").unwrap();
    let n1 = path(&mut f, &["A"]);
    let n2 = path(&mut f, &["B"]);
    assert_eq!(generation(&f.db.conn, f.pr, f.vr).unwrap(), 0);

    // Act: 최초 기록 (seen 폴더 포함)
    let tx = f.db.conn.transaction().unwrap();
    let prev = record_member(
        &tx,
        f.pr,
        f.vr,
        a,
        &MemberRecord {
            node_id: Some(n1),
            sort_key: "0001",
            label: Some("E1"),
            confidence: 0.9,
            seen: Some((vol, "lib/")),
        },
        NOW,
    )
    .unwrap();
    tx.commit().unwrap();

    // Assert
    assert_eq!(prev, None, "이전 행 없음");
    assert_eq!(generation(&f.db.conn, f.pr, f.vr).unwrap(), 1);
    let row: (i64, String, Option<String>, f64, Option<i64>, Option<String>) = f
        .db
        .conn
        .query_row(
            "SELECT node_id, sort_key, label, confidence, seen_volume_id, seen_dir_key FROM plugin_struct_members WHERE asset_id = ?1",
            [a],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
        )
        .unwrap();
    assert_eq!(
        row,
        (
            n1,
            "0001".into(),
            Some("E1".into()),
            0.9,
            Some(vol),
            Some("lib/".into())
        )
    );

    // Act: 같은 자산을 다른 노드로 (활성 위치 없음 → seen NULL), 옛 노드 정리
    let tx = f.db.conn.transaction().unwrap();
    let prev = record_member(
        &tx,
        f.pr,
        f.vr,
        a,
        &MemberRecord {
            node_id: Some(n2),
            sort_key: "",
            label: None,
            confidence: 1.0,
            seen: None,
        },
        NOW + 1,
    )
    .unwrap();
    tx.commit().unwrap();
    assert_eq!(prev, Some(Some(n1)));
    assert_eq!(generation(&f.db.conn, f.pr, f.vr).unwrap(), 2);
    assert_eq!(
        count(&f.db.conn, "SELECT count(*) FROM plugin_struct_members"),
        1,
        "자산당 1행"
    );
    assert!(
        get_node(&f.db.conn, n1).unwrap().is_none(),
        "소속이 없어진 옛 노드는 정리된다"
    );
    let seen_null: bool =
        f.db.conn
            .query_row(
                "SELECT seen_volume_id IS NULL AND seen_dir_key IS NULL FROM plugin_struct_members",
                [],
                |r| r.get(0),
            )
            .unwrap();
    assert!(seen_null);

    // Validation: 신뢰도 범위·NaN, 다른 구성의 노드 → 아무것도 바꾸지 않는다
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
    let tx = f.db.conn.transaction().unwrap();
    let bad = |node: Option<i64>, confidence: f64| {
        record_member(
            &tx,
            f.pr,
            f.vr,
            a,
            &MemberRecord {
                node_id: node,
                sort_key: "",
                label: None,
                confidence,
                seen: None,
            },
            NOW,
        )
    };
    for c in [f64::NAN, -0.1, 1.1, f64::INFINITY] {
        assert!(
            matches!(bad(Some(n2), c), Err(StructError::Invalid("confidence"))),
            "{c}"
        );
    }
    assert!(matches!(
        bad(Some(foreign), 1.0),
        Err(StructError::NotFound)
    ));
    drop(tx);
    assert_eq!(generation(&f.db.conn, f.pr, f.vr).unwrap(), 2);

    // Validation: seen 쌍 CHECK (원시)
    let half = f.db.conn.execute(
        "UPDATE plugin_struct_members SET seen_volume_id = 1 WHERE asset_id = ?1",
        [a],
    );
    assert!(half.is_err(), "seen_volume 만 있고 seen_dir 이 없으면 거부");
}

#[test]
fn t_pstruct_04_prune_keeps_nodes_referenced_by_members_overrides_remaps_and_children() {
    // Arrange: A / s1 / e1, A / s1 / e2, B
    let mut f = fx();
    let e1 = path(&mut f, &["A", "s1", "e1"]);
    let e2 = path(&mut f, &["A", "s1", "e2"]);
    let s1 = get_node(&f.db.conn, e1)
        .unwrap()
        .unwrap()
        .parent_id
        .unwrap();
    let a_root = get_node(&f.db.conn, s1)
        .unwrap()
        .unwrap()
        .parent_id
        .unwrap();
    let b = path(&mut f, &["B"]);
    let asset = insert_asset(&f.db.conn);
    f.db.conn
        .execute(
            "INSERT INTO plugin_struct_overrides (plugin_ref, provider_ref, asset_id, node_id, updated_at) VALUES (?1, ?2, ?3, ?4, 0)",
            (f.pr, f.vr, asset, e2),
        )
        .unwrap();

    // Act 1: e1 은 비었다 — 지워지지만 s1 은 자식 e2(수정 참조)가 있어 남는다
    let tx = f.db.conn.transaction().unwrap();
    let removed = prune_chain(&tx, e1).unwrap();
    tx.commit().unwrap();
    assert_eq!(removed, 1);
    assert!(get_node(&f.db.conn, e1).unwrap().is_none());
    assert!(get_node(&f.db.conn, s1).unwrap().is_some());

    // Act 2: 수정이 참조하는 e2 는 지우지 않는다
    let tx = f.db.conn.transaction().unwrap();
    assert_eq!(prune_chain(&tx, e2).unwrap(), 0);
    tx.commit().unwrap();
    assert!(get_node(&f.db.conn, e2).unwrap().is_some());

    // Act 3: 수정을 지우면 e2 -> s1 -> A 가 부모 방향으로 모두 정리된다 (B 는 별개)
    f.db.conn
        .execute("DELETE FROM plugin_struct_overrides", [])
        .unwrap();
    let tx = f.db.conn.transaction().unwrap();
    assert_eq!(prune_chain(&tx, e2).unwrap(), 3);
    tx.commit().unwrap();
    assert!(get_node(&f.db.conn, a_root).unwrap().is_none());
    assert!(get_node(&f.db.conn, b).unwrap().is_some());

    // Act 4: 재매핑 참조(from·to·origin_from·orig_to) 가 있으면 비어 있어도 남긴다
    let x = path(&mut f, &["X"]);
    let y = path(&mut f, &["Y"]);
    f.db.conn
        .execute(
            "INSERT INTO plugin_struct_remaps (from_node_id, to_node_id, origin_from, orig_to, plugin_ref, provider_ref, created_at) VALUES (?1, ?2, ?1, ?2, ?3, ?4, 0)",
            (x, y, f.pr, f.vr),
        )
        .unwrap();
    let tx = f.db.conn.transaction().unwrap();
    assert_eq!(
        prune_chain(&tx, x).unwrap(),
        0,
        "재매핑된 원래 노드는 남긴다"
    );
    assert_eq!(prune_chain(&tx, y).unwrap(), 0, "재매핑 대상은 남긴다");
    tx.commit().unwrap();

    // Act 5: 하우스키핑 — 빈 노드(B, 재매핑 참조 없음)만 지운다
    let tx = f.db.conn.transaction().unwrap();
    let removed = prune_empty(&tx, f.pr, f.vr, 1000).unwrap();
    tx.commit().unwrap();
    assert_eq!(removed, 1, "B 만 비어 있다");
    assert!(get_node(&f.db.conn, b).unwrap().is_none());
    assert!(get_node(&f.db.conn, x).unwrap().is_some());
    assert!(get_node(&f.db.conn, y).unwrap().is_some());
}

/// 두 구성·여러 깊이의 데이터를 심는다. 반환 = (자산 ids)
fn populate(f: &mut Fx, assets: usize) -> Vec<i64> {
    let vol = insert_volume(&f.db.conn, "pv");
    let other_vr = ensure_provider(&f.db.conn, f.pr, "second").unwrap();
    let leaf = path(f, &["A", "s1", "e1"]);
    let top = path(f, &["B"]);
    let tx = f.db.conn.transaction().unwrap();
    let other_leaf = ensure_path(
        &tx,
        f.pr,
        other_vr,
        &[
            PathStep {
                key: "Z",
                title: "Z",
                sort_key: None,
            },
            PathStep {
                key: "z1",
                title: "z1",
                sort_key: None,
            },
        ],
        NOW,
    )
    .unwrap();
    tx.commit().unwrap();
    let mut ids = Vec::new();
    for i in 0..assets {
        let a = insert_asset(&f.db.conn);
        insert_location(&f.db.conn, a, vol, &format!("d/{i}.jpg")).unwrap();
        member(f, a, Some(if i % 2 == 0 { leaf } else { top }), 1.0);
        let tx = f.db.conn.transaction().unwrap();
        record_member(
            &tx,
            f.pr,
            other_vr,
            a,
            &MemberRecord {
                node_id: Some(other_leaf),
                sort_key: "",
                label: None,
                confidence: 1.0,
                seen: None,
            },
            NOW,
        )
        .unwrap();
        tx.commit().unwrap();
        f.db.conn
            .execute(
                "INSERT INTO plugin_struct_overrides (plugin_ref, provider_ref, asset_id, node_id, updated_at) VALUES (?1, ?2, ?3, ?4, 0)",
                (f.pr, f.vr, a, top),
            )
            .unwrap();
        ids.push(a);
    }
    f.db.conn
        .execute(
            "INSERT INTO plugin_struct_remaps (from_node_id, to_node_id, origin_from, orig_to, plugin_ref, provider_ref, created_at) VALUES (?1, ?2, ?1, ?2, ?3, ?4, 0)",
            (leaf, top, f.pr, f.vr),
        )
        .unwrap();
    ids
}

fn struct_rows(c: &Connection, plugin: &str) -> i64 {
    let mut n = 0;
    for t in ["nodes", "members", "overrides", "remaps", "gens"] {
        n += c
            .query_row(
                &format!("SELECT count(*) FROM plugin_struct_{t} WHERE plugin_ref = (SELECT plugin_ref FROM plugins WHERE plugin_id = ?1)"),
                [plugin],
                |r| r.get::<_, i64>(0),
            )
            .unwrap();
    }
    n
}

#[test]
fn t_pstruct_05_batch_delete_with_tiny_batches_never_violates_foreign_keys() {
    // Arrange: 구성 2개 + 다른 플러그인 데이터
    let mut f = fx();
    populate(&mut f, 7);
    let other = ensure(&f.db.conn, "com.example.other").unwrap();
    let ovr = ensure_provider(&f.db.conn, other, "tree").unwrap();
    let keep = {
        let tx = f.db.conn.transaction().unwrap();
        let id = ensure_path(
            &tx,
            other,
            ovr,
            &[PathStep {
                key: "K",
                title: "K",
                sort_key: None,
            }],
            NOW,
        )
        .unwrap();
        tx.commit().unwrap();
        id
    };
    let before = struct_rows(&f.db.conn, "com.example.series");
    assert!(before > 20, "{before}");

    // Act: 배치 2 로 반복 — 매 배치가 FK 위반 없이 끝나야 한다 (실패하면 unwrap 이 패닉)
    let mut total = 0;
    let mut rounds = 0;
    loop {
        let tx = f.db.conn.transaction().unwrap();
        let n = delete_plugin_batch(&tx, "com.example.series", 2).unwrap();
        tx.commit().unwrap();
        if n == 0 {
            break;
        }
        total += n;
        rounds += 1;
        assert!(rounds < 200, "무한 반복");
    }

    // Assert
    assert_eq!(total as i64, before, "지운 행 수 합 = 시작 행 수");
    assert!(rounds > 5, "여러 배치로 나뉘었다: {rounds}");
    assert_eq!(struct_rows(&f.db.conn, "com.example.series"), 0);
    assert!(
        get_node(&f.db.conn, keep).unwrap().is_some(),
        "다른 플러그인 데이터 보존"
    );
    assert_eq!(
        count(&f.db.conn, "SELECT count(*) FROM pragma_foreign_key_check"),
        0
    );
    // 레지스트리 행은 지우지 않는다
    assert!(
        mam_db::plugin_registry::lookup(&f.db.conn, "com.example.series")
            .unwrap()
            .is_some()
    );
    assert!(
        mam_db::plugin_registry::lookup_provider(&f.db.conn, f.pr, "tree")
            .unwrap()
            .is_some()
    );
}

#[test]
fn t_pstruct_05b_purge_uninstalled_finds_struct_only_plugins_and_keeps_installed_ones() {
    // Arrange: 구성 데이터만 있는 플러그인 둘 (KV·작업 없음)
    let mut f = fx();
    populate(&mut f, 3);
    let kept = ensure(&f.db.conn, "com.example.kept").unwrap();
    let kvr = ensure_provider(&f.db.conn, kept, "tree").unwrap();
    let tx = f.db.conn.transaction().unwrap();
    ensure_path(
        &tx,
        kept,
        kvr,
        &[PathStep {
            key: "K",
            title: "K",
            sort_key: None,
        }],
        NOW,
    )
    .unwrap();
    tx.commit().unwrap();

    // Act / Assert: 탐지
    let ids = data_plugin_ids(&f.db.conn).unwrap();
    assert_eq!(
        ids,
        BTreeSet::from([
            "com.example.kept".to_owned(),
            "com.example.series".to_owned()
        ])
    );

    // Act: 설치된 것만 남기고 정리 (작은 배치)
    let installed = BTreeSet::from(["com.example.kept".to_owned()]);
    let removed = purge_uninstalled_with(&f.db.conn, &installed, 2).unwrap();

    // Assert
    assert!(removed > 0);
    assert_eq!(struct_rows(&f.db.conn, "com.example.series"), 0);
    assert_eq!(
        struct_rows(&f.db.conn, "com.example.kept"),
        1,
        "설치된 플러그인의 노드는 보존"
    );
}

fn tasks(c: &Connection) -> Vec<(i64, i64, String, Option<String>)> {
    let mut stmt = c
        .prepare("SELECT asset_id, done_revision, status, last_error FROM plugin_tasks ORDER BY asset_id")
        .unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn t_pstruct_07_sibling_requeue_touches_only_clean_done_rows_and_is_idempotent() {
    // Arrange: done(정상) / done(inactive) / failed / pending / 행 없음
    let mut f = fx();
    let prov = "tree";
    let (a_done, a_inactive, a_failed, a_pending, a_none) = (
        insert_asset(&f.db.conn),
        insert_asset(&f.db.conn),
        insert_asset(&f.db.conn),
        insert_asset(&f.db.conn),
        insert_asset(&f.db.conn),
    );
    seed_task_done(&f.db.conn, "com.example.series", prov, a_done, 5, 5, "done");
    seed_task_done(
        &f.db.conn,
        "com.example.series",
        prov,
        a_inactive,
        5,
        5,
        "done",
    );
    f.db.conn
        .execute(
            "UPDATE plugin_tasks SET last_error = 'inactive' WHERE asset_id = ?1",
            [a_inactive],
        )
        .unwrap();
    seed_task_done(
        &f.db.conn,
        "com.example.series",
        prov,
        a_failed,
        5,
        2,
        "failed",
    );
    seed_task_done(
        &f.db.conn,
        "com.example.series",
        prov,
        a_pending,
        5,
        2,
        "pending",
    );
    let all = [a_done, a_inactive, a_failed, a_pending, a_none];

    // Act
    let tx = f.db.conn.transaction().unwrap();
    let requeued = requeue_done(&tx, f.pr, f.vr, &all, NOW).unwrap();
    let again = requeue_done(&tx, f.pr, f.vr, &all, NOW + 1).unwrap();
    tx.commit().unwrap();

    // Assert: 정상 done 만 pending + done_revision = target - 1, 행을 새로 만들지 않는다
    assert_eq!(requeued, vec![a_done]);
    assert_eq!(
        again,
        Vec::<i64>::new(),
        "이미 pending 인 행은 그대로 (멱등)"
    );
    let rows = tasks(&f.db.conn);
    assert_eq!(rows.len(), 4, "작업 행 없는 자산에 행을 만들지 않는다");
    assert_eq!(rows[0], (a_done, 4, "pending".into(), None));
    assert_eq!(
        rows[1],
        (a_inactive, 5, "done".into(), Some("inactive".into()))
    );
    assert_eq!(rows[2], (a_failed, 2, "failed".into(), None));
    assert_eq!(rows[3], (a_pending, 2, "pending".into(), None));

    // Act: 실행 완료 → done_revision 이 target 으로 복귀 (MAX 규칙)
    let task_id: i64 =
        f.db.conn
            .query_row(
                "SELECT task_id FROM plugin_tasks WHERE asset_id = ?1",
                [a_done],
                |r| r.get(0),
            )
            .unwrap();
    let tx = f.db.conn.transaction().unwrap();
    assert!(complete(&tx, task_id, 5, 5, NOW).unwrap());
    tx.commit().unwrap();
    assert_eq!(tasks(&f.db.conn)[0], (a_done, 5, "done".into(), None));

    // Act: 재대기한 뒤 실행 전에 새 revision(6) 이 도착 → 역전 없이 pending 유지, 실행은 6 으로 끝난다
    let tx = f.db.conn.transaction().unwrap();
    requeue_done(&tx, f.pr, f.vr, &[a_done], NOW).unwrap();
    tx.commit().unwrap();
    f.db.conn
        .execute(
            "UPDATE plugin_tasks SET target_revision = 6 WHERE asset_id = ?1",
            [a_done],
        )
        .unwrap();
    assert_eq!(tasks(&f.db.conn)[0].1, 4);
    let tx = f.db.conn.transaction().unwrap();
    assert!(
        complete(&tx, task_id, 5, 5, NOW).unwrap(),
        "옛 revision 으로 끝나도"
    );
    tx.commit().unwrap();
    assert_eq!(
        tasks(&f.db.conn)[0],
        (a_done, 5, "pending".into(), None),
        "target 6 > done 5 → 계속 pending"
    );
    let tx = f.db.conn.transaction().unwrap();
    complete(&tx, task_id, 6, 6, NOW).unwrap();
    tx.commit().unwrap();
    assert_eq!(tasks(&f.db.conn)[0], (a_done, 6, "done".into(), None));
}

#[test]
fn t_pstruct_07b_sibling_changes_reports_seen_and_current_folders_and_jobs_enqueue_at_priority_80()
{
    // Arrange: 폴더 lib/ 의 자산 둘, 하나는 소속 기록(seen=lib/), 하나는 미처리
    let mut f = fx();
    let vol = insert_volume(&f.db.conn, "v");
    let (a, b) = (insert_asset(&f.db.conn), insert_asset(&f.db.conn));
    insert_location(&f.db.conn, a, vol, "lib/a.jpg").unwrap();
    insert_location(&f.db.conn, b, vol, "lib/sub/b.jpg").unwrap();
    let n = path(&mut f, &["A"]);
    let tx = f.db.conn.transaction().unwrap();
    record_member(
        &tx,
        f.pr,
        f.vr,
        a,
        &MemberRecord {
            node_id: Some(n),
            sort_key: "",
            label: None,
            confidence: 1.0,
            seen: Some((vol, "lib/")),
        },
        NOW,
    )
    .unwrap();
    tx.commit().unwrap();
    for id in [a, b] {
        f.db.conn
            .execute("INSERT INTO search_outbox (asset_id, revision, event_type, created_at) VALUES (?1, 1, 'upsert', 0)", [id])
            .unwrap();
    }

    // Act
    let rows = sibling_changes(&f.db.conn, f.pr, f.vr, 0, 100, r#"["image"]"#).unwrap();
    let skipped = sibling_changes(&f.db.conn, f.pr, f.vr, 0, 100, r#"["audio"]"#).unwrap();

    // Assert
    assert_eq!(rows.len(), 2);
    let ra = rows.iter().find(|r| r.asset_id == a).unwrap();
    assert_eq!(
        (
            ra.has_member,
            ra.seen_dir_key.as_deref(),
            ra.cur_dir.as_deref()
        ),
        (true, Some("lib/"), Some("lib/"))
    );
    let rb = rows.iter().find(|r| r.asset_id == b).unwrap();
    assert_eq!(
        (
            rb.has_member,
            rb.seen_dir_key.as_deref(),
            rb.cur_dir.as_deref()
        ),
        (false, None, Some("lib/sub/"))
    );
    assert!(skipped.is_empty(), "assetKinds 밖 종류는 제외");

    // Act: 우선순위 80 으로 대기열에 넣는다 — 이미 대기 중인 행은 우선순위를 유지 (INSERT OR IGNORE)
    let tx = f.db.conn.transaction().unwrap();
    enqueue_jobs_tx(&tx, &[a], 70, NOW).unwrap();
    let inserted =
        enqueue_jobs_tx(&tx, &[a, b], mam_db::plugin_struct::SIBLING_PRIORITY, NOW).unwrap();
    tx.commit().unwrap();
    assert_eq!(inserted, 1);
    let prios: Vec<(i64, i64)> = {
        let mut s = f
            .db
            .conn
            .prepare("SELECT asset_id, priority FROM jobs WHERE kind = 'plugin' ORDER BY asset_id")
            .unwrap();
        s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert_eq!(prios, vec![(a, 70), (b, 80)]);
}

#[test]
fn t_pstruct_09_origin_key_is_removed_with_the_plugin_but_bundled_removed_survives() {
    // Arrange
    use mam_db::plugin_settings::{ALL_PREFIXES, BUNDLED_REMOVED, ORIGIN, delete_plugin, get, put};
    let db = migrated_db();
    let c = &db.conn;
    put(c, ORIGIN, "p", "bundled").unwrap();
    put(c, BUNDLED_REMOVED, "p", "true").unwrap();

    // Act
    delete_plugin(c, "p").unwrap();

    // Assert: 출처는 제거와 함께 지워지고, 제거 기록은 남는다 (다음 시작에 재설치하지 않기 위해)
    assert!(ALL_PREFIXES.contains(&ORIGIN));
    assert!(!ALL_PREFIXES.contains(&BUNDLED_REMOVED));
    assert_eq!(get(c, ORIGIN, "p").unwrap(), None);
    assert_eq!(
        get(c, BUNDLED_REMOVED, "p").unwrap().as_deref(),
        Some("true")
    );
}
