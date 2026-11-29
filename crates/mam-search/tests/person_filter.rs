//! T-face-89 ~ 92 - 인물 id 색인·필터 (실제 SQLite 마이그레이션 + 임시 Tantivy). mam-core 는 mam-search 의 의존자라
//! 쓰기 규칙(인물 지정 변경 + revision 증가 + Outbox 한 트랜잭션)은 SQL 로 모사한다.
//! 분류: Happy (AND 필터) / Concurrency (증분 = 재구축) / Business rule (이름 비색인·빈 필터 = 필터 없음) / Time (분석기 버전 -> 재구축).

use crate::common;

use common::small;
use mam_db::Clock;
use mam_search::coordinator::{CoordRequest, Direction, SortSpec};
use mam_search::sync::{RebuildReason, SyncConfig, SyncWorker};
use mam_search::{FilenameStrategy, Filters, IndexOptions, SearchIndex};
use rusqlite::{Connection, params};
use tempfile::{TempDir, tempdir};

struct LateClock;
impl Clock for LateClock {
    fn now_ms(&self) -> i64 {
        1_000_000
    }
}

struct Env {
    tmp: TempDir,
    conn: Connection,
}

impl Env {
    fn new() -> Self {
        let tmp = tempdir().unwrap();
        let mut conn = mam_db::open(&tmp.path().join("t.db")).unwrap();
        mam_db::migrate(&mut conn, &tmp.path().join("backups"), &mam_db::SystemClock).unwrap();
        conn.execute(
            "INSERT INTO volumes (volume_id, kind, volume_key, last_seen_at) VALUES (1, 'fixed', 'v1', 0)",
            [],
        )
        .unwrap();
        Self { tmp, conn }
    }

    fn dir(&self, name: &str) -> std::path::PathBuf {
        self.tmp.path().join(name)
    }

    fn worker(&self, name: &str) -> SyncWorker {
        let dir = self.dir(name);
        let index = SearchIndex::open_or_create(&dir, small(IndexOptions::all())).unwrap();
        SyncWorker::new(
            index,
            &dir,
            small(IndexOptions::all()),
            SyncConfig::default(),
        )
    }

    fn asset(&self, name: &str) -> u64 {
        let tx = self.conn.unchecked_transaction().unwrap();
        tx.execute(
            "INSERT INTO media_assets (media_type, file_size, modified_at, created_at, updated_at)
             VALUES ('image', 1, 0, 0, 0)",
            [],
        )
        .unwrap();
        let id = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO file_locations (asset_id, volume_id, rel_path, path_key, last_seen_at)
             VALUES (?1, 1, ?2, lower(?2), 0)",
            params![id, name],
        )
        .unwrap();
        outbox(&tx, id, 1);
        tx.commit().unwrap();
        id as u64
    }

    fn person(&self, name: &str) -> i64 {
        self.conn
            .execute(
                "INSERT INTO persons (name, face_count, asset_count, created_at, updated_at) VALUES (?1, 1, 1, 0, 0)",
                [name],
            )
            .unwrap();
        self.conn.last_insert_rowid()
    }

    /// 얼굴을 한 자산·인물에 두거나(`Some`) 인물을 뺀다(`None`) + revision 증가 + Outbox — 한 트랜잭션
    fn assign(&self, asset: u64, person: Option<i64>, face_id: i64) {
        let tx = self.conn.unchecked_transaction().unwrap();
        tx.execute(
            "INSERT INTO faces (face_id, asset_id, bbox_x, bbox_y, bbox_w, bbox_h, det_score, quality, model_id,
                                model_version, dimension, raw_offset, person_id, created_at)
             VALUES (?1, ?2, 0, 0, 1, 1, 1, 1, 'm', '1', 8, 0, ?3, 0)
             ON CONFLICT (face_id) DO UPDATE SET person_id = excluded.person_id",
            params![face_id, asset as i64, person],
        )
        .unwrap();
        tx.execute(
            "UPDATE media_assets SET revision = revision + 1 WHERE asset_id = ?1",
            [asset as i64],
        )
        .unwrap();
        let rev: i64 = tx
            .query_row(
                "SELECT revision FROM media_assets WHERE asset_id = ?1",
                [asset as i64],
                |r| r.get(0),
            )
            .unwrap();
        outbox(&tx, asset as i64, rev);
        tx.commit().unwrap();
    }
}

fn outbox(conn: &Connection, asset_id: i64, revision: i64) {
    conn.execute(
        "INSERT INTO search_outbox (asset_id, revision, event_type, priority, created_at)
         VALUES (?1, ?2, 'upsert', 0, 1000)",
        params![asset_id, revision],
    )
    .unwrap();
}

fn with_persons(w: &SyncWorker, ids: &[u64]) -> Vec<u64> {
    let mut v = w
        .search_handle()
        .filtered_asset_ids(&Filters {
            person_ids: ids.to_vec(),
            ..Filters::default()
        })
        .unwrap();
    v.sort_unstable();
    v
}

/// A = 인물 1·2, B = 인물 1, C = 인물 없음
fn seed(e: &Env) -> (u64, u64, u64, i64, i64) {
    let (a, b, c) = (e.asset("a.jpg"), e.asset("b.jpg"), e.asset("c.jpg"));
    let (p1, p2) = (e.person("SECRET-NAME-ONE"), e.person("SECRET-NAME-TWO"));
    e.assign(a, Some(p1), 1);
    e.assign(a, Some(p2), 2);
    e.assign(b, Some(p1), 3);
    (a, b, c, p1, p2)
}

