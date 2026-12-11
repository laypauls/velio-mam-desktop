//! TMDB 제품 HTTP — `ureq 3`(rustls). 두 구현: API(`UreqTmdbHttp`, `api.themoviedb.org`)와 이미지(`UreqImageFetcher`, `image.tmdb.org`).
//!
//! 계약 (`mam_core::tmdb::TmdbHttp`·`ImageFetcher`): 호스트는 코드에 고정(호출자는 URL 을 줄 수 없다), https 전용, **리다이렉트를 따라가지 않는다**
//! (3xx 는 그대로 돌려준다), 본문은 상한까지만 읽는다(초과 → `TooLarge`), 쿠키 저장소 없음. 오류·`Debug` 에 URL·헤더·본문을 담지 않는다 —
//! v3 API 키는 URL 쿼리(`api_key`)에 실리므로 URL 은 이 파일 밖으로 나가지 않는다. 시험은 로컬 소켓 서버만 쓴다(실제 TMDB 호출 없음).

use std::fmt::Write as _;
use std::time::Duration;

use mam_core::plugin_files::images::{AllowedUrl, FetchError, ImageFetcher};
use mam_core::tmdb::http::MAX_BODY;
use mam_core::tmdb::{Auth, TmdbHttp, TmdbRequest, TmdbResponse, TransportError};

pub const API_ORIGIN: &str = "https://api.themoviedb.org";
/// 이미지 호스트 규칙 (I4) — `TmdbImageSource` 가 조립한 URL 이 이 호스트가 아니면 보내지 않는다
pub const IMAGE_HOST_PREFIX: &str = "https://image.tmdb.org/";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const USER_AGENT: &str = "velio-desktop";

fn agent(https_only: bool) -> ureq::Agent {
    ureq::Agent::config_builder()
        .max_redirects(0)
        .http_status_as_error(false)
        .https_only(https_only)
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .user_agent(USER_AGENT)
        .build()
        .into()
}

/// RFC 3986 unreserved 만 그대로 두고 나머지는 UTF-8 바이트별 `%XX`
fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

fn build_url(origin: &str, req: &TmdbRequest<'_>) -> String {
    let mut url = format!("{origin}{}", req.rendered_path());
    let mut sep = '?';
    for (k, v) in &req.query {
        let _ = write!(url, "{sep}{k}={}", encode(v));
        sep = '&';
    }
    if let Auth::V3(key) = req.auth {
        let _ = write!(url, "{sep}api_key={}", encode(key.expose()));
    }
    url
}

fn map_transport(e: &ureq::Error) -> TransportError {
    use std::io::ErrorKind as K;
    use ureq::Error as E;
    match e {
        E::Timeout(_) => TransportError::Timeout,
        E::ConnectionFailed | E::HostNotFound => TransportError::Offline,
        E::BodyExceedsLimit(_) => TransportError::TooLarge,
        E::Io(io) if io.kind() == K::TimedOut => TransportError::Timeout,
        E::Io(io)
            if matches!(
                io.kind(),
                K::ConnectionRefused | K::ConnectionReset | K::ConnectionAborted | K::NotConnected
            ) =>
        {
            TransportError::Offline
        }
        _ => TransportError::Other,
    }
}

pub struct UreqTmdbHttp {
    agent: ureq::Agent,
    origin: String,
}

impl Default for UreqTmdbHttp {
    fn default() -> Self {
        Self::new()
    }
}

impl UreqTmdbHttp {
    pub fn new() -> Self {
        Self {
            agent: agent(true),
            origin: API_ORIGIN.to_owned(),
        }
    }

    /// 시험 전용 — 로컬 서버(http)로 보낸다
    #[cfg(test)]
    pub(crate) fn for_test(origin: &str) -> Self {
        Self {
            agent: agent(false),
            origin: origin.to_owned(),
        }
    }
}

