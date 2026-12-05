//! T-pimage-10 ~ 18: 플러그인 이미지 저장 (`PluginImageStore`) — 원천 검사, Stub 전송 실패, 용량 LRU, 교체, 미설치, 정리, 동시성, 시계.
//!
//! 분류: Happy / Validation / External / Business rule / Concurrency / Time. 게이트 ON(TestSource 등록·플러그인 설치) 상태이며
//! 전송은 `StubFetcher` 만 쓴다 — 실제 네트워크 호출 0건.

use crate::plugin_image_support::{Env, P, Q, png, url};

use std::fs;
use std::time::Duration;

use mam_core::plugin_files::images::{
    FetchError, ImageError, ImageId, ImageLimits, TMP_GRACE, reconcile_plugin_images,
};
use mam_db::Priority;

/// 임시 파일을 크래시 잔여물로 만든다 — 보호 시간(`TMP_GRACE`)보다 오래된 수정 시각
fn age(path: &std::path::Path) {
    let f = fs::OpenOptions::new().write(true).open(path).unwrap();
    f.set_modified(std::time::SystemTime::now() - TMP_GRACE - Duration::from_secs(60))
        .unwrap();
}

fn limits() -> ImageLimits {
    ImageLimits::default()
}

#[test]
fn t_pimage_10_stores_file_and_row_by_content_address_and_never_refetches() {
    // Arrange
    let env = Env::new();
    env.fetcher
        .set(&url("a.png"), Ok(png(40, 20, [200, 30, 30])));

    // Act
    let stored = env.store.fetch_and_store(P, "test", "a.png").unwrap();
    let again = env.store.fetch_and_store(P, "test", "a.png").unwrap();
    let looked = env.store.lookup(P, "test", "a.png").unwrap();

    // Assert
    let path = env.layout.image_file(P, &stored.image_id).unwrap();
    let file = fs::read(&path).unwrap();
    assert_eq!(
        stored.image_id.as_str(),
        &blake3::hash(&file).to_hex()[..32]
    );
    assert_eq!(stored.bytes, file.len() as u64);
    assert_eq!((stored.width, stored.height), (40, 20));
    let rows = env.rows(P);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].image_id, stored.image_id.as_str());
    assert_eq!(
        (rows[0].source.as_str(), rows[0].source_ref.as_str()),
        ("test", "a.png")
    );
    assert_eq!(again, stored);
    assert_eq!(looked, Some(stored.clone()));
    assert_eq!(
        env.fetcher.calls(),
        1,
        "second call must hit the stored copy"
    );
    assert_eq!(
        env.files(P),
        vec![format!("{}.webp", stored.image_id)],
        "no temp file left"
    );
    assert_eq!(env.store.usage(P).unwrap(), (stored.bytes, 1));
}

#[test]
fn t_pimage_10b_same_bytes_under_another_ref_share_one_row_and_file() {
    let env = Env::new();
    let a = env.put(P, "a.png", [10, 10, 200]);
    let b = env.put(P, "b.png", [10, 10, 200]);

    assert_eq!(a.image_id, b.image_id);
    assert_eq!(env.rows(P).len(), 1);
    assert_eq!(env.files(P).len(), 1);
    assert_eq!(env.fetcher.calls(), 2);
}

#[test]
fn t_pimage_11_unknown_source_and_rejected_refs_never_reach_the_network() {
    // Arrange
    let env = Env::new();

    // Act / Assert
    assert!(matches!(
        env.store.fetch_and_store(P, "nope", "a.png"),
        Err(ImageError::UnknownSource)
    ));
    for bad in [
        "../a.png",
        "A.PNG",
        "a/b.png",
        "",
        "a.png?x=1",
        "http://evil/a.png",
    ] {
        assert!(
            matches!(
                env.store.fetch_and_store(P, "test", bad),
                Err(ImageError::InvalidRef)
            ),
            "{bad:?}"
        );
    }
    for id in ["../x", "UP", ""] {
        assert!(matches!(
            env.store.fetch_and_store(id, "test", "a.png"),
            Err(ImageError::UnsafePath)
        ));
    }
    assert_eq!(env.fetcher.calls(), 0);
    assert!(env.rows(P).is_empty());
}

