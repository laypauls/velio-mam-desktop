//! 플러그인 적용 범위(V34 `plugin_scopes`·`plugin_scope_folders`) — T-pscope-01 ~ 11.
//!
//! 분류: Happy (기본 전체·폴더 포함/제외) / Boundary (접두어가 같은 형제 폴더·루트 폴더·고아 자산) /
//! Validation (빈 목록·없는 폴더·등록 해제 중 폴더) / Business rule (폴더 0개 = 처리 안 함, 이동, 정리) /
//! Concurrency (멱등 재공급) / Performance (EXPLAIN QUERY PLAN). 실제 SQLite 에 마이그레이션을 적용해 쓴다 — 쿼리 mock 없음.

use crate::common;

use common::{
    FixedClock, T0, TestDb, count, insert_asset, insert_location, insert_volume, migrated_db,
    seed_kv, seed_task, shipped_migrations,
};
use mam_db::plugin_data::{delete_plugin_batch, purge_uninstalled};
use mam_db::plugin_scope::{IN_SCOPE_SQL, Scope, ScopeError, get_scope, in_scope, set_scope};
use mam_db::plugin_tasks::{
    FEED_SQL, ProviderTypes, RUN_ALL_SQL, close_out_of_scope, feed_batch, run_all_batch,
};
use mam_db::{migrate_with, open};
use rusqlite::{Connection, params};
use std::collections::BTreeSet;
use tempfile::TempDir;

const NOW: i64 = 1_000;
const P: &str = "com.example.scoped";
const IMG: ProviderTypes<'static> = ("meta", &["image"]);

fn folder(c: &Connection, volume: i64, key: &str) -> i64 {
    c.execute(
        "INSERT INTO managed_folders (volume_id, rel_root, path_key, display_path, created_at)
         VALUES (?1, ?2, ?2, ?2, ?3)",
        params![volume, key, T0],
    )
    .unwrap();
    c.last_insert_rowid()
}

/// 위치가 `key` 인 이미지 자산 (자산 생성 시 outbox 이벤트는 만들지 않는다 — `event` 로 직접 넣는다)
fn asset_at(c: &Connection, volume: i64, key: &str) -> i64 {
    let a = insert_asset(c);
    insert_location(c, a, volume, key).unwrap();
    a
}

fn event(c: &Connection, asset: i64) -> i64 {
    c.execute(
        "INSERT INTO search_outbox (asset_id, revision, event_type, created_at) VALUES (?1, 1, 'upsert', 0)",
        [asset],
    )
    .unwrap();
    c.last_insert_rowid()
}

fn set(c: &mut Connection, scope: &Scope) -> Result<(), ScopeError> {
    let tx = c.transaction().unwrap();
    set_scope(&tx, P, scope, NOW)?;
    tx.commit().unwrap();
    Ok(())
}

fn feed(c: &mut Connection, upto: i64) -> Vec<i64> {
    let tx = c.transaction().unwrap();
    let out = feed_batch(&tx, P, &[IMG], 0, upto, NOW).unwrap();
    tx.commit().unwrap();
    out
}

fn run_all(c: &mut Connection) -> Vec<i64> {
    let tx = c.transaction().unwrap();
    let page = run_all_batch(&tx, P, &[IMG], 0, 1_000, NOW).unwrap();
    tx.commit().unwrap();
    page.pending
}