impl TmdbHttp for UreqTmdbHttp {
    fn get(&self, req: &TmdbRequest<'_>) -> Result<TmdbResponse, TransportError> {
        let mut builder = ureq::http::Request::builder()
            .method("GET")
            .uri(build_url(&self.origin, req))
            .header("Accept", "application/json");
        if let Auth::Bearer(key) = req.auth {
            builder = builder.header("Authorization", format!("Bearer {}", key.expose()));
        }
        let request = builder.body(()).map_err(|_| TransportError::Other)?;
        let request = self
            .agent
            .configure_request(request)
            .timeout_global(Some(req.timeout))
            .build();
        let mut response = self.agent.run(request).map_err(|e| map_transport(&e))?;
        let status = response.status().as_u16();
        let retry_after = response
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        // 성공 응답만 본문을 읽는다 (오류 본문은 쓰지 않는다). ureq 의 상한은 "그 바이트에 닿으면 오류" 라서 상한 + 1 을 준다
        let body = if (200..300).contains(&status) {
            response
                .body_mut()
                .with_config()
                .limit(MAX_BODY as u64 + 1)
                .read_to_vec()
                .map_err(|e| map_transport(&e))?
        } else {
            Vec::new()
        };
        Ok(TmdbResponse {
            status,
            retry_after,
            body,
        })
    }
}

pub struct UreqImageFetcher {
    agent: ureq::Agent,
    host_prefix: String,
}

impl Default for UreqImageFetcher {
    fn default() -> Self {
        Self::new()
    }
}

impl UreqImageFetcher {
    pub fn new() -> Self {
        Self {
            agent: agent(true),
            host_prefix: IMAGE_HOST_PREFIX.to_owned(),
        }
    }

    /// 시험 전용 — 로컬 서버(http)에서 받는다
    #[cfg(test)]
    pub(crate) fn for_test(host_prefix: &str) -> Self {
        Self {
            agent: agent(false),
            host_prefix: host_prefix.to_owned(),
        }
    }

    fn fetch(&self, url: &str, max_bytes: u64, timeout: Duration) -> Result<Vec<u8>, FetchError> {
        // I4: 이미지 호스트가 아니면 연결하지 않는다 (원천이 조립한 URL 이어도 한 번 더 확인)
        if !url.starts_with(&self.host_prefix) {
            return Err(FetchError::Other);
        }
        let request = ureq::http::Request::builder()
            .method("GET")
            .uri(url)
            .header("Accept", "image/*")
            .body(())
            .map_err(|_| FetchError::Other)?;
        let request = self
            .agent
            .configure_request(request)
            .timeout_global(Some(timeout))
            .build();
        let mut response = self
            .agent
            .run(request)
            .map_err(|e| match map_transport(&e) {
                TransportError::Offline => FetchError::Offline,
                TransportError::Timeout => FetchError::Timeout,
                TransportError::TooLarge => FetchError::TooLarge,
                TransportError::Other => FetchError::Other,
            })?;
        let status = response.status().as_u16();
        match status {
            200..=299 => response
                .body_mut()
                .with_config()
                .limit(max_bytes.saturating_add(1))
                .read_to_vec()
                .map_err(|e| match map_transport(&e) {
                    TransportError::Offline => FetchError::Offline,
                    TransportError::Timeout => FetchError::Timeout,
                    TransportError::TooLarge => FetchError::TooLarge,
                    TransportError::Other => FetchError::Other,
                }),
            300..=399 => Err(FetchError::Redirect),
            other => Err(FetchError::Status(other)),
        }
    }
}

impl ImageFetcher for UreqImageFetcher {
    fn get(
        &self,
        url: &AllowedUrl,
        max_bytes: u64,
        timeout: Duration,
    ) -> Result<Vec<u8>, FetchError> {
        self.fetch(url.as_str(), max_bytes, timeout)
    }
}

#[cfg(test)]
#[path = "tmdb_http_tests.rs"]
mod tests;