#[test]
fn t_pimage_12_transport_failures_leave_no_file_and_no_row() {
    // Arrange
    let env = Env::new();
    let cases: Vec<(&str, Result<Vec<u8>, FetchError>)> = vec![
        ("big.png", Ok(vec![0u8; 5 * 1024 * 1024 + 1])),
        ("toolarge.png", Err(FetchError::TooLarge)),
        ("redir.png", Err(FetchError::Redirect)),
        ("s500.png", Err(FetchError::Status(500))),
        ("off.png", Err(FetchError::Offline)),
        ("slow.png", Err(FetchError::Timeout)),
        ("other.png", Err(FetchError::Other)),
        ("html.png", Ok(b"<html><script>1</script></html>".to_vec())),
        (
            "junk.png",
            Ok(vec![
                0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3,
            ]),
        ),
    ];
    for (r, resp) in &cases {
        env.fetcher.set(&url(r), resp.clone());
    }

    // Act
    let results: Vec<_> = cases
        .iter()
        .map(|(r, _)| env.store.fetch_and_store(P, "test", r).unwrap_err())
        .collect();

    // Assert
    assert!(matches!(results[0], ImageError::TooLarge));
    assert!(matches!(results[1], ImageError::TooLarge));
    assert!(matches!(results[2], ImageError::Redirect));
    assert!(matches!(results[3], ImageError::HttpStatus(500)));
    assert!(matches!(results[4], ImageError::Offline));
    assert!(matches!(results[5], ImageError::Timeout));
    assert!(matches!(results[6], ImageError::Io(_)));
    assert!(matches!(results[7], ImageError::UnsupportedFormat));
    assert!(matches!(results[8], ImageError::Decode));
    assert!(env.files(P).is_empty());
    assert!(env.rows(P).is_empty());
    assert_eq!(env.store.usage(P).unwrap(), (0, 0));
}

#[test]
fn t_pimage_12b_oversized_dimensions_are_rejected_before_storing() {
    let env = Env::with_limits(ImageLimits {
        max_dim: 64,
        ..limits()
    });
    env.fetcher.set(&url("wide.png"), Ok(png(65, 4, [1, 2, 3])));

    let err = env
        .store
        .fetch_and_store(P, "test", "wide.png")
        .unwrap_err();

    assert!(matches!(err, ImageError::DimensionsTooLarge));
    assert!(env.files(P).is_empty() && env.rows(P).is_empty());
}

#[test]
fn t_pimage_13_max_files_evicts_least_recently_used_with_row_and_file() {
    // Arrange: 최대 2개
    let env = Env::with_limits(ImageLimits {
        max_files: 2,
        ..limits()
    });
    let a = env.put(P, "a.png", [250, 0, 0]);
    env.clock.advance(1_000);
    let b = env.put(P, "b.png", [0, 250, 0]);
    env.clock.advance(1_000);
    // a 를 최근에 쓴 것으로 만든다 (b 가 가장 오래 안 쓴 것)
    let a_id = a.image_id.to_string();
    let used = mam_core_clock(&env) + 10_000;
    env.pool
        .write(Priority::High, move |conn| {
            conn.execute(
                "UPDATE plugin_images SET last_used_at = ?1 WHERE image_id = ?2",
                rusqlite::params![used, a_id],
            )?;
            Ok(())
        })
        .unwrap();

    // Act
    let c = env.put(P, "c.png", [0, 0, 250]);

    // Assert
    let ids: Vec<String> = env.rows(P).into_iter().map(|r| r.image_id).collect();
    assert_eq!(ids.len(), 2);
    assert!(
        ids.contains(&a.image_id.to_string()),
        "recently used survives"
    );
    assert!(
        ids.contains(&c.image_id.to_string()),
        "the new image survives"
    );
    assert!(!ids.contains(&b.image_id.to_string()), "LRU victim is gone");
    assert_eq!(env.files(P).len(), 2);
    assert!(!env.layout.image_file(P, &b.image_id).unwrap().exists());
}

fn mam_core_clock(env: &Env) -> i64 {
    use mam_db::Clock;
    env.clock.now_ms()
}

#[test]
fn t_pimage_13b_byte_quota_evicts_oldest_first_and_keeps_the_newest() {
    // Arrange: 두 장이 딱 들어가는 한도
    let probe = Env::new();
    let a = probe.put(P, "a.png", [250, 0, 0]);
    probe.clock.advance(1_000);
    let b = probe.put(P, "b.png", [0, 250, 0]);
    let quota = a.bytes + b.bytes;
    let env = Env::with_limits(ImageLimits {
        quota_bytes: quota,
        ..limits()
    });
    let a = env.put(P, "a.png", [250, 0, 0]);
    env.clock.advance(1_000);
    let _b = env.put(P, "b.png", [0, 250, 0]);
    env.clock.advance(1_000);

    // Act
    let c = env.put(P, "c.png", [0, 0, 250]);

    // Assert
    let rows = env.rows(P);
    let total: u64 = rows.iter().map(|r| r.bytes).sum();
    assert!(total <= quota);
    assert!(
        rows.iter().any(|r| r.image_id == c.image_id.as_str()),
        "new image kept"
    );
    assert!(
        !rows.iter().any(|r| r.image_id == a.image_id.as_str()),
        "oldest evicted"
    );
    assert_eq!(
        env.files(P).len(),
        rows.len(),
        "files and rows evicted together"
    );
}

