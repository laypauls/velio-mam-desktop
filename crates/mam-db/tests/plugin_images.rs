//! 플러그인 이미지 표 (V36 `plugin_images`) — 마이그레이션·제약·질의 계획·정리 연동·사용 시각 (T-pimage-19..22).
//!
//! 분류: Happy (업그레이드·정리) / Validation (CHECK·UNIQUE·FK 위반) / Business rule (V35 스키마 건너뜀·1시간 단위 갱신) /
//! Performance 계약 (EXPLAIN QUERY PLAN — SCAN 금지). 실제 SQLite 에 마이그레이션을 적용해 쓴다.

use crate::common;

use std::collections::BTreeSet;

use common::{FixedClock, T0, TestDb, count, migrated_db, seed_kv, shipped_migrations};
use mam_db::plugin_data::{data_plugin_ids, delete_plugin_batch, purge_uninstalled};
use mam_db::plugin_images::{self as pi, NewImage};
use mam_db::plugin_registry::{ensure, lookup};
use mam_db::plugin_settings::{self, ALL_PREFIXES, SETTINGS_APPLIED};
use mam_db::{latest_version, migrate, migrate_with, open};
use rusqlite::Connection;
use tempfile::TempDir;

const A: &str = "com.example.a";
const B: &str = "com.example.b";
const HEX_A: &str = "0123456789abcdef0123456789abcdef";
const HEX_B: &str = "fedcba9876543210fedcba9876543210";

fn img<'a>(image_id: &'a str, source_ref: &'a str) -> NewImage<'a> {
    NewImage {
        image_id,
        source: "tmdb",
        source_ref,
        bytes: 1_000,
        width: 342,
        height: 513,
        fetched_at: T0,
    }
}

/// 마이그레이션을 `upto` 까지만 적용한 DB
fn db_upto(upto: i32) -> TestDb {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("mam.sqlite");
    let backup_dir = dir.path().join("backups");
    let mut conn = open(&db_path).unwrap();
    let ms: Vec<_> = shipped_migrations()
        .into_iter()
        .filter(|m| m.version() <= upto)
        .collect();
    migrate_with(&mut conn, &ms, &backup_dir, &FixedClock(T0)).unwrap();
    TestDb {
        dir,
        db_path,
        backup_dir,
        conn,
    }
}