#[test]
fn t_face_89_person_filter_is_and_over_indexed_person_ids_and_empty_means_no_filter() {
    // Arrange
    let e = Env::new();
    let (a, b, c, p1, p2) = seed(&e);
    let w = e.worker("idx");
    w.drain(&e.conn, &LateClock).unwrap();

    // Act / Assert
    assert_eq!(with_persons(&w, &[p1 as u64]), [a, b]);
    assert_eq!(with_persons(&w, &[p2 as u64]), [a]);
    assert_eq!(
        with_persons(&w, &[p1 as u64, p2 as u64]),
        [a],
        "선택한 인물이 모두 나온 자산"
    );
    assert_eq!(with_persons(&w, &[999]), Vec::<u64>::new());
    assert_eq!(with_persons(&w, &[]), [a, b, c], "빈 목록은 필터 없음");
    // 중복 id 는 같은 조건 (AND 의 멱등)
    assert_eq!(with_persons(&w, &[p1 as u64, p1 as u64]), [a, b]);
}

#[test]
fn t_face_90_incremental_updates_equal_a_full_rebuild_and_removed_people_stop_matching() {
    // Arrange: 색인 후 자산 A 의 얼굴 2 를 인물 2 -> 3 으로 옮기고 B 의 얼굴을 미분류로 돌린다 (revision + outbox)
    let e = Env::new();
    let (a, b, _c, p1, p2) = seed(&e);
    let p3 = e.person("SECRET-NAME-THREE");
    let w = e.worker("idx");
    w.drain(&e.conn, &LateClock).unwrap();

    // Act
    e.assign(a, Some(p3), 2);
    e.assign(b, None, 3);
    w.drain(&e.conn, &LateClock).unwrap();
    let mut rebuilt = e.worker("fresh");
    rebuilt.rebuild(&e.conn).unwrap();

    // Assert: 증분 결과 = 새로 재구축한 인덱스
    for ids in [
        vec![p1 as u64],
        vec![p2 as u64],
        vec![p3 as u64],
        vec![p1 as u64, p3 as u64],
    ] {
        assert_eq!(
            with_persons(&w, &ids),
            with_persons(&rebuilt, &ids),
            "{ids:?}"
        );
    }
    assert_eq!(with_persons(&w, &[p1 as u64]), [a]);
    assert_eq!(with_persons(&w, &[p2 as u64]), Vec::<u64>::new());
    assert_eq!(with_persons(&w, &[p3 as u64]), [a]);
}

#[test]
fn t_face_91_person_names_are_not_searchable_text() {
    // Arrange
    let e = Env::new();
    seed(&e);
    let w = e.worker("idx");
    w.drain(&e.conn, &LateClock).unwrap();

    // Act: 이름 조각으로 키워드 검색 (파일명·태그·메모·AI 텍스트에도 없다)
    let hits = |text: &str| {
        w.search_handle()
            .search(&CoordRequest {
                text: text.into(),
                strategy: FilenameStrategy::B,
                filters: Filters::default(),
                sort: SortSpec::default(),
                limit: 50,
                cursor: None,
                direction: Direction::Forward,
                at: None,
                collection_order: None,
            })
            .unwrap()
            .total
    };

    // Assert
    assert_eq!(hits("SECRET"), 0);
    assert_eq!(hits("NAME"), 0);
    assert_eq!(hits("a"), 1, "파일명 검색은 정상");
}

#[test]
fn t_face_92_an_index_built_before_person_ids_is_rebuilt_and_gets_them() {
    // Arrange: 분석기 버전 9(인물 id 없음)로 만든 인덱스
    let e = Env::new();
    let (a, _b, _c, p1, _p2) = seed(&e);
    {
        let w = e.worker("idx");
        w.drain(&e.conn, &LateClock).unwrap();
    }
    std::fs::write(
        e.dir("idx").join("mam-search.meta"),
        "format_version=1\nanalyzer_version=9\nbuild_ngram=true\nbuild_raw=true\n",
    )
    .unwrap();

    // Act
    let (w, out) = SyncWorker::open(
        &e.conn,
        &e.dir("idx"),
        small(IndexOptions::all()),
        SyncConfig::default(),
    )
    .unwrap();

    // Assert
    let rebuilt = out.rebuilt.expect("v9 index must be rebuilt");
    assert!(
        matches!(rebuilt.reason, RebuildReason::Mismatch(_)),
        "{rebuilt:?}"
    );
    assert!(with_persons(&w, &[p1 as u64]).contains(&a));
}

#[test]
fn t_face_103_an_asset_with_several_faces_of_one_person_indexes_that_person_once() {
    // Arrange: 한 자산에 같은 인물의 얼굴 3개 + 다른 인물 1개 + 미분류 1개
    let e = Env::new();
    let a = e.asset("a.jpg");
    let (p1, p2) = (e.person("one"), e.person("two"));
    for (face, person) in [
        (1, Some(p1)),
        (2, Some(p1)),
        (3, Some(p1)),
        (4, Some(p2)),
        (5, None),
    ] {
        e.assign(a, person, face);
    }

    // Act
    let doc = mam_search::sync::load::load_doc(&e.conn, a)
        .unwrap()
        .expect("doc");

    // Assert: 정렬·중복 제거된 id 만 (미분류는 없다)
    assert_eq!(doc.person_ids, vec![p1 as u64, p2 as u64]);
}