#[test]
fn t_pimage_13c_image_larger_than_quota_fails_and_changes_nothing() {
    let env = Env::with_limits(ImageLimits {
        quota_bytes: 10,
        ..limits()
    });
    env.fetcher.set(&url("a.png"), Ok(png(32, 32, [9, 9, 9])));

    let err = env.store.fetch_and_store(P, "test", "a.png").unwrap_err();

    assert!(matches!(err, ImageError::Io(ref e) if e.kind() == std::io::ErrorKind::StorageFull));
    assert!(env.rows(P).is_empty());
    assert!(
        env.files(P).is_empty(),
        "the written file must be discarded"
    );
}

#[test]
fn t_pimage_14_changed_content_replaces_the_old_row_and_file_per_plugin() {
    // Arrange: 두 플러그인이 같은 source_ref 를 같은 내용으로 받았다
    let env = Env::new();
    env.install(Q);
    let p_old = env.put(P, "a.png", [250, 0, 0]);
    let q_old = env.put(Q, "a.png", [250, 0, 0]);
    // 저장 파일이 깨져 조회가 비게 되고(크기 불일치), 원천 내용은 바뀌었다
    let p_file = env.layout.image_file(P, &p_old.image_id).unwrap();
    fs::write(&p_file, b"corrupt").unwrap();
    env.fetcher.set(&url("a.png"), Ok(png(16, 16, [0, 0, 250])));

    // Act
    let p_new = env.store.fetch_and_store(P, "test", "a.png").unwrap();

    // Assert
    assert_ne!(p_new.image_id, p_old.image_id);
    let p_rows = env.rows(P);
    assert_eq!(p_rows.len(), 1);
    assert_eq!(p_rows[0].image_id, p_new.image_id.as_str());
    assert!(!p_file.exists(), "old file removed");
    assert!(env.layout.image_file(P, &p_new.image_id).unwrap().exists());
    // 다른 플러그인은 독립
    let q_rows = env.rows(Q);
    assert_eq!(q_rows.len(), 1);
    assert_eq!(q_rows[0].image_id, q_old.image_id.as_str());
    assert!(env.layout.image_file(Q, &q_old.image_id).unwrap().exists());
    assert_eq!(
        env.store
            .lookup(Q, "test", "a.png")
            .unwrap()
            .unwrap()
            .image_id,
        q_old.image_id
    );
}

#[test]
fn t_pimage_15_uninstalled_plugin_is_refused_and_leaves_no_file() {
    let env = Env::new();
    env.fetcher.set(&url("a.png"), Ok(png(16, 16, [1, 2, 3])));

    let err = env
        .store
        .fetch_and_store("com.example.ghost", "test", "a.png")
        .unwrap_err();

    assert!(matches!(err, ImageError::NotInstalled));
    assert!(env.files("com.example.ghost").is_empty());
    assert!(env.rows("com.example.ghost").is_empty());
    let registered = env
        .pool
        .read(|c| Ok(mam_db::plugin_registry::lookup(c, "com.example.ghost")?))
        .unwrap();
    assert!(
        registered.is_none(),
        "a refused write must not create a registry row"
    );
}

