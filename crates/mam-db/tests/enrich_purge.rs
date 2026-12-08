//! 보강 작업·노드 대기자·작성자 연결의 제거·철회·백업 (T-penrich-db-04, T-tmdb-scrub-02) — 실제 SQLite(V39).
//!
//! 분류: Business rule (제거는 보강자·대상 구성 양쪽 방향으로 지우고 다른 플러그인 행은 유지 / 철회는 작성자가 철회 플러그인인 자동
//! 연결만 지운다) / Concurrency (작은 배치 반복 후 멱등) / Boundary (구성 데이터 없이 작업 행만 가진 플러그인의 탐침). 백업 사본 시험은 실제 스냅샷 API.

use crate::common::{FixedClock, T0, migrated_db};
use crate::tmdb_support::{ids, n};
use mam_db::plugin_data::{data_plugin_ids, purge_uninstalled_with};
use mam_db::plugin_registry::lookup;
use mam_db::tmdb::node_waiters::node_waiter_add;
use mam_db::tmdb::revoke_batch;
use mam_db::{BackupKind, create_backup};
use rusqlite::{Connection, OpenFlags};
use std::collections::BTreeSet;

type Ids = (i64, i64);

fn task(c: &Connection, e: Ids, s: Ids, key: &str) -> i64 {
    c.execute(
        "INSERT INTO plugin_enrich_tasks (plugin_ref, provider_ref, node_plugin_ref, node_provider_ref, key_path, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        (e.0, e.1, s.0, s.1, key, T0),
    )
    .unwrap();
    c.last_insert_rowid()
}

/// 구성 플러그인 `owner` 의 1단 노드 연결 — `writer` = 작성자(보강 플러그인 ref, 없으면 NULL)
fn link(c: &Connection, owner: Ids, key: &str, origin: &str, writer: Option<i64>) {
    c.execute(
        "INSERT INTO tmdb_links (plugin_ref, provider_ref, key_path, origin, state, media_type, tmdb_id, updated_at, enrich_plugin_ref)
         VALUES (?1, ?2, ?3, ?4, 'linked', 'tv', 1399, ?5, ?6)",
        (owner.0, owner.1, key, origin, T0, writer),
    )
    .unwrap();
}

fn keys(c: &Connection, sql: &str) -> Vec<String> {
    let mut stmt = c.prepare(sql).unwrap();
    let mut v: Vec<String> = stmt
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    v.sort();
    v
}

#[test]
fn t_penrich_db_04a_uninstall_deletes_enrich_tasks_in_both_directions_and_keeps_other_plugins_rows()
{
    // Arrange: 보강자 2 × 구성 2 = 작업 4행, 각각 노드 대기자 1행. 구성 s1 의 연결 4개(작성자 e1·e2·사용자·레거시)
    let db = migrated_db();
    let c = &db.conn;
    let (e1, e2) = (
        ids(c, "app.velio.tmdb", "tmdb"),
        ids(c, "com.example.anime", "anime"),
    );
    let (s1, s2) = (
        ids(c, "app.velio.series", "series"),
        ids(c, "com.example.shows", "tree"),
    );
    for (e, s, key) in [(e1, s1, "A"), (e1, s2, "B"), (e2, s1, "C"), (e2, s2, "D")] {
        let id = task(c, e, s, key);
        node_waiter_add(c, e.0, "s1:tv:x", id, T0).unwrap();
    }
    link(c, s1, "from-e1", "auto", Some(e1.0));
    link(c, s1, "from-e2", "auto", Some(e2.0));
    link(c, s1, "pinned", "user", None);
    link(c, s1, "legacy", "auto", None);
    let task_keys = "SELECT key_path FROM plugin_enrich_tasks";

    // Act 1: 보강자 e1 제거 (작은 배치로 반복)
    let installed: BTreeSet<String> =
        ["com.example.anime", "app.velio.series", "com.example.shows"]
            .map(String::from)
            .into();
    purge_uninstalled_with(c, &installed, 1).unwrap();

    // Assert 1: e1 의 작업·노드 대기자·e1 이 쓴 자동 연결만 사라진다. 레지스트리 행은 남는다
    assert_eq!(keys(c, task_keys), ["C", "D"]);
    assert_eq!(n(c, "SELECT COUNT(*) FROM tmdb_node_waiters"), 2);
    assert_eq!(
        n(
            c,
            &format!(
                "SELECT COUNT(*) FROM tmdb_node_waiters WHERE plugin_ref = {}",
                e1.0
            )
        ),
        0
    );
    assert_eq!(
        keys(c, "SELECT key_path FROM tmdb_links"),
        ["from-e2", "legacy", "pinned"],
        "작성자가 e1 인 연결만 지워진다 (다른 보강자·사용자 고정·레거시는 유지)"
    );
    assert!(lookup(c, "app.velio.tmdb").unwrap().is_some());

    // Arrange 2: 구성 s2 는 대상 구성으로서의 작업 행밖에 없다 — 탐침이 찾아야 한다
    assert!(data_plugin_ids(c).unwrap().contains("com.example.shows"));

    // Act 2: 구성 s2 제거
    let installed: BTreeSet<String> = ["com.example.anime", "app.velio.series"]
        .map(String::from)
        .into();
    purge_uninstalled_with(c, &installed, 1).unwrap();

    // Assert 2: s2 를 대상으로 한 작업(D)이 지워지고 s1 대상 작업(C)은 남는다. 그 대기자도 CASCADE
    assert_eq!(keys(c, task_keys), ["C"]);
    assert_eq!(n(c, "SELECT COUNT(*) FROM tmdb_node_waiters"), 1);
    assert!(!data_plugin_ids(c).unwrap().contains("com.example.shows"));
    // 멱등: 다시 돌려도 변화 없다
    assert_eq!(purge_uninstalled_with(c, &installed, 1).unwrap(), 0);
}

