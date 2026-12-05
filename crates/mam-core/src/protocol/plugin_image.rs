//! `mamplugin` 프로토콜 응답 로직 — `http://mamplugin.localhost/<plugin_id>/<image_id>` (Windows). 등록은 `src-tauri` 의 몫.
//!
//! DB 행(`plugin_images`)이 있는 파일만 응답한다. URL 의 어떤 문자열도 경로가 되지 않는다 — 경로는 검증한 `plugin_id` 와
//! [`ImageId`] 로만 만든다. 다른 플러그인의 `image_id` 는 행이 없어 404. 설치 여부는 보지 않는다(`keep_data` 제거 플러그인의
//! 이미지는 쓰는 화면이 없을 뿐).

use std::fs::{self, File};
use std::io::Read;
use std::time::{Duration, Instant};

use mam_db::{DbPool, PoolError};

use super::{ProtoResponse, common_headers};
use crate::plugin_files::images::{ImageId, TouchBuffer};
use crate::plugin_files::{PluginDataLayout, is_reparse_point, is_valid_plugin_id};

pub const PLUGIN_SCHEME: &str = "mamplugin";

const READ_WAIT: Duration = Duration::from_secs(1);
/// 한 응답으로 읽는 최대 크기 (저장 한도는 5 MiB 다운로드·재인코딩이라 이보다 작다)
const MAX_BODY: u64 = 16 * 1024 * 1024;

/// `/<plugin_id>/<image_id>` 응답. 잘못된 경로 400, 행·파일 없음·불일치 404, DB 읽기 대기 마감·풀 고갈 503,
/// `If-None-Match` 가 ETag(`"<image_id>"`)와 같으면 304 — 200·304 모두 사용 시각을 `touch` 에 기록한다.
pub fn serve_plugin_image(
    pool: &DbPool,
    layout: &PluginDataLayout,
    touch: &TouchBuffer,
    now_ms: i64,
    uri_path: &str,
    if_none_match: Option<&str>,
) -> ProtoResponse {
    let mut parts = uri_path.strip_prefix('/').unwrap_or(uri_path).split('/');
    let (Some(plugin_id), Some(raw_image), None) = (parts.next(), parts.next(), parts.next())
    else {
        return ProtoResponse::error(400);
    };
    let Some(image_id) = ImageId::parse(raw_image).filter(|_| is_valid_plugin_id(plugin_id)) else {
        return ProtoResponse::error(400);
    };

    let stored = pool.read_until(Instant::now() + READ_WAIT, |conn| {
        Ok(mam_db::plugin_images::serve_bytes(
            conn,
            plugin_id,
            image_id.as_str(),
        )?)
    });
    let bytes = match stored {
        Ok(Some(n)) => n,
        Ok(None) => return ProtoResponse::error(404),
        Err(PoolError::DeadlineExceeded | PoolError::ReadTimeout) => {
            return ProtoResponse::error(503);
        }
        Err(_) => {
            tracing::warn!(plugin_id, "plugin image lookup failed");
            return ProtoResponse::error(404);
        }
    };

    let etag = format!("\"{image_id}\"");
    let mut headers = common_headers();
    headers.push(("ETag", etag.clone()));
    headers.push(("Cache-Control", "private, max-age=604800, immutable".into()));
    if if_none_match.is_some_and(|v| {
        v.split(',')
            .any(|t| t.trim().trim_start_matches("W/") == etag)
    }) {
        touch.record(pool, plugin_id, &image_id, now_ms);
        return ProtoResponse {
            status: 304,
            headers,
            body: Vec::new(),
        };
    }

    let Some(body) = read_image(layout, plugin_id, &image_id, bytes) else {
        return ProtoResponse::error(404);
    };
    touch.record(pool, plugin_id, &image_id, now_ms);
    headers.push(("Content-Type", "image/webp".into()));
    headers.push(("Content-Length", body.len().to_string()));
    ProtoResponse {
        status: 200,
        headers,
        body,
    }
}

/// 사슬이 안전하고 일반 파일이며 길이가 행의 저장 크기와 같을 때만 읽는다 (아니면 `None` → 404)
fn read_image(
    layout: &PluginDataLayout,
    plugin_id: &str,
    image_id: &ImageId,
    expected: u64,
) -> Option<Vec<u8>> {
    layout.check_chain(plugin_id, true).ok()?;
    let path = layout.image_file(plugin_id, image_id).ok()?;
    let meta = fs::symlink_metadata(&path).ok()?;
    if is_reparse_point(&meta) || !meta.is_file() {
        return None;
    }
    if meta.len() != expected {
        tracing::warn!(
            plugin_id,
            "plugin image file length differs from its record"
        );
        return None;
    }
    if expected > MAX_BODY {
        return None;
    }
    let mut body = Vec::with_capacity(usize::try_from(expected).ok()?);
    File::open(&path)
        .ok()?
        .take(MAX_BODY + 1)
        .read_to_end(&mut body)
        .ok()?;
    (body.len() as u64 == expected).then_some(body)
}
