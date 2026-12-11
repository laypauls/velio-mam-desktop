//! TMDB HTTP 주입 trait — 이 crate 에는 네트워크 코드가 없다. 제품 구현은 `src-tauri` (ureq 3), 시험은 스텁.

use std::fmt;
use std::time::Duration;

use super::auth::Auth;

/// 고정 경로 템플릿 — `{}` 는 `path_args`(숫자만)로 순서대로 채운다. 호출자는 URL 을 줄 수 없다
pub const PATH_CONFIGURATION: &str = "/3/configuration";
pub const PATH_SEARCH_MULTI: &str = "/3/search/multi";
pub const PATH_TV: &str = "/3/tv/{}";
pub const PATH_MOVIE: &str = "/3/movie/{}";
pub const PATH_SEASON: &str = "/3/tv/{}/season/{}";

/// 응답 본문 상한 — 구현은 이 값 + 1 바이트까지만 읽고 넘으면 `TooLarge`
pub const MAX_BODY: usize = 2 * 1024 * 1024;

/// 요청 하나. `Debug` 는 경로 템플릿만 보여준다 (쿼리 문자열·인증은 숨김)
pub struct TmdbRequest<'a> {
    pub path: &'static str,
    /// 숫자만 (`{}` 자리)
    pub path_args: Vec<String>,
    pub query: Vec<(&'static str, String)>,
    pub auth: &'a Auth,
    pub timeout: Duration,
}

impl TmdbRequest<'_> {
    /// 템플릿에 인자를 채운 경로 (예: `/3/tv/1399/season/2`)
    pub fn rendered_path(&self) -> String {
        let mut out = String::with_capacity(self.path.len() + 16);
        let mut args = self.path_args.iter();
        let mut rest = self.path;
        while let Some(i) = rest.find("{}") {
            out.push_str(&rest[..i]);
            out.push_str(args.next().map_or("", String::as_str));
            rest = &rest[i + 2..];
        }
        out.push_str(rest);
        out
    }
}

impl fmt::Debug for TmdbRequest<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TmdbRequest")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

/// 응답 — 본문은 상한 안
#[derive(Debug, Clone)]
pub struct TmdbResponse {
    pub status: u16,
    /// `Retry-After` 헤더 원문
    pub retry_after: Option<String>,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportError {
    Offline,
    Timeout,
    TooLarge,
    Other,
}

pub trait TmdbHttp: Send + Sync {
    /// 계약: 호스트 `api.themoviedb.org` 고정(구현이 조립), https, 리다이렉트 0(3xx → status 그대로), 본문 `MAX_BODY + 1` 까지만
    /// (초과 → `TooLarge`), 쿠키 없음. V3 는 `api_key` 쿼리, Bearer 는 `Authorization` 헤더.
    /// 오류·`Debug` 에 URL·헤더·본문을 담지 않는다 (v3 키가 URL 에 있다)
    fn get(&self, req: &TmdbRequest<'_>) -> Result<TmdbResponse, TransportError>;
}
