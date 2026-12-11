//! 커스텀 프로토콜 등록 (P2-3 D5): `mamthumb`(썸네일·프레임 스트립)와 `mammedia`(원본 Range 스트리밍), `mamplugin`(플러그인 이미지).
//!
//! 응답 로직은 `mam_core::protocol` 의 순수 함수에 있고, 여기서는 Tauri 요청·응답 타입으로 옮기기만 한다.
//! 파일 I/O 는 `spawn_blocking` 에서 한다 - 웹뷰 스레드를 막지 않는다.
//!
//! Windows(WebView2) 의 URL 형태는 `http://<scheme>.localhost/<경로>` 이다 (macOS/Linux 는 `<scheme>://localhost/<경로>`).

use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::Arc;

use mam_core::plugin_files::PluginDataLayout;
use mam_core::plugin_files::images::TouchBuffer;
use mam_core::protocol::{
    MEDIA_SCHEME, PLUGIN_SCHEME, ProtoResponse, THUMB_SCHEME, preflight, serve_media,
    serve_plugin_image, serve_thumb,
};
use mam_db::{Clock, DbPool, SystemClock};
use tauri::http::{HeaderName, HeaderValue, Response, StatusCode};
use tauri::{Builder, Runtime};

/// 코어 응답 -> Tauri 응답. 잘못된 상태 코드·헤더 값은 건너뛰고 500 으로 대체한다 (패닉 금지).
pub fn to_http(r: ProtoResponse) -> Response<Cow<'static, [u8]>> {
    let status = StatusCode::from_u16(r.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut builder = Response::builder().status(status);
    for (name, value) in r.headers {
        if let (Ok(n), Ok(v)) = (
            HeaderName::from_bytes(name.as_bytes()),
            HeaderValue::from_str(&value),
        ) {
            builder = builder.header(n, v);
        }
    }
    builder.body(Cow::Owned(r.body)).unwrap_or_else(|_| {
        let mut fallback = Response::new(Cow::Borrowed(&[][..]));
        *fallback.status_mut() = StatusCode::INTERNAL_SERVER_ERROR;
        fallback
    })
}

fn header_text(req: &tauri::http::Request<Vec<u8>>, name: &str) -> Option<String> {
    req.headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
}

/// 세 프로토콜을 빌더에 등록한다. `cache_root` = `MAMData/cache`, `plugin_data_root` = `MAMData/plugin-data`.
pub fn register<R: Runtime>(
    builder: Builder<R>,
    cache_root: PathBuf,
    plugin_data_root: PathBuf,
    pool: Arc<DbPool>,
) -> Builder<R> {
    let plugin_pool = Arc::clone(&pool);
    let layout = PluginDataLayout::new(plugin_data_root);
    let touch = Arc::new(TouchBuffer::new());
    builder
        .register_asynchronous_uri_scheme_protocol(
            PLUGIN_SCHEME,
            move |_ctx, request, responder| {
                let pool = Arc::clone(&plugin_pool);
                let layout = layout.clone();
                let touch = Arc::clone(&touch);
                tauri::async_runtime::spawn_blocking(move || {
                    let is_options = request.method() == tauri::http::Method::OPTIONS;
                    let resp = if is_options {
                        preflight()
                    } else {
                        serve_plugin_image(
                            &pool,
                            &layout,
                            &touch,
                            SystemClock.now_ms(),
                            request.uri().path(),
                            header_text(&request, "if-none-match").as_deref(),
                        )
                    };
                    responder.respond(to_http(resp));
                });
            },
        )
        .register_asynchronous_uri_scheme_protocol(THUMB_SCHEME, move |_ctx, request, responder| {
            let cache = cache_root.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let is_options = request.method() == tauri::http::Method::OPTIONS;
                let resp = if is_options {
                    preflight()
                } else {
                    serve_thumb(
                        &cache,
                        request.uri().path(),
                        header_text(&request, "if-none-match").as_deref(),
                    )
                };
                responder.respond(to_http(resp));
            });
        })
        .register_asynchronous_uri_scheme_protocol(MEDIA_SCHEME, move |_ctx, request, responder| {
            let pool = Arc::clone(&pool);
            tauri::async_runtime::spawn_blocking(move || {
                let is_options = request.method() == tauri::http::Method::OPTIONS;
                let resp = if is_options {
                    preflight()
                } else {
                    serve_media(
                        &pool,
                        request.uri().path(),
                        header_text(&request, "range").as_deref(),
                    )
                };
                responder.respond(to_http(resp));
            });
        })
}

