//! T-pimage-30 ~ 32: `mamplugin` 응답 로직 (`serve_plugin_image`) — 헤더·본문, 거부 경로, 304·사용 시각 버퍼.
//!
//! 분류: Happy / Validation / Business rule(플러그인 격리·행이 권위) / External(풀 고갈·flush 실패) / Boundary.

use crate::plugin_image_support::{Env, P, Q};

use std::fs;
use std::sync::mpsc;

use mam_core::plugin_files::images::{StoredImage, TouchBuffer};
use mam_core::protocol::{PLUGIN_SCHEME, serve_plugin_image};
use mam_db::Clock;

fn serve(
    env: &Env,
    touch: &TouchBuffer,
    path: &str,
    inm: Option<&str>,
) -> mam_core::protocol::ProtoResponse {
    serve_plugin_image(&env.pool, &env.layout, touch, env.clock.now_ms(), path, inm)
}

fn setup() -> (Env, StoredImage, TouchBuffer) {
    let env = Env::new();
    let img = env.put(P, "a.png", [250, 10, 10]);
    (env, img, TouchBuffer::new())
}

#[test]
fn t_pimage_30_ok_response_has_fixed_content_type_and_security_headers() {
    // Arrange
    let (env, img, touch) = setup();
    let file = fs::read(env.layout.image_file(P, &img.image_id).unwrap()).unwrap();

    // Act
    let res = serve(&env, &touch, &format!("/{P}/{}", img.image_id), None);

    // Assert
    assert_eq!(PLUGIN_SCHEME, "mamplugin");
    assert_eq!(res.status, 200);
    assert_eq!(res.body, file);
    assert_eq!(res.header("Content-Type"), Some("image/webp"));
    assert_eq!(res.header("X-Content-Type-Options"), Some("nosniff"));
    assert_eq!(
        res.header("Content-Length"),
        Some(file.len().to_string().as_str())
    );
    assert_eq!(
        res.header("ETag"),
        Some(format!("\"{}\"", img.image_id).as_str())
    );
    assert_eq!(
        res.header("Cache-Control"),
        Some("private, max-age=604800, immutable")
    );
}

#[test]
fn t_pimage_31_other_plugin_missing_row_and_length_mismatch_are_404() {
    // Arrange
    let (env, img, touch) = setup();
    env.install(Q);
    let id = img.image_id.to_string();

    // Act / Assert: 다른 플러그인(설치·미설치 모두) — 행이 없다
    assert_eq!(serve(&env, &touch, &format!("/{Q}/{id}"), None).status, 404);
    assert_eq!(
        serve(&env, &touch, &format!("/com.example.none/{id}"), None).status,
        404
    );
    // 행 없음
    assert_eq!(
        serve(&env, &touch, &format!("/{P}/{}", "0".repeat(32)), None).status,
        404
    );
    // 파일 길이 ≠ 행 bytes
    let path = env.layout.image_file(P, &img.image_id).unwrap();
    let good = fs::read(&path).unwrap();
    fs::write(&path, [good.as_slice(), b"tail"].concat()).unwrap();
    assert_eq!(serve(&env, &touch, &format!("/{P}/{id}"), None).status, 404);
    // 파일 없음
    fs::remove_file(&path).unwrap();
    assert_eq!(serve(&env, &touch, &format!("/{P}/{id}"), None).status, 404);
    // 일반 파일이 아님(폴더)
    fs::create_dir(&path).unwrap();
    assert_eq!(serve(&env, &touch, &format!("/{P}/{id}"), None).status, 404);
}

#[test]
fn t_pimage_31b_malformed_paths_are_400() {
    let (env, img, touch) = setup();
    let id = img.image_id.to_string();
    let upper = id.to_uppercase();
    let paths = [
        String::new(),
        "/".to_string(),
        format!("/{P}"),
        format!("/{P}/{id}/"),
        format!("/{P}/{id}/x"),
        format!("/{P}/../{id}"),
        format!("/../{id}"),
        format!("/{P}/{upper}"),
        format!("/{P}/{id}.webp"),
        format!("/{P}/{}", &id[..31]),
        format!("/{}/{id}", P.to_uppercase()),
        format!("/{P}%2f/{id}"),
        format!("/{P}\\x/{id}"),
        format!("/con/{id}"),
    ];
    for p in paths {
        assert_eq!(serve(&env, &touch, &p, None).status, 400, "{p:?}");
    }
    assert_eq!(touch.pending(), 0, "rejected requests record no usage");
}