fn task_assets(c: &Connection) -> Vec<i64> {
    let mut stmt = c
        .prepare("SELECT asset_id FROM plugin_tasks ORDER BY asset_id")
        .unwrap();
    stmt.query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

struct World {
    db: TestDb,
    vol: i64,
    fa: i64,
    fb: i64,
    /// a/1.jpg (폴더 A 안)
    in_a: i64,
    /// b/2.jpg (폴더 B 안)
    in_b: i64,
    /// ab/3.jpg (폴더 A 와 접두어만 같다 — 어느 폴더에도 속하지 않는다)
    sibling: i64,
    /// 위치가 모두 detach 된 고아
    orphan: i64,
    last_event: i64,
}

/// 폴더 `a`·`b` 가 등록된 볼륨에 자산 4개 + 이벤트
fn world() -> World {
    let db = migrated_db();
    let c = &db.conn;
    let vol = insert_volume(c, "vol-1");
    let (fa, fb) = (folder(c, vol, "a"), folder(c, vol, "b"));
    let in_a = asset_at(c, vol, "a/1.jpg");
    let in_b = asset_at(c, vol, "b/2.jpg");
    let sibling = asset_at(c, vol, "ab/3.jpg");
    let orphan = asset_at(c, vol, "a/4.jpg");
    c.execute(
        "UPDATE file_locations SET detached_at = 5 WHERE asset_id = ?1",
        [orphan],
    )
    .unwrap();
    let mut last_event = 0;
    for a in [in_a, in_b, sibling, orphan] {
        last_event = event(c, a);
    }
    World {
        db,
        vol,
        fa,
        fb,
        in_a,
        in_b,
        sibling,
        orphan,
        last_event,
    }
}

#[test]
fn t_pscope_01_without_a_scope_row_feed_and_run_all_cover_every_active_asset_as_before() {
    // Arrange: 범위 행 없음 (기본값 = 콘텐츠 전체)
    let mut w = world();

    // Act
    let fed = feed(&mut w.db.conn, w.last_event);
    let all = run_all(&mut w.db.conn);

    // Assert: 위치가 없는 고아 자산도 포함 — 기존 동작 그대로
    let every = vec![w.in_a, w.in_b, w.sibling, w.orphan];
    assert_eq!(fed, every);
    assert_eq!(all, every, "전체 실행도 모든 활성 자산(고아 포함)");
    assert_eq!(task_assets(&w.db.conn), every);
    assert_eq!(get_scope(&w.db.conn, P).unwrap(), Scope::All);
}

#[test]
fn t_pscope_02_all_mode_row_behaves_exactly_like_no_row() {
    // Arrange: set_scope(All) 는 행을 지운다 — 직접 `mode='all'` 행을 넣어도 같다 (스키마가 허용)
    let mut w = world();
    let pr = mam_db::plugin_registry::ensure(&w.db.conn, P).unwrap();
    w.db.conn
        .execute(
            "INSERT INTO plugin_scopes (plugin_ref, mode, updated_at) VALUES (?1, 'all', 0)",
            [pr],
        )
        .unwrap();

    // Act
    let all = run_all(&mut w.db.conn);

    // Assert
    assert_eq!(all, vec![w.in_a, w.in_b, w.sibling, w.orphan]);
    assert_eq!(get_scope(&w.db.conn, P).unwrap(), Scope::All);
}

#[test]
fn t_pscope_03_folders_mode_feed_includes_only_active_locations_inside_the_selected_folder() {
    // Arrange
    let mut w = world();
    set(&mut w.db.conn, &Scope::Folders(vec![w.fa])).unwrap();

    // Act
    let fed = feed(&mut w.db.conn, w.last_event);

    // Assert: B·접두어만 같은 형제 ab/·detach 된 고아는 제외
    assert_eq!(fed, vec![w.in_a]);
    assert_eq!(task_assets(&w.db.conn), vec![w.in_a]);
}

#[test]
fn t_pscope_04_folders_mode_run_all_includes_only_the_selected_folders_and_reports_the_scanned_range()
 {
    // Arrange: A 와 B 선택
    let mut w = world();
    set(&mut w.db.conn, &Scope::Folders(vec![w.fb, w.fa])).unwrap();

    // Act
    let tx = w.db.conn.transaction().unwrap();
    let page = run_all_batch(&tx, P, &[IMG], 0, 1_000, NOW).unwrap();
    tx.commit().unwrap();

    // Assert: 키셋은 모든 활성 자산을 훑고(scanned 4), 작업은 범위 안만 만든다
    assert_eq!(page.scanned, 4);
    assert_eq!(page.pending, vec![w.in_a, w.in_b]);
    assert_eq!(task_assets(&w.db.conn), vec![w.in_a, w.in_b]);
}

#[test]
fn t_pscope_05_root_folder_covers_its_whole_volume_and_nothing_on_another_volume() {
    // Arrange: 볼륨 1 의 루트('') 폴더만 선택, 볼륨 2 에도 자산
    let mut w = world();
    let vol2 = insert_volume(&w.db.conn, "vol-2");
    let other = asset_at(&w.db.conn, vol2, "a/1.jpg");
    let ev = event(&w.db.conn, other);
    let root = folder(&w.db.conn, w.vol, "");
    set(&mut w.db.conn, &Scope::Folders(vec![root])).unwrap();

    // Act
    let fed = feed(&mut w.db.conn, ev);

    // Assert: 같은 볼륨의 활성 위치 3개, 다른 볼륨·고아는 제외
    assert_eq!(fed, vec![w.in_a, w.in_b, w.sibling]);
}

#[test]
fn t_pscope_06_folders_mode_with_no_folder_rows_processes_nothing_and_never_falls_back_to_all() {
    // Arrange: 선택 폴더를 등록 해제(삭제)한다 — CASCADE 로 폴더 행이 사라진다
    let mut w = world();
    set(&mut w.db.conn, &Scope::Folders(vec![w.fa])).unwrap();
    w.db.conn
        .execute("DELETE FROM managed_folders WHERE folder_id = ?1", [w.fa])
        .unwrap();

    // Act
    let fed = feed(&mut w.db.conn, w.last_event);
    let all = run_all(&mut w.db.conn);

    // Assert
    assert_eq!(
        count(&w.db.conn, "SELECT COUNT(*) FROM plugin_scope_folders"),
        0
    );
    assert_eq!(
        count(
            &w.db.conn,
            "SELECT COUNT(*) FROM plugin_scopes WHERE mode = 'folders'"
        ),
        1,
        "범위 행은 남는다"
    );
    assert_eq!(get_scope(&w.db.conn, P).unwrap(), Scope::Folders(vec![]));
    assert!(fed.is_empty() && all.is_empty());
    assert_eq!(count(&w.db.conn, "SELECT COUNT(*) FROM plugin_tasks"), 0);
    assert!(!in_scope(&w.db.conn, P, w.in_a).unwrap());
}

#[test]
fn t_pscope_07_deleting_one_of_two_folders_keeps_the_other_selection() {
    // Arrange
    let mut w = world();
    set(&mut w.db.conn, &Scope::Folders(vec![w.fa, w.fb])).unwrap();

    // Act
    w.db.conn
        .execute("DELETE FROM managed_folders WHERE folder_id = ?1", [w.fa])
        .unwrap();

    // Assert
    assert_eq!(
        get_scope(&w.db.conn, P).unwrap(),
        Scope::Folders(vec![w.fb])
    );
}

#[test]
fn t_pscope_08_moving_an_asset_out_and_back_changes_membership_and_refeed_is_idempotent() {
    // Arrange: A 만 선택, in_a 의 작업이 이미 있다
    let mut w = world();
    set(&mut w.db.conn, &Scope::Folders(vec![w.fa])).unwrap();
    assert_eq!(feed(&mut w.db.conn, w.last_event), vec![w.in_a]);
    assert!(in_scope(&w.db.conn, P, w.in_a).unwrap());

    // Act 1: 폴더 B 로 이동 (스캐너는 revision 을 올리고 outbox upsert 를 남긴다)
    w.db.conn
        .execute(
            "UPDATE file_locations SET rel_path = 'b/1.jpg', path_key = 'b/1.jpg' WHERE asset_id = ?1",
            [w.in_a],
        )
        .unwrap();
    let moved = event(&w.db.conn, w.in_a);

    // Assert 1: 범위 밖 — 새 이벤트는 작업을 만들지 않는다
    assert!(!in_scope(&w.db.conn, P, w.in_a).unwrap());
    assert!(feed(&mut w.db.conn, moved).is_empty());

    // Act 2: 다시 A 로 이동 + 이벤트
    w.db.conn
        .execute(
            "UPDATE file_locations SET rel_path = 'a/1.jpg', path_key = 'a/1.jpg' WHERE asset_id = ?1",
            [w.in_a],
        )
        .unwrap();
    let back = event(&w.db.conn, w.in_a);
    w.db.conn
        .execute(
            "UPDATE plugin_tasks SET status = 'done', done_revision = target_revision",
            [],
        )
        .unwrap();
    w.db.conn
        .execute(
            "UPDATE media_assets SET revision = 2 WHERE asset_id = ?1",
            [w.in_a],
        )
        .unwrap();
    w.db.conn
        .execute(
            "UPDATE search_outbox SET revision = 2 WHERE event_id = ?1",
            [back],
        )
        .unwrap();

    // Assert 2: 범위 안으로 돌아오면 피드가 다시 대기로 만든다 — 같은 구간을 다시 줘도 행은 늘지 않는다
    assert!(in_scope(&w.db.conn, P, w.in_a).unwrap());
    assert_eq!(feed(&mut w.db.conn, back), vec![w.in_a]);
    assert_eq!(feed(&mut w.db.conn, back), vec![w.in_a]);
    assert_eq!(count(&w.db.conn, "SELECT COUNT(*) FROM plugin_tasks"), 1);
}

#[test]
fn t_pscope_09_close_out_of_scope_marks_done_and_keeps_existing_results() {
    // Arrange: 작업 1건(rev 3 대기) + 같은 플러그인의 KV
    let mut w = world();
    seed_task(&w.db.conn, P, "meta", w.in_a, 3, "pending");
    seed_kv(&w.db.conn, P, Some(w.in_a), "tag");
    let task: i64 =
        w.db.conn
            .query_row("SELECT task_id FROM plugin_tasks", [], |r| r.get(0))
            .unwrap();

    // Act
    let tx = w.db.conn.transaction().unwrap();
    let closed = close_out_of_scope(&tx, task, NOW).unwrap();
    let missing = close_out_of_scope(&tx, task + 100, NOW).unwrap();
    tx.commit().unwrap();

    // Assert
    let row: (String, i64, i64, String) =
        w.db.conn
            .query_row(
                "SELECT status, target_revision, done_revision, last_error FROM plugin_tasks",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
    assert_eq!((closed, missing), (true, false));
    assert_eq!(row, ("done".into(), 3, 3, "out_of_scope".into()));
    assert_eq!(
        count(&w.db.conn, "SELECT COUNT(*) FROM plugin_kv"),
        1,
        "결과는 그대로"
    );
}

#[test]
fn t_pscope_10_set_scope_rejects_empty_unknown_and_removing_folders_without_writing() {
    // Arrange: 폴더 A 는 정상, B 는 등록 해제 중(enabled = 0)
    let mut w = world();
    w.db.conn
        .execute(
            "UPDATE managed_folders SET enabled = 0 WHERE folder_id = ?1",
            [w.fb],
        )
        .unwrap();

    // Act / Assert
    assert!(matches!(
        set(&mut w.db.conn, &Scope::Folders(vec![])),
        Err(ScopeError::Empty)
    ));
    assert!(matches!(
        set(&mut w.db.conn, &Scope::Folders(vec![w.fa, 9_999])),
        Err(ScopeError::UnknownFolder)
    ));
    assert!(matches!(
        set(&mut w.db.conn, &Scope::Folders(vec![w.fa, w.fb])),
        Err(ScopeError::UnknownFolder)
    ));
    assert_eq!(
        count(&w.db.conn, "SELECT COUNT(*) FROM plugin_scopes")
            + count(&w.db.conn, "SELECT COUNT(*) FROM plugin_scope_folders")
            + count(&w.db.conn, "SELECT COUNT(*) FROM plugins"),
        0,
        "거부된 쓰기는 아무 행도 남기지 않는다(레지스트리 포함)"
    );
}

#[test]
fn t_pscope_11_set_scope_replaces_dedups_and_all_clears_while_reads_never_create_registry_rows() {
    // Arrange
    let mut w = world();
    assert_eq!(get_scope(&w.db.conn, "ghost").unwrap(), Scope::All);
    assert!(in_scope(&w.db.conn, "ghost", w.in_a).unwrap());
    assert_eq!(
        count(&w.db.conn, "SELECT COUNT(*) FROM plugins"),
        0,
        "읽기는 레지스트리를 만들지 않는다"
    );

    // Act / Assert: 중복·순서 무관, 교체
    set(&mut w.db.conn, &Scope::Folders(vec![w.fb, w.fa, w.fa])).unwrap();
    assert_eq!(
        get_scope(&w.db.conn, P).unwrap(),
        Scope::Folders(vec![w.fa, w.fb])
    );
    set(&mut w.db.conn, &Scope::Folders(vec![w.fb])).unwrap();
    assert_eq!(
        get_scope(&w.db.conn, P).unwrap(),
        Scope::Folders(vec![w.fb])
    );
    set(&mut w.db.conn, &Scope::All).unwrap();
    assert_eq!(get_scope(&w.db.conn, P).unwrap(), Scope::All);
    assert_eq!(
        count(&w.db.conn, "SELECT COUNT(*) FROM plugin_scope_folders"),
        0
    );
    set(&mut w.db.conn, &Scope::All).unwrap(); // 행이 없어도 멱등
}

#[test]
fn t_pscope_12_scope_queries_use_the_active_location_index_without_full_scans() {
    // Arrange
    let db = migrated_db();
    let plan = |sql: &str| -> String {
        let mut stmt = db
            .conn
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap();
        let binds = (1..=9)
            .rev()
            .find(|n| sql.contains(&format!("?{n}")))
            .unwrap_or(0);
        let rows: Vec<String> = stmt
            .query_map(
                rusqlite::params_from_iter(std::iter::repeat_n(1i64, binds)),
                |r| r.get::<_, String>(3),
            )
            .unwrap()
            .map(Result::unwrap)
            .collect();
        rows.join(" | ")
    };

    // Act / Assert: 자산마다 활성 위치를 부분 유니크 인덱스로 찾고, 어떤 큰 표도 전체 훑지 않는다
    for (name, sql) in [
        ("FEED_SQL", FEED_SQL),
        ("RUN_ALL_SQL", RUN_ALL_SQL),
        ("IN_SCOPE_SQL", IN_SCOPE_SQL),
    ] {
        let p = plan(sql);
        assert!(
            p.contains("file_locations") && p.contains("uq_file_locations_active_asset"),
            "{name}: {p}"
        );
        for big in [
            "file_locations",
            "media_assets",
            "search_outbox",
            "plugin_tasks",
        ] {
            assert!(
                !p.contains(&format!("SCAN {big}")),
                "{name} full scan {big}: {p}"
            );
            assert!(!p.contains("SCAN l"), "{name} full scan l: {p}");
        }
    }
    let feed = plan(FEED_SQL);
    assert!(
        feed.contains("o USING INTEGER PRIMARY KEY (rowid>"),
        "피드는 여전히 outbox 구간 탐색: {feed}"
    );
    let all = plan(RUN_ALL_SQL);
    assert!(all.contains("idx_media_assets_type_status"), "{all}");
}

#[test]
fn t_pscope_13_purging_an_uninstalled_plugin_removes_scope_rows_and_keeps_installed_ones() {
    // Arrange: P(미설치)·Q(설치됨) 모두 폴더 범위. P 에는 범위 행만 있다(KV·작업 없음)
    let mut w = world();
    set(&mut w.db.conn, &Scope::Folders(vec![w.fa])).unwrap();
    let tx = w.db.conn.transaction().unwrap();
    set_scope(&tx, "com.example.q", &Scope::Folders(vec![w.fa, w.fb]), NOW).unwrap();
    tx.commit().unwrap();
    let installed: BTreeSet<String> = ["com.example.q".to_owned()].into();

    // Act
    let removed = purge_uninstalled(&w.db.conn, &installed).unwrap();

    // Assert: P 의 범위 행 2개(범위 1 + 폴더 1)만 사라진다
    assert_eq!(removed, 2);
    assert_eq!(get_scope(&w.db.conn, P).unwrap(), Scope::All);
    assert_eq!(
        get_scope(&w.db.conn, "com.example.q").unwrap(),
        Scope::Folders(vec![w.fa, w.fb])
    );
    assert_eq!(
        purge_uninstalled(&w.db.conn, &installed).unwrap(),
        0,
        "멱등"
    );
    // 레지스트리 행은 지우지 않는다
    assert_eq!(
        count(
            &w.db.conn,
            "SELECT COUNT(*) FROM plugins WHERE plugin_id = 'com.example.scoped'"
        ),
        1
    );
}

#[test]
fn t_pscope_14_delete_plugin_batch_removes_scope_rows_but_not_other_plugins_or_folders() {
    // Arrange
    let mut w = world();
    set(&mut w.db.conn, &Scope::Folders(vec![w.fa])).unwrap();
    let tx = w.db.conn.transaction().unwrap();
    set_scope(&tx, "com.example.other", &Scope::Folders(vec![w.fb]), NOW).unwrap();
    tx.commit().unwrap();

    // Act
    let n = delete_plugin_batch(&w.db.conn, P, 10).unwrap();
    let again = delete_plugin_batch(&w.db.conn, P, 10).unwrap();

    // Assert
    assert_eq!((n, again), (2, 0));
    assert_eq!(get_scope(&w.db.conn, P).unwrap(), Scope::All);
    assert_eq!(
        get_scope(&w.db.conn, "com.example.other").unwrap(),
        Scope::Folders(vec![w.fb])
    );
    assert_eq!(
        count(&w.db.conn, "SELECT COUNT(*) FROM managed_folders"),
        2,
        "관리 폴더는 그대로"
    );
}

#[test]
fn t_pscope_15_purge_on_a_v33_database_without_scope_tables_still_works() {
    // Arrange: V33 까지만 적용된 DB (복원된 구 백업) — 범위 표 없음, KV 만 있다
    let dir = TempDir::new().unwrap();
    let mut conn = open(&dir.path().join("mam.sqlite")).unwrap();
    let upto33: Vec<_> = shipped_migrations()
        .into_iter()
        .filter(|m| m.version() <= 33)
        .collect();
    migrate_with(&mut conn, &upto33, &dir.path().join("bk"), &FixedClock(T0)).unwrap();
    let a = insert_asset(&conn);
    seed_kv(&conn, "com.example.old", Some(a), "k");

    // Act
    let removed = purge_uninstalled(&conn, &BTreeSet::new()).unwrap();

    // Assert
    assert_eq!(removed, 1);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM plugin_kv"), 0);
}

#[test]
fn t_pscope_16_v34_tables_are_strict_and_reject_bad_mode_and_dangling_folder() {
    // Arrange
    let w = world();
    let c = &w.db.conn;
    let pr = mam_db::plugin_registry::ensure(c, P).unwrap();

    // Act / Assert
    assert!(
        c.execute(
            "INSERT INTO plugin_scopes (plugin_ref, mode, updated_at) VALUES (?1, 'everything', 0)",
            [pr]
        )
        .is_err(),
        "mode CHECK"
    );
    assert!(
        c.execute(
            "INSERT INTO plugin_scope_folders (plugin_ref, folder_id) VALUES (?1, ?2)",
            [pr, w.fa]
        )
        .is_err(),
        "범위 행 없이 폴더 행 불가(FK)"
    );
    c.execute(
        "INSERT INTO plugin_scopes (plugin_ref, mode, updated_at) VALUES (?1, 'folders', 0)",
        [pr],
    )
    .unwrap();
    assert!(
        c.execute(
            "INSERT INTO plugin_scope_folders (plugin_ref, folder_id) VALUES (?1, 9999)",
            [pr]
        )
        .is_err(),
        "없는 폴더(FK)"
    );
}
