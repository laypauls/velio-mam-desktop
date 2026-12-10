//! `EmbedStore::put` 의 쓰기 잠금 대기 (T-emb-busy-01~02).
//! 분류: Concurrency / External failure / Boundary. 실제 SQLite(마이그레이션 적용) 파일에 연결 2개.
//! 배경: DEFERRED 트랜잭션은 읽기 뒤 쓰기로 올라갈 때 다른 연결의 쓰기 잠금과 부딪히면 busy_timeout 을 무시하고
//! 즉시 SQLITE_BUSY 를 낸다 — `put` 은 IMMEDIATE 로 시작해 busy_timeout 만큼 기다려야 한다.

use crate::common::DIM;

use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use mam_vector::{EmbedStore, ModelKey, NewVector, VectorError, VectorKind, VectorSource};
use rusqlite::{Connection, ErrorCode};
use tempfile::TempDir;

const NOW: i64 = 1_700_000_000_000;
const HOLD: Duration = Duration::from_millis(300);

struct Env {
    _dir: TempDir,
    db: std::path::PathBuf,
    conn: Connection,
    store: EmbedStore,
}

fn env() -> Env {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("t.db");
    let mut conn = mam_db::open(&db).unwrap();
    mam_db::migrate(&mut conn, &dir.path().join("backup"), &mam_db::SystemClock).unwrap();
    for a in 1..=2 {
        conn.execute(
            "INSERT INTO media_assets (asset_id, media_type, file_size, modified_at, created_at, updated_at)
             VALUES (?1, 'image', 1, 1, 1, 1)",
            [a],
        )
        .unwrap();
    }
    let store = EmbedStore::new(dir.path().join("vectors")).unwrap();
    Env {
        _dir: dir,
        db,
        conn,
        store,
    }
}

fn key() -> ModelKey {
    ModelKey {
        kind: VectorKind::Visual,
        model_id: "clip-test".into(),
        model_version: "1".into(),
        dimension: DIM,
    }
}

fn vec_of(seed: f32) -> Vec<f32> {
    (0..DIM).map(|i| seed + i as f32).collect()
}

fn nv(v: &[f32]) -> NewVector<'_> {
    NewVector {
        segment_id: None,
        source: VectorSource::Image,
        frame_index: None,
        vector: v,
    }
}

fn embedding_rows(conn: &Connection) -> i64 {
    conn.query_row("SELECT COUNT(*) FROM embeddings", [], |r| r.get(0))
        .unwrap()
}

/// 다른 연결이 `BEGIN IMMEDIATE` + 쓰기로 잠금을 쥐고, 잠금 획득을 알린 뒤 `release` 가 올 때까지 쥔다.
fn spawn_holder(
    db: std::path::PathBuf,
    locked: mpsc::Sender<()>,
    release: mpsc::Receiver<Duration>,
) -> thread::JoinHandle<Instant> {
    thread::spawn(move || {
        let conn = mam_db::open(&db).unwrap();
        conn.execute_batch("BEGIN IMMEDIATE").unwrap();
        conn.execute(
            "UPDATE media_assets SET updated_at = 2 WHERE asset_id = 2",
            [],
        )
        .unwrap();
        locked.send(()).unwrap();
        // 해제 시점만 타이머(또는 신호)로 정한다
        let hold = release.recv().unwrap();
        thread::sleep(hold);
        let before_commit = Instant::now();
        conn.execute_batch("COMMIT").unwrap();
        before_commit
    })
}

/// T-emb-busy-01 (Concurrency): 다른 연결이 쓰기 잠금을 쥐고 있어도 `put` 은 실패하지 않고 기다린 뒤 성공한다.
#[test]
fn t_emb_busy_01_put_waits_for_write_lock() {
    // Arrange
    let mut e = env();
    let v = vec_of(1.0);
    let (locked_tx, locked_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let holder = spawn_holder(e.db.clone(), locked_tx, release_rx);
    locked_rx.recv().unwrap(); // 잠금이 확실히 잡힌 뒤에 put 호출
    release_tx.send(HOLD).unwrap();

    // Act
    let started = Instant::now();
    let ids = e
        .store
        .put(&mut e.conn, &key(), 1, &[nv(&v)], NOW)
        .expect("잠금 보유자가 있어도 put 은 busy_timeout 안에 성공해야 한다");
    let finished = Instant::now();
    let released_at = holder.join().unwrap();

    // Assert — 잠금 해제(COMMIT 직전) 이후에야 끝났다 = 실제로 기다렸다
    assert!(
        finished >= released_at,
        "put 이 잠금 해제 전에 끝남 (경합 없음): waited {:?}",
        finished - started
    );
    assert_eq!(ids.len(), 1);
    assert_eq!(embedding_rows(&e.conn), 1);
    let (asset, active): (i64, i64) = e
        .conn
        .query_row(
            "SELECT asset_id, superseded_at IS NULL FROM embeddings",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((asset, active), (1, 1));
}

/// T-emb-busy-02 (External failure / Boundary): 잠금이 busy_timeout 보다 오래 쥐어지면 `put` 은 Busy 로 끝나고
/// DB 에 부분 기록이 없다. raw 파일 꼬리에는 참조되지 않는 바이트가 남을 수 있으나(파일 -> SQLite 순서 계약) 이후 put 은 정상이다.
#[test]
fn t_emb_busy_02_put_fails_busy_without_partial_rows() {
    // Arrange
    let mut e = env();
    e.conn.busy_timeout(Duration::from_millis(200)).unwrap();
    let v = vec_of(1.0);
    let (locked_tx, locked_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let holder = spawn_holder(e.db.clone(), locked_tx, release_rx);
    locked_rx.recv().unwrap();

    // Act — 보유자는 put 이 끝난 뒤에야 해제 신호를 받는다 (결정적)
    let err = e
        .store
        .put(&mut e.conn, &key(), 1, &[nv(&v)], NOW)
        .expect_err("busy_timeout 을 넘기면 오류여야 한다");
    release_tx.send(Duration::ZERO).unwrap();
    holder.join().unwrap();

    // Assert — Busy, DB 부분 기록 없음
    match err {
        VectorError::Sqlite(rusqlite::Error::SqliteFailure(f, _)) => {
            assert_eq!(f.code, ErrorCode::DatabaseBusy)
        }
        other => panic!("DatabaseBusy 여야 함: {other:?}"),
    }
    assert_eq!(embedding_rows(&e.conn), 0);

    // 이후 put 은 성공하고 값이 그대로 읽힌다 (고아 raw 바이트와 무관)
    let ids = e.store.put(&mut e.conn, &key(), 1, &[nv(&v)], NOW).unwrap();
    assert_eq!(ids.len(), 1);
    assert_eq!(embedding_rows(&e.conn), 1);
    let mut read = Vec::new();
    e.store
        .for_each_active(
            &e.conn,
            &key(),
            |_| true,
            |id, x| {
                read.push((id, x.to_vec()));
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(read.len(), 1);
    let want = mam_vector::normalized(&v);
    let dot: f32 = read[0].1.iter().zip(&want).map(|(a, b)| a * b).sum();
    assert!(dot > 0.999, "읽은 벡터가 저장한 벡터와 달라짐: cos={dot}");
}