#[cfg(windows)]
#[test]
fn t_pimage_31c_junctioned_images_folder_is_never_served() {
    // Arrange: images 폴더를 정션으로 바꾸고 밖에 같은 이름·같은 길이의 파일을 둔다
    let (env, img, touch) = setup();
    let path = env.layout.image_file(P, &img.image_id).unwrap();
    let bytes = fs::read(&path).unwrap();
    let out = env._tmp.path().join("outside");
    fs::create_dir_all(&out).unwrap();
    fs::write(out.join(format!("{}.webp", img.image_id)), &bytes).unwrap();
    fs::remove_dir_all(env.layout.images_dir(P).unwrap()).unwrap();
    let st = std::process::Command::new("cmd")
        .args(["/D", "/C", "mklink", "/J"])
        .arg(env.layout.images_dir(P).unwrap())
        .arg(&out)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(st.success());

    // Act
    let res = serve(&env, &touch, &format!("/{P}/{}", img.image_id), None);

    // Assert
    assert_eq!(res.status, 404);
}

#[test]
fn t_pimage_32_conditional_request_gives_304_and_usage_is_written_in_one_batch() {
    // Arrange
    let (env, img, touch) = setup();
    let path = format!("/{P}/{}", img.image_id);
    let etag = format!("\"{}\"", img.image_id);
    let before = env.rows(P)[0].last_used_at;
    env.clock.advance(2 * 3_600_000);

    // Act
    let not_modified = serve(&env, &touch, &path, Some(&etag));
    let weak = serve(&env, &touch, &path, Some(&format!("\"zzz\", W/{etag}")));
    let mismatch = serve(&env, &touch, &path, Some("\"other\""));
    for _ in 0..1000 {
        assert_eq!(serve(&env, &touch, &path, None).status, 200);
    }

    // Assert: 304 는 본문 없음, 어떤 응답도 DB 에 쓰지 않았다
    assert_eq!(not_modified.status, 304);
    assert!(not_modified.body.is_empty());
    assert_eq!(not_modified.header("ETag"), Some(etag.as_str()));
    assert_eq!(weak.status, 304);
    assert_eq!(mismatch.status, 200);
    assert_eq!(touch.pending(), 1);
    assert_eq!(env.rows(P)[0].last_used_at, before);
    // flush 한 번에 한 행
    assert_eq!(touch.flush(&env.pool), 1);
    assert_eq!(env.rows(P)[0].last_used_at, env.clock.now_ms());
    assert_eq!(touch.pending(), 0);
    // 1시간 안 재기록은 행을 다시 쓰지 않는다
    env.clock.advance(600_000);
    serve(&env, &touch, &path, None);
    assert_eq!(touch.flush(&env.pool), 0);
}

#[test]
fn t_pimage_32b_failed_flush_keeps_entries() {
    // Arrange
    let (env, img, touch) = setup();
    let path = format!("/{P}/{}", img.image_id);
    env.clock.advance(2 * 3_600_000);
    serve(&env, &touch, &path, None);
    env.pool.shutdown(); // 쓰기 스레드 종료 — 이후 쓰기는 실패한다

    // Act
    let written = touch.flush(&env.pool);

    // Assert
    assert_eq!(written, 0);
    assert_eq!(touch.pending(), 1, "entries must survive a failed flush");
}

#[test]
fn t_pimage_32c_exhausted_read_pool_answers_503() {
    // Arrange: 읽기 연결 2개를 모두 붙잡는다
    let (env, img, touch) = setup();
    let path = format!("/{P}/{}", img.image_id);
    let (ready_tx, ready_rx) = mpsc::channel();
    let (release_a, rx_a) = mpsc::channel::<()>();
    let (release_b, rx_b) = mpsc::channel::<()>();

    std::thread::scope(|s| {
        for rx in [rx_a, rx_b] {
            let ready = ready_tx.clone();
            let pool = &env.pool;
            s.spawn(move || {
                pool.read(|_| {
                    ready.send(()).unwrap();
                    let _ = rx.recv();
                    Ok(())
                })
                .unwrap();
            });
        }
        ready_rx.recv().unwrap();
        ready_rx.recv().unwrap();

        // Act
        let res = serve(&env, &touch, &path, None);

        // Assert
        assert_eq!(res.status, 503);
        release_a.send(()).unwrap();
        release_b.send(()).unwrap();
    });
    assert_eq!(serve(&env, &touch, &path, None).status, 200);
}