#[cfg(test)]
mod tests {
    //! 분류: Happy / Validation (T-ipc-19: 코어 응답 -> Tauri 응답 변환)
    use super::*;

    #[test]
    fn t_ipc_19_maps_status_headers_and_body() {
        // Arrange
        let core = ProtoResponse {
            status: 206,
            headers: vec![
                ("Content-Type", "video/mp4".to_string()),
                ("Content-Range", "bytes 0-3/10".to_string()),
            ],
            body: vec![1, 2, 3, 4],
        };

        // Act
        let r = to_http(core);

        // Assert
        assert_eq!(r.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(r.headers()["content-type"], "video/mp4");
        assert_eq!(r.headers()["content-range"], "bytes 0-3/10");
        assert_eq!(r.body().as_ref(), &[1, 2, 3, 4]);
    }

    #[test]
    fn t_pimage_33_plugin_image_response_maps_to_the_tauri_response() {
        // Arrange: 실제 SQLite + 임시 plugin-data 에 행·파일을 하나 만든다
        let dir = tempfile::TempDir::new().unwrap();
        let data = dir.path().join("MAMData");
        std::fs::create_dir_all(&data).unwrap();
        let db_path = data.join("mam.sqlite");
        let image_id = "0123456789abcdef0123456789abcdef";
        let body = b"RIFFxxxxWEBPfake".to_vec();
        {
            let mut conn = mam_db::open(&db_path).unwrap();
            mam_db::migrate(&mut conn, &data.join("backups"), &SystemClock).unwrap();
            let plugin_ref = mam_db::plugin_registry::ensure(&conn, "com.example.img").unwrap();
            conn.execute(
                "INSERT INTO plugin_images (plugin_ref, image_id, source, source_ref, bytes, width, height, fetched_at, last_used_at)
                 VALUES (?1, ?2, 'test', 'a.png', ?3, 1, 1, 1, 1)",
                (plugin_ref, image_id, i64::try_from(body.len()).unwrap()),
            )
            .unwrap();
        }
        let layout = PluginDataLayout::new(data.join("plugin-data"));
        let images = layout.ensure_images_dir("com.example.img").unwrap();
        std::fs::write(images.join(format!("{image_id}.webp")), &body).unwrap();
        let pool = DbPool::open(&db_path, 2).unwrap();
        let touch = TouchBuffer::new();

        // Act
        let ok = to_http(serve_plugin_image(
            &pool,
            &layout,
            &touch,
            1_000,
            &format!("/com.example.img/{image_id}"),
            None,
        ));
        let bad = to_http(serve_plugin_image(
            &pool, &layout, &touch, 1_000, "/a/b/c", None,
        ));

        // Assert: 200 + 고정 Content-Type·nosniff·ETag, 잘못된 경로는 400
        assert_eq!(ok.status(), StatusCode::OK);
        assert_eq!(ok.headers()["content-type"], "image/webp");
        assert_eq!(ok.headers()["x-content-type-options"], "nosniff");
        assert_eq!(ok.headers()["etag"], format!("\"{image_id}\""));
        assert_eq!(ok.body().as_ref(), body.as_slice());
        assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
        assert_eq!(PLUGIN_SCHEME, "mamplugin");
    }

    #[test]
    fn t_ipc_19b_invalid_status_and_header_values_never_panic() {
        // Arrange: 범위 밖 상태 코드, 줄바꿈이 든 헤더 값(헤더 주입 시도)
        let core = ProtoResponse {
            status: 99,
            headers: vec![
                ("X-Evil", "a\r\nSet-Cookie: x=1".to_string()),
                ("ETag", "\"ok\"".to_string()),
            ],
            body: Vec::new(),
        };

        // Act
        let r = to_http(core);

        // Assert: 상태는 500 으로 대체, 잘못된 헤더는 버리고 나머지는 유지
        assert_eq!(r.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert!(r.headers().get("x-evil").is_none());
        assert_eq!(r.headers()["etag"], "\"ok\"");
    }
}