#[test]
fn t_pimage_16_reconcile_removes_temp_misnamed_orphan_files_and_dangling_rows() {
    // Arrange
    let env = Env::new();
    let keep = env.put(P, "keep.png", [250, 0, 0]);
    let dangling = env.put(P, "gone.png", [0, 250, 0]);
    let dir = env.layout.images_dir(P).unwrap();
    fs::remove_file(env.layout.image_file(P, &dangling.image_id).unwrap()).unwrap();
    let orphan = ImageId::from_webp(b"orphan");
    for name in [
        format!(".{}.1.1.tmp", keep.image_id),
        "x.tmp".to_string(),
        "bad-name.webp".to_string(),
        format!("{}.webp", "AB".repeat(16)),
        format!("{orphan}.webp"),
    ] {
        fs::write(dir.join(name), b"x").unwrap();
    }
    fs::create_dir_all(dir.join("subdir")).unwrap();
    age(&dir.join(format!(".{}.1.1.tmp", keep.image_id)));
    let layout = env.layout.clone();

    // Act
    let report = env
        .pool
        .write(Priority::Low, move |conn| {
            Ok(reconcile_plugin_images(conn, &layout, P))
        })
        .unwrap()
        .unwrap();

    // Assert
    assert_eq!(report.removed_files, 6);
    assert_eq!(report.removed_rows, 1);
    assert_eq!(env.files(P), vec![format!("{}.webp", keep.image_id)]);
    let rows = env.rows(P);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].image_id, keep.image_id.as_str());
}

#[test]
fn t_pimage_16b_reconcile_without_registry_row_removes_files_and_skips_rows() {
    let env = Env::new();
    let dir = env.layout.ensure_images_dir("com.example.fresh").unwrap();
    fs::write(dir.join("a.tmp"), b"x").unwrap();
    let layout = env.layout.clone();

    let report = env
        .pool
        .write(Priority::Low, move |conn| {
            Ok(reconcile_plugin_images(conn, &layout, "com.example.fresh"))
        })
        .unwrap()
        .unwrap();

    assert_eq!((report.removed_files, report.removed_rows), (1, 0));
    // 읽기 경로는 레지스트리 행을 만들지 않는다
    let registered = env
        .pool
        .read(|c| Ok(mam_db::plugin_registry::lookup(c, "com.example.fresh")?))
        .unwrap();
    assert!(registered.is_none());
}

#[test]
fn t_pimage_16c_first_call_per_plugin_reconciles_leftovers_once() {
    // Arrange: 크래시 잔여물
    let env = Env::new();
    let dir = env.layout.ensure_images_dir(P).unwrap();
    fs::write(dir.join(".deadbeef.1.1.tmp"), b"x").unwrap();
    age(&dir.join(".deadbeef.1.1.tmp"));
    env.fetcher.set(&url("a.png"), Ok(png(16, 16, [5, 5, 5])));

    // Act
    let stored = env.store.fetch_and_store(P, "test", "a.png").unwrap();
    fs::write(dir.join("late.tmp"), b"x").unwrap();
    env.store.fetch_and_store(P, "test", "a.png").unwrap();

    // Assert: 첫 호출만 정리한다
    assert_eq!(
        env.files(P),
        vec![format!("{}.webp", stored.image_id), "late.tmp".to_string()]
    );
}

#[test]
fn t_pimage_17_concurrent_stores_decode_at_most_two_at_a_time() {
    // Arrange
    let env = Env::new();
    env.fetcher.set_delay(Duration::from_millis(150));
    for (i, name) in ["a.png", "b.png", "c.png", "d.png"].iter().enumerate() {
        env.fetcher
            .set(&url(name), Ok(png(16, 16, [i as u8 * 50, 7, 7])));
    }

    // Act
    let results: Vec<_> = std::thread::scope(|s| {
        let handles: Vec<_> = ["a.png", "b.png", "c.png", "d.png"]
            .into_iter()
            .map(|n| s.spawn(|| env.store.fetch_and_store(P, "test", n)))
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });

    // Assert
    assert!(results.iter().all(Result::is_ok), "{results:?}");
    assert_eq!(
        env.fetcher.peak.load(std::sync::atomic::Ordering::SeqCst),
        2
    );
    assert_eq!(env.rows(P).len(), 4);
    assert_eq!(env.files(P).len(), 4);
}

#[test]
fn t_pimage_18_timestamps_come_from_the_injected_clock() {
    // Arrange
    let env = Env::new();
    let t0 = mam_core_clock(&env);

    // Act
    let a = env.put(P, "a.png", [250, 0, 0]);
    env.clock.advance(5_000);
    let b = env.put(P, "b.png", [0, 250, 0]);

    // Assert
    let rows = env.rows(P);
    let row = |id: &ImageId| {
        rows.iter()
            .find(|r| r.image_id == id.as_str())
            .unwrap()
            .clone()
    };
    assert_eq!(
        (row(&a.image_id).fetched_at, row(&a.image_id).last_used_at),
        (t0, t0)
    );
    assert_eq!(
        (row(&b.image_id).fetched_at, row(&b.image_id).last_used_at),
        (t0 + 5_000, t0 + 5_000)
    );
}
