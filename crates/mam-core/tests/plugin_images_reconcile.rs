//! T-pimage-40 ~ 42: 플러그인 이미지 정리(reconcile)의 잠금·동시성 — 훑는 동안 DB 쓰기 연결을 쥐지 않고, 쓰는 중인 임시 파일을
//! 지우지 않으며, 동시 저장이 커밋한 이미지를 잃지 않는다. 실제 SQLite·임시 폴더·`StubFetcher`(네트워크 0건).
//!
//! 분류: Concurrency / Business rule(쓰기 연결 비점유·임시 파일 보호) / Boundary(많은 파일).

use crate::plugin_image_support::{Env, P, Q, TestSource, png, url};

use std::fs;
use std::path::Path;
use std::sync::mpsc;
use std::sync::{Arc, Barrier, Mutex};
use std::time::{Duration, Instant, SystemTime};

use mam_core::plugin_files::images::{
    ImageId, ImageLimits, PluginImageStore, TMP_GRACE, reconcile_plugin_images,
};
use mam_db::Priority;

/// 수정 시각을 보호 시간보다 오래 전으로 돌린다 (크래시 잔여물 대역)
fn age(path: &Path) {
    let f = fs::OpenOptions::new().write(true).open(path).unwrap();
    f.set_modified(SystemTime::now() - TMP_GRACE - Duration::from_secs(60))
        .unwrap();
}

#[test]
fn t_pimage_40_young_temp_files_are_kept_and_old_ones_are_removed() {
    // Arrange: 이름 형식이 같은 임시 파일 둘(어린 것·오래된 것)과 저장소가 만들지 않는 이름의 `.tmp`
    let env = Env::new();
    let keep = env.put(P, "keep.png", [250, 0, 0]);
    let dir = env.layout.images_dir(P).unwrap();
    let (fresh, old) = (
        format!(".{}.1.1.tmp", keep.image_id),
        format!(".{}.2.2.tmp", keep.image_id),
    );
    for name in [&fresh, &old, &"plain.tmp".to_owned()] {
        fs::write(dir.join(name), b"x").unwrap();
    }
    age(&dir.join(&old));
    let layout = env.layout.clone();

    // Act
    let report = env
        .pool
        .write(Priority::Low, move |conn| {
            Ok(reconcile_plugin_images(conn, &layout, P))
        })
        .unwrap()
        .unwrap();

    // Assert: 어린 임시 파일은 다른 스레드가 쓰는 중일 수 있어 남는다
    assert_eq!(report.removed_files, 2);
    let mut expect = vec![format!("{}.webp", keep.image_id), fresh.clone()];
    expect.sort();
    assert_eq!(env.files(P), expect);

    // 저장소의 플러그인별 첫 호출 정리도 같은 규칙이다
    env.install(Q);
    let q_dir = env.layout.ensure_images_dir(Q).unwrap();
    fs::write(q_dir.join(".deadbeef.1.1.tmp"), b"x").unwrap();
    fs::write(q_dir.join(".cafe.1.2.tmp"), b"x").unwrap();
    age(&q_dir.join(".deadbeef.1.1.tmp"));
    env.fetcher.set(&url("q.png"), Ok(png(16, 16, [1, 2, 3])));
    let stored = env.store.fetch_and_store(Q, "test", "q.png").unwrap();
    assert_eq!(
        env.files(Q),
        vec![
            ".cafe.1.2.tmp".to_owned(),
            format!("{}.webp", stored.image_id)
        ]
    );
}

#[test]
fn t_pimage_41_the_writer_connection_is_free_while_the_folder_is_scanned() {
    // Arrange: 정리를 아직 안 한 플러그인 P — 고아 파일 1,500개 + 파일 없는 행 1개. 폴더를 훑기 직전에 훅이 멈춘다
    let env = Env::new();
    let dangling = env.put(P, "gone.png", [0, 250, 0]);
    let dir = env.layout.images_dir(P).unwrap();
    fs::remove_file(env.layout.image_file(P, &dangling.image_id).unwrap()).unwrap();
    for i in 0..1_500u32 {
        let id = ImageId::from_webp(&i.to_be_bytes());
        fs::write(dir.join(format!("{id}.webp")), b"o").unwrap();
    }
    let (scanning_tx, scanning_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let (scanning_tx, release_rx) = (Mutex::new(scanning_tx), Mutex::new(release_rx));
    let store = PluginImageStore::new(
        Arc::clone(&env.pool),
        env.clock.clone(),
        env.layout.clone(),
        env.fetcher.clone(),
        ImageLimits::default(),
    )
    .with_scan_hook(move || {
        let _ = scanning_tx.lock().unwrap().send(());
        let _ = release_rx
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(20));
    });
    assert!(store.sources().register(Arc::new(TestSource)));
    env.fetcher.set(&url("n.png"), Ok(png(16, 16, [9, 9, 250])));

    std::thread::scope(|s| {
        // Act: 첫 호출이 정리를 시작한다 — 훅에서 멈춘 동안 다른 스레드가 짧은 마감으로 쓰기를 시도한다
        let worker = s.spawn(|| store.fetch_and_store(P, "test", "n.png"));
        scanning_rx
            .recv_timeout(Duration::from_secs(20))
            .expect("reconcile reached the scan");
        let write = env.pool.write_until(
            Priority::High,
            Instant::now() + Duration::from_millis(300),
            |conn| Ok(conn.execute_batch("SELECT 1")?),
        );
        release_tx.send(()).unwrap();
        let stored = worker.join().unwrap().unwrap();

        // Assert: 훑는 동안 쓰기 연결이 비어 있었다
        assert!(write.is_ok(), "writer was held during the scan: {write:?}");
        // 정리 결과 — 고아 파일·파일 없는 행이 사라지고 새 이미지만 남는다
        assert_eq!(env.files(P), vec![format!("{}.webp", stored.image_id)]);
        let rows = env.rows(P);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].image_id, stored.image_id.as_str());
    });
}

#[test]
fn t_pimage_42_concurrent_stores_during_the_first_reconcile_lose_no_committed_image() {
    // Arrange: 정리 전 플러그인 Q — 잔여 고아 파일이 있고 8개 스레드가 동시에 서로 다른 이미지를 저장한다
    let env = Env::new();
    env.install(Q);
    let dir = env.layout.ensure_images_dir(Q).unwrap();
    for i in 0..50u32 {
        let id = ImageId::from_webp(&(i + 10_000).to_be_bytes());
        fs::write(dir.join(format!("{id}.webp")), b"o").unwrap();
    }
    let refs: Vec<String> = (0..8).map(|i| format!("img{i}.png")).collect();
    for (i, r) in refs.iter().enumerate() {
        env.fetcher
            .set(&url(r), Ok(png(16, 16, [i as u8 * 30, 9, 9])));
    }
    let barrier = Barrier::new(refs.len());

    // Act
    let results: Vec<_> = std::thread::scope(|s| {
        let handles: Vec<_> = refs
            .iter()
            .map(|r| {
                let (store, barrier) = (&env.store, &barrier);
                s.spawn(move || {
                    barrier.wait();
                    store.fetch_and_store(Q, "test", r)
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });

    // Assert: 모두 성공했고 커밋된 이미지는 행과 파일이 모두 있다 — 고아만 사라졌다
    assert!(results.iter().all(Result::is_ok), "{results:?}");
    for r in &refs {
        assert!(
            env.store.lookup(Q, "test", r).unwrap().is_some(),
            "{r} lost"
        );
    }
    assert_eq!(env.rows(Q).len(), 8);
    assert_eq!(env.files(Q).len(), 8);
}