/// 위치 매개변수 `?N` 의 최대 N 만큼 값을 묶어 EXPLAIN QUERY PLAN 상세를 모은다
fn plan(conn: &Connection, sql: &str) -> Vec<String> {
    let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
    let binds = sql
        .match_indices('?')
        .filter_map(|(i, _)| {
            let digits: String = sql[i + 1..]
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            digits.parse::<usize>().ok()
        })
        .max()
        .unwrap();
    stmt.query_map(
        rusqlite::params_from_iter(std::iter::repeat_n(1i64, binds)),
        |r| r.get::<_, String>(3),
    )
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

fn dump(conn: &Connection, table: &str) -> Vec<String> {
    let mut stmt = conn.prepare(&format!("SELECT * FROM {table}")).unwrap();
    let n = stmt.column_count();
    stmt.query_map([], |r| {
        Ok((0..n)
            .map(|i| format!("{:?}", r.get_ref(i).unwrap()))
            .collect::<Vec<_>>()
            .join("|"))
    })
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

#[test]
fn t_pimage_19_v36_upgrades_empty_and_v35_data_dbs_keeping_rows_and_rejects_bad_values() {
    // Arrange: V35 DB 에 기존 플러그인 행
    let mut db = db_upto(35);
    let asset = common::insert_asset(&db.conn);
    seed_kv(&db.conn, A, Some(asset), "k");
    seed_kv(&db.conn, A, None, "g");
    let (kv_before, reg_before) = (dump(&db.conn, "plugin_kv"), dump(&db.conn, "plugins"));
    assert_eq!(common::applied_versions(&db.conn).last(), Some(&35));

    // Act
    let report = migrate(&mut db.conn, &db.backup_dir, &FixedClock(T0 + 1)).unwrap();

    // Assert: V36·V37·V38 적용, 기존 행 불변, STRICT·WITHOUT ROWID, FK 위반 0
    assert_eq!(report.applied, vec![36, 37, 38, 39, 40, 41]);
    assert_eq!(latest_version(), 41);
    assert_eq!(dump(&db.conn, "plugin_kv"), kv_before);
    assert_eq!(dump(&db.conn, "plugins"), reg_before);
    let (strict, without_rowid): (bool, bool) = db
        .conn
        .query_row(
            "SELECT strict, wr FROM pragma_table_list('plugin_images')",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert!(strict && without_rowid);
    assert_eq!(count(&db.conn, "SELECT COUNT(*) FROM plugin_images"), 0);
    assert_eq!(
        count(&db.conn, "SELECT COUNT(*) FROM pragma_foreign_key_check"),
        0
    );
    // 빈 DB 에서도 같은 스키마 (재적용은 멱등)
    let mut fresh = migrated_db();
    assert!(
        migrate(&mut fresh.conn, &fresh.backup_dir, &FixedClock(T0 + 2))
            .unwrap()
            .applied
            .is_empty()
    );

    // Validation: 정상 행 1건 + 제약 위반 거부
    let c = &db.conn;
    let pr = ensure(c, A).unwrap();
    pi::insert(c, pr, &img(HEX_A, "a.png")).unwrap();
    let raw = |image_id: &str,
               source: &str,
               w: i64,
               h: i64,
               bytes: i64,
               sref: &str,
               plugin_ref: i64| {
        c.execute(
            "INSERT INTO plugin_images (plugin_ref, image_id, source, source_ref, bytes, width, height, fetched_at, last_used_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, 0)",
            rusqlite::params![plugin_ref, image_id, source, sref, bytes, w, h],
        )
    };
    let upper = HEX_B.to_uppercase();
    let long33 = format!("{HEX_B}0");
    let short31 = &HEX_B[..31];
    let cases: Vec<(&str, rusqlite::Result<usize>)> = vec![
        ("uppercase hex", raw(&upper, "tmdb", 1, 1, 1, "x", pr)),
        ("33 chars", raw(&long33, "tmdb", 1, 1, 1, "x", pr)),
        ("31 chars", raw(short31, "tmdb", 1, 1, 1, "x", pr)),
        ("non-hex", raw(&"g".repeat(32), "tmdb", 1, 1, 1, "x", pr)),
        ("source uppercase", raw(HEX_B, "Tmdb", 1, 1, 1, "x", pr)),
        ("source digit first", raw(HEX_B, "1tmdb", 1, 1, 1, "x", pr)),
        ("source empty", raw(HEX_B, "", 1, 1, 1, "x", pr)),
        (
            "source 33 chars",
            raw(HEX_B, &"a".repeat(33), 1, 1, 1, "x", pr),
        ),
        ("source underscore", raw(HEX_B, "a_b", 1, 1, 1, "x", pr)),
        ("width 0", raw(HEX_B, "tmdb", 0, 1, 1, "x", pr)),
        ("width 4097", raw(HEX_B, "tmdb", 4097, 1, 1, "x", pr)),
        ("height 0", raw(HEX_B, "tmdb", 1, 0, 1, "x", pr)),
        ("height 4097", raw(HEX_B, "tmdb", 1, 4097, 1, "x", pr)),
        ("bytes 0", raw(HEX_B, "tmdb", 1, 1, 0, "x", pr)),
        ("source_ref empty", raw(HEX_B, "tmdb", 1, 1, 1, "", pr)),
        (
            "source_ref 513",
            raw(HEX_B, "tmdb", 1, 1, 1, &"r".repeat(513), pr),
        ),
        ("duplicate pk", raw(HEX_A, "tmdb", 1, 1, 1, "other", pr)),
        (
            "duplicate source_ref",
            raw(HEX_B, "tmdb", 1, 1, 1, "a.png", pr),
        ),
        (
            "unknown plugin_ref (FK)",
            raw(HEX_B, "tmdb", 1, 1, 1, "x", 9_999),
        ),
    ];
    for (name, res) in cases {
        assert!(res.is_err(), "{name} must be rejected");
    }
    // 경계값은 허용 — width/height 4096, source 32자·숫자·하이픈, source_ref 512자
    raw(
        HEX_B,
        &format!("a-9{}", "z".repeat(29)),
        4096,
        4096,
        1,
        &"r".repeat(512),
        pr,
    )
    .unwrap();
    assert_eq!(count(c, "SELECT COUNT(*) FROM plugin_images"), 2);
}

#[test]
fn t_pimage_20_image_queries_use_their_indexes_without_full_scans() {
    // Arrange
    let db = migrated_db();
    let c = &db.conn;
    let cases: &[(&str, &str, bool)] = &[
        (pi::SERVE_SQL, "sqlite_autoindex_plugins_1", false),
        (pi::FIND_BY_SOURCE_SQL, "uq_plugin_images_source", false),
        (pi::FIND_BY_ID_SQL, "PRIMARY KEY", false),
        (pi::USAGE_SQL, "plugin_ref=?", false),
        (pi::LRU_VICTIMS_SQL, "idx_plugin_images_lru", true),
        (pi::TOUCH_SQL, "PRIMARY KEY", false),
        (pi::HAS_IMAGES_SQL, "plugin_ref=?", false),
        (pi::DELETE_IMAGES_SQL, "plugin_ref=?", false),
        (pi::LIST_IDS_SQL, "plugin_ref=?", false),
        (pi::DELETE_ONE_SQL, "PRIMARY KEY", false),
    ];

    for (sql, index, no_sort) in cases {
        // Act
        let details = plan(c, sql);
        let joined = details.join(" | ");

        // Assert
        assert!(
            details
                .iter()
                .any(|d| d.starts_with("SEARCH") && d.contains(index)),
            "expected SEARCH using {index} for `{sql}`, got: {joined}"
        );
        assert!(
            !details.iter().any(|d| d.starts_with("SCAN")),
            "full scan for `{sql}`: {joined}"
        );
        if *no_sort {
            assert!(!joined.contains("TEMP B-TREE"), "temp b-tree: {joined}");
        }
    }
    // 서빙 질의는 plugin_images 도 PK 로 찾는다
    let serve = plan(c, pi::SERVE_SQL).join(" | ");
    assert!(
        serve.contains("SEARCH i USING PRIMARY KEY (plugin_ref=? AND image_id=?)"),
        "{serve}"
    );
    for (sql, _, _) in cases {
        println!("EQP {sql:?}: {:?}", plan(c, sql));
    }
}

#[test]
fn t_pimage_21_plugin_data_cleanup_covers_image_only_plugins_and_skips_v35_schemas() {
    // Arrange: A = 이미지 3 행뿐, B = 이미지 + KV
    let db = migrated_db();
    let c = &db.conn;
    let (a, b) = (ensure(c, A).unwrap(), ensure(c, B).unwrap());
    let ids: Vec<String> = (0..3).map(|i| format!("{i:032x}")).collect();
    for (i, id) in ids.iter().enumerate() {
        pi::insert(c, a, &img(id, &format!("r{i}.png"))).unwrap();
    }
    pi::insert(c, b, &img(HEX_A, "b.png")).unwrap();
    seed_kv(c, B, None, "k");

    // Act / Assert: 이미지만 있는 플러그인도 데이터 소유자로 잡힌다
    assert_eq!(
        data_plugin_ids(c).unwrap(),
        BTreeSet::from([A.to_owned(), B.to_owned()])
    );
    // 작은 배치 반복 — 배치마다 최대 2행
    let mut rounds = 0;
    loop {
        let n = delete_plugin_batch(c, A, 2).unwrap();
        if n == 0 {
            break;
        }
        assert!(n <= 2, "batch limit exceeded: {n}");
        rounds += 1;
    }
    assert_eq!(rounds, 2, "3 rows with batch 2");
    assert_eq!(
        count(
            c,
            "SELECT COUNT(*) FROM plugin_images WHERE plugin_ref = (SELECT plugin_ref FROM plugins WHERE plugin_id = 'com.example.a')"
        ),
        0
    );
    assert_eq!(
        pi::usage(c, b).unwrap(),
        (1_000, 1),
        "다른 플러그인 행은 유지"
    );
    // 레지스트리 행은 지우지 않는다
    assert_eq!(lookup(c, A).unwrap(), Some(a));

    // purge_uninstalled: 설치 안 된 B 의 이미지·KV 모두 삭제
    let removed = purge_uninstalled(c, &BTreeSet::new()).unwrap();
    assert_eq!(removed, 2);
    assert!(data_plugin_ids(c).unwrap().is_empty());
    assert_eq!(count(c, "SELECT COUNT(*) FROM plugin_images"), 0);

    // 설치된 플러그인의 이미지는 purge 대상이 아니다
    pi::insert(c, a, &img(HEX_A, "again.png")).unwrap();
    assert_eq!(
        purge_uninstalled(c, &BTreeSet::from([A.to_owned()])).unwrap(),
        0
    );
    assert!(pi::has_images(c, a).unwrap());

    // V35 스키마 DB: 표가 없어도 질의가 실패하지 않고 건너뛴다
    let v35 = db_upto(35);
    assert!(!pi::images_table_exists(&v35.conn).unwrap());
    seed_kv(&v35.conn, A, None, "k");
    assert_eq!(
        data_plugin_ids(&v35.conn).unwrap(),
        BTreeSet::from([A.to_owned()])
    );
    assert_eq!(delete_plugin_batch(&v35.conn, A, 10).unwrap(), 1);
    assert_eq!(purge_uninstalled(&v35.conn, &BTreeSet::new()).unwrap(), 0);
    assert!(pi::images_table_exists(&db.conn).unwrap());
}

#[test]
fn t_pimage_22_touch_batch_updates_at_most_once_per_hour_and_only_own_rows() {
    // Arrange
    let db = migrated_db();
    let c = &db.conn;
    let pr = ensure(c, A).unwrap();
    let other = ensure(c, B).unwrap();
    pi::insert(c, pr, &img(HEX_A, "a.png")).unwrap();
    pi::insert(c, other, &img(HEX_A, "a.png")).unwrap();
    let hour = pi::TOUCH_GRANULARITY_MS;
    let last = |plugin_ref: i64| {
        pi::find_by_id(c, plugin_ref, HEX_A)
            .unwrap()
            .unwrap()
            .last_used_at
    };

    // Act / Assert: 같은 시간 안 재기록은 0행
    assert_eq!(pi::touch_batch(c, A, HEX_A, T0 + hour - 1).unwrap(), 0);
    assert_eq!(last(pr), T0);
    assert_eq!(
        pi::touch_batch(c, A, HEX_A, T0 + hour).unwrap(),
        0,
        "정확히 1시간은 아직"
    );
    // 1시간을 넘기면 1행 갱신 (다른 플러그인의 같은 image_id 는 건드리지 않는다)
    assert_eq!(pi::touch_batch(c, A, HEX_A, T0 + hour + 1).unwrap(), 1);
    assert_eq!(last(pr), T0 + hour + 1);
    assert_eq!(last(other), T0);
    // 직후 재기록·이전 시각 기록은 0행 (시각이 거꾸로 가지 않는다)
    assert_eq!(pi::touch_batch(c, A, HEX_A, T0 + hour + 2).unwrap(), 0);
    assert_eq!(pi::touch_batch(c, A, HEX_A, T0).unwrap(), 0);
    assert_eq!(last(pr), T0 + hour + 1);
    // 없는 플러그인·없는 이미지는 0행 (레지스트리 행도 만들지 않는다)
    assert_eq!(
        pi::touch_batch(c, "com.example.none", HEX_A, T0 + 9 * hour).unwrap(),
        0
    );
    assert_eq!(pi::touch_batch(c, A, HEX_B, T0 + 9 * hour).unwrap(), 0);
    assert_eq!(lookup(c, "com.example.none").unwrap(), None);
}

#[test]
fn t_pimage_23_queries_roundtrip_serve_usage_lru_and_source_replacement() {
    // Arrange
    let db = migrated_db();
    let c = &db.conn;
    let pr = ensure(c, A).unwrap();
    let other = ensure(c, B).unwrap();
    let mut old = img(HEX_A, "a.png");
    old.bytes = 10;
    let mut newer = img(HEX_B, "b.png");
    newer.bytes = 20;
    newer.fetched_at = T0 + 5;
    pi::insert(c, pr, &old).unwrap();
    pi::insert(c, pr, &newer).unwrap();

    // Act / Assert
    assert_eq!(pi::serve_bytes(c, A, HEX_A).unwrap(), Some(10));
    assert_eq!(
        pi::serve_bytes(c, B, HEX_A).unwrap(),
        None,
        "다른 플러그인의 image_id 는 행 없음"
    );
    assert_eq!(pi::serve_bytes(c, "com.example.none", HEX_A).unwrap(), None);
    assert_eq!(pi::usage(c, pr).unwrap(), (30, 2));
    assert_eq!(pi::usage(c, other).unwrap(), (0, 0));
    assert_eq!(
        pi::lru_victims(c, pr, "zz", 10).unwrap(),
        vec![(HEX_A.to_owned(), 10), (HEX_B.to_owned(), 20)]
    );
    assert_eq!(
        pi::lru_victims(c, pr, HEX_A, 10).unwrap(),
        vec![(HEX_B.to_owned(), 20)],
        "exclude 는 제외"
    );
    assert_eq!(pi::lru_victims(c, pr, "zz", 1).unwrap().len(), 1);
    assert_eq!(
        pi::find_by_source(c, pr, "tmdb", "b.png")
            .unwrap()
            .unwrap()
            .image_id,
        HEX_B
    );
    assert_eq!(pi::list_ids(c, pr).unwrap().len(), 2);
    assert!(pi::delete(c, pr, HEX_A).unwrap());
    assert!(!pi::delete(c, pr, HEX_A).unwrap());
    assert_eq!(pi::usage(c, pr).unwrap(), (20, 1));
}

#[test]
fn t_pimage_24_settings_applied_key_is_one_of_the_removable_prefixes() {
    // Arrange
    let db = migrated_db();
    let c = &db.conn;
    plugin_settings::put(c, SETTINGS_APPLIED, A, "abc").unwrap();
    plugin_settings::put(c, SETTINGS_APPLIED, B, "def").unwrap();

    // Act
    plugin_settings::delete_plugin(c, A).unwrap();

    // Assert: 9개 접두어 중 하나이고, 제거 시 함께 지워진다(다른 플러그인은 유지)
    assert_eq!(SETTINGS_APPLIED, "plugin_settings_applied");
    assert_eq!(ALL_PREFIXES.len(), 9);
    assert!(ALL_PREFIXES.contains(&SETTINGS_APPLIED));
    assert_eq!(plugin_settings::get(c, SETTINGS_APPLIED, A).unwrap(), None);
    assert_eq!(
        plugin_settings::get(c, SETTINGS_APPLIED, B)
            .unwrap()
            .as_deref(),
        Some("def")
    );
}
