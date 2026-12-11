//! TMDB 삭제 경로 (T-tmdb-db-04, 12, 13) — 제거 배치·동의 철회·캐시 비우기·상태 집계.
//!
//! 분류: Business rule (철회는 자동 연결만 지우고 사용자 고정·번호는 유지, 다른 플러그인 불변, 이미지 id 반환) /
//! Boundary (배치 1건씩 반복, V37 스키마 건너뜀) / Happy. 실제 SQLite.

use std::collections::BTreeSet;

use crate::common::{migrated_db, seed_kv};
use crate::tmdb_support::{HEX_A, HEX_B, counts, db_upto, ids, n, seed_all};
use mam_db::plugin_data::{data_plugin_ids, delete_plugin_batch, purge_uninstalled_with};
use mam_db::plugin_registry::lookup;
use mam_db::tmdb::{cache_counts, clear_cache_batch, revoke_batch, tables_exist};

const A: &str = "com.example.a";
const B: &str = "com.example.b";

#[test]
fn t_tmdb_db_04_delete_plugin_batch_clears_tmdb_tables_of_that_plugin_only() {
    // Arrange: 두 플러그인에 모든 표 채움
    let db = migrated_db();
    let c = &db.conn;
    seed_all(c, A, "alpha");
    seed_all(c, B, "beta");
    let (pa, pb) = (
        lookup(c, A).unwrap().unwrap(),
        lookup(c, B).unwrap().unwrap(),
    );
    assert_eq!(counts(c, pa), [1, 1, 1, 2, 1, 1, 1]);
    let b_before = counts(c, pb);

    // Act: 배치 크기 1 로 반복 (여러 표가 같은 배치에서 줄어든다)
    let mut rounds = 0;
    while delete_plugin_batch(c, A, 1).unwrap() > 0 {
        rounds += 1;
        assert!(rounds < 50, "must terminate");
    }

    // Assert: A 의 TMDB 행(이미지 tmdb 행 포함) 0, B 불변, 다른 원천 이미지도 A 는 함께 지워짐(플러그인 전체 삭제)
    assert_eq!(counts(c, pa), [0; 7]);
    assert_eq!(
        n(
            c,
            &format!("SELECT COUNT(*) FROM plugin_images WHERE plugin_ref = {pa}")
        ),
        0
    );
    assert_eq!(counts(c, pb), b_before);
    assert!(rounds >= 2, "batch limit applies per table");
}

#[test]
fn t_tmdb_db_04b_probe_finds_plugins_with_only_tmdb_rows_and_purge_removes_uninstalled() {
    // Arrange: A 는 요청 행만, B 는 시즌 번호 행만 가진다 (캐시·연결 없음) — 탐침이 모든 표를 봐야 한다
    let db = migrated_db();
    let c = &db.conn;
    let (pa, _) = ids(c, A, "tv");
    let (pb, vb) = ids(c, B, "tv");
    ids(c, "com.example.empty", "tv");
    c.execute("INSERT INTO tmdb_requests VALUES (?1, 's1:tv:x', 'search', '{}', 'queued', NULL, 50, 0, 0, NULL, 0, 0)", [pa]).unwrap();
    c.execute(
        "INSERT INTO tmdb_season_refs VALUES (?1, ?2, 'k', 1, 0)",
        (pb, vb),
    )
    .unwrap();

    // Act
    let found = data_plugin_ids(c).unwrap();

    // Assert
    assert_eq!(found, BTreeSet::from([A.to_string(), B.to_string()]));
    seed_kv(c, "com.example.kvonly", None, "k"); // 설치된 플러그인(B) 은 남기고 A 만 정리
    let installed = BTreeSet::from([B.to_string(), "com.example.kvonly".to_string()]);
    assert!(purge_uninstalled_with(c, &installed, 1).unwrap() >= 1);
    assert_eq!(counts(c, pa), [0; 7]);
    assert_eq!(counts(c, pb)[4], 1, "installed plugin keeps data");
}