#[test]
fn t_penrich_db_04b_revoke_of_an_enrichment_plugin_deletes_only_its_own_auto_links_and_waiters() {
    // Arrange: e1 의 캐시·요청·자산 대기·노드 대기, s1 노드 연결 (작성자 e1 / e2 / 사용자 / 레거시)
    let db = migrated_db();
    let c = &db.conn;
    let (e1, e2) = (
        ids(c, "app.velio.tmdb", "tmdb"),
        ids(c, "com.example.anime", "anime"),
    );
    let s1 = ids(c, "app.velio.series", "series");
    let id = task(c, e1, s1, "A");
    node_waiter_add(c, e1.0, "s1:tv:x", id, T0).unwrap();
    c.execute(
        "INSERT INTO tmdb_requests (plugin_ref, request_key, kind, params, state, reason, priority, next_at, created_at, updated_at)
         VALUES (?1, 's1:tv:x', 'search', '{}', 'deferred', 'settle', 50, ?2, ?2, ?2)",
        (e1.0, T0),
    )
    .unwrap();
    link(c, s1, "from-e1", "auto", Some(e1.0));
    link(c, s1, "from-e2", "auto", Some(e2.0));
    link(c, s1, "pinned", "user", None);
    link(c, s1, "legacy", "auto", None);

    // Act: 배치 1 로 끝까지
    let mut rounds = 0;
    while revoke_batch(c, e1.0, 1).unwrap().rows > 0 {
        rounds += 1;
        assert!(rounds < 20, "철회가 끝나지 않는다");
    }

    // Assert: 작성자 e1 의 자동 연결·요청·노드 대기자만 사라지고 작업 행(미허용 동안 디스패치만 멈춘다)·타인의 연결은 유지
    assert_eq!(
        keys(c, "SELECT key_path FROM tmdb_links"),
        ["from-e2", "legacy", "pinned"]
    );
    assert_eq!(n(c, "SELECT COUNT(*) FROM tmdb_requests"), 0);
    assert_eq!(n(c, "SELECT COUNT(*) FROM tmdb_node_waiters"), 0);
    assert_eq!(n(c, "SELECT COUNT(*) FROM plugin_enrich_tasks"), 1);
}

#[test]
fn t_penrich_db_04c_legacy_revoke_leaves_links_written_by_an_enrichment_plugin() {
    // Arrange: 레거시 구성 플러그인 l 의 노드 공간에 레거시(작성자 NULL)·보강자 e1·사용자 연결
    let db = migrated_db();
    let c = &db.conn;
    let e1 = ids(c, "app.velio.tmdb", "tmdb");
    let l = ids(c, "com.example.legacy", "series");
    link(c, l, "legacy", "auto", None);
    link(c, l, "enriched", "auto", Some(e1.0));
    link(c, l, "pinned", "user", None);

    // Act: l 자신의 동의 철회
    while revoke_batch(c, l.0, 10).unwrap().rows > 0 {}

    // Assert: 레거시 자동 연결만 지워진다
    assert_eq!(
        keys(c, "SELECT key_path FROM tmdb_links"),
        ["enriched", "pinned"]
    );
}

#[test]
fn t_tmdb_scrub_02_backup_copy_has_no_node_waiters_but_keeps_tasks_and_the_live_db_is_unchanged() {
    // Arrange: 작업 2행과 각각의 노드 대기자 (요청 키·시각이 파생 데이터)
    let db = migrated_db();
    let c = &db.conn;
    let (e, s) = (
        ids(c, "app.velio.tmdb", "tmdb"),
        ids(c, "app.velio.series", "series"),
    );
    for key in ["A", "B"] {
        let id = task(c, e, s, key);
        node_waiter_add(c, e.0, "s1:tv:SENTINEL", id, T0).unwrap();
    }
    let dir = db.dir.path().join("backups-out");

    // Act
    let info = create_backup(
        &db.db_path,
        &dir,
        BackupKind::Manual,
        7,
        &[],
        &FixedClock(T0 + 1),
    )
    .unwrap();

    // Assert: 백업 사본의 노드 대기자 0 (원천인 작업 행은 유지), 라이브 DB 는 그대로, 파일 바이트에도 남지 않는다
    let backup =
        Connection::open_with_flags(dir.join(&info.file_name), OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    assert_eq!(n(&backup, "SELECT COUNT(*) FROM tmdb_node_waiters"), 0);
    assert_eq!(n(&backup, "SELECT COUNT(*) FROM plugin_enrich_tasks"), 2);
    assert_eq!(n(c, "SELECT COUNT(*) FROM tmdb_node_waiters"), 2);
    let bytes = std::fs::read(dir.join(&info.file_name)).unwrap();
    assert!(
        !bytes.windows(8).any(|w| w == b"SENTINEL"),
        "residue in backup file"
    );
}