#[test]
fn t_tmdb_db_04c_v37_schema_db_skips_tmdb_tables_without_error() {
    // Arrange: V37 DB — TMDB 표가 없다 (복원 DB 가 마이그레이션 전일 때)
    let db = db_upto(37);
    let c = &db.conn;
    seed_kv(c, A, None, "g");
    assert!(!tables_exist(c).unwrap());

    // Act
    let found = data_plugin_ids(c).unwrap();
    let first = delete_plugin_batch(c, A, 10).unwrap();
    let second = delete_plugin_batch(c, A, 10).unwrap();

    // Assert: 오류 없이 KV 만 지우고 끝난다
    assert_eq!(found, BTreeSet::from([A.to_string()]));
    assert_eq!((first, second), (1, 0));
}

#[test]
fn t_tmdb_db_12_revoke_deletes_cache_requests_waiters_auto_links_and_tmdb_images_only() {
    // Arrange
    let db = migrated_db();
    let c = &db.conn;
    seed_all(c, A, "alpha");
    seed_all(c, B, "beta");
    let (pa, pb) = (
        lookup(c, A).unwrap().unwrap(),
        lookup(c, B).unwrap().unwrap(),
    );
    let b_before = counts(c, pb);

    // Act: 배치 1건씩 0 이 될 때까지 (호출자는 반환된 image id 로 파일을 지운다)
    let mut image_ids = Vec::new();
    loop {
        let batch = revoke_batch(c, pa, 1).unwrap();
        if batch.rows == 0 {
            break;
        }
        image_ids.extend(batch.image_ids);
    }

    // Assert: 철회 대상 0, 사용자 고정 연결(1)·시즌(1)·회차(1)·다른 원천 이미지는 유지, tmdb 이미지 id 가 돌아온다
    assert_eq!(counts(c, pa), [0, 0, 0, 1, 1, 1, 0]);
    let kept = c
        .query_row(
            &format!("SELECT origin FROM tmdb_links WHERE plugin_ref = {pa}"),
            [],
            |r| r.get::<_, String>(0),
        )
        .unwrap();
    assert_eq!(kept, "user");
    assert_eq!(image_ids, [HEX_A]);
    assert_eq!(
        n(
            c,
            &format!(
                "SELECT COUNT(*) FROM plugin_images WHERE plugin_ref = {pa} AND image_id = '{HEX_B}'"
            )
        ),
        1
    );
    assert_eq!(counts(c, pb), b_before, "other plugin untouched");
    // 멱등: 다시 호출해도 0
    let again = revoke_batch(c, pa, 10).unwrap();
    assert_eq!((again.rows, again.image_ids.len()), (0, 0));
}

#[test]
fn t_tmdb_db_13_clear_cache_keeps_links_numbers_requests_and_waiters_and_status_counts() {
    // Arrange
    let db = migrated_db();
    let c = &db.conn;
    seed_all(c, A, "alpha");
    let pa = lookup(c, A).unwrap().unwrap();
    let counts_before = cache_counts(c, pa).unwrap();
    assert_eq!(
        (
            counts_before.entries,
            counts_before.images,
            counts_before.image_bytes
        ),
        (1, 1, 10)
    );
    assert_eq!(cache_counts(c, 999).unwrap().entries, 0);

    // Act
    let mut ids_out = Vec::new();
    let mut total = 0;
    loop {
        let b = clear_cache_batch(c, pa, 1).unwrap();
        if b.rows == 0 {
            break;
        }
        total += b.rows;
        ids_out.extend(b.image_ids);
    }

    // Assert: 캐시 1 + tmdb 이미지 1 만 지운다
    assert_eq!(total, 2);
    assert_eq!(ids_out, [HEX_A]);
    assert_eq!(counts(c, pa), [0, 1, 1, 2, 1, 1, 0]);
    let after = cache_counts(c, pa).unwrap();
    assert_eq!((after.entries, after.images, after.image_bytes), (0, 0, 0));
}
