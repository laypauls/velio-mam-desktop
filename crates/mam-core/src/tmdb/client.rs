//! TMDB 클라이언트 — `TmdbHttp` 위에서 경로 템플릿·쿼리를 고정하고 상태 코드·응답을 3종 오류로 분류한다 (명세 §5.1).
//! 속도 제한·캐시는 호출자(워커·서비스)가 맡는다. 오류에는 URL·키·본문을 담지 않는다.

use std::sync::Arc;
use std::time::Duration;

use mam_db::tmdb::MediaType;
use serde_json::Value;

use super::auth::Auth;
use super::error::{ConfigKind, TmdbError, UnavailableKind};
use super::http::{
    MAX_BODY, PATH_CONFIGURATION, PATH_MOVIE, PATH_SEARCH_MULTI, PATH_SEASON, PATH_TV, TmdbHttp,
    TmdbRequest, TmdbResponse, TransportError,
};
use super::trim::{self, Candidate, Detail, Season};

pub const API_TIMEOUT: Duration = Duration::from_secs(10);
/// `Retry-After` 를 이 범위로 자른다 / 없거나 해석 못 하면 기본값
pub const RETRY_MIN: Duration = Duration::from_secs(1);
pub const RETRY_MAX: Duration = Duration::from_secs(600);
pub const RETRY_DEFAULT: Duration = Duration::from_secs(10);

pub struct TmdbClient {
    http: Arc<dyn TmdbHttp>,
    clock: crate::SharedClock,
}

impl TmdbClient {
    pub fn new(http: Arc<dyn TmdbHttp>, clock: crate::SharedClock) -> Self {
        Self { http, clock }
    }

    /// 키 확인용 `/3/configuration` 1건
    pub fn configuration(&self, auth: &Auth) -> Result<(), TmdbError> {
        self.call(auth, PATH_CONFIGURATION, vec![], vec![])
            .map(|_| ())
    }

    /// `/3/search/multi` page 1 — 인물 등은 축소 단계에서 버린다
    pub fn search(
        &self,
        auth: &Auth,
        query: &str,
        lang: &str,
    ) -> Result<Vec<Candidate>, TmdbError> {
        let q = vec![
            ("query", query.to_owned()),
            ("language", lang.to_owned()),
            ("include_adult", "false".to_owned()),
            ("page", "1".to_owned()),
        ];
        let body = self.call(auth, PATH_SEARCH_MULTI, vec![], q)?;
        trim::search_multi(&body).ok_or_else(invalid)
    }

    /// `/3/{tv|movie}/{id}` — `credits` 는 첫 언어 요청에서만 붙인다
    pub fn details(
        &self,
        auth: &Auth,
        media: MediaType,
        id: i64,
        lang: &str,
        with_credits: bool,
    ) -> Result<Detail, TmdbError> {
        let path = match media {
            MediaType::Tv => PATH_TV,
            MediaType::Movie => PATH_MOVIE,
        };
        let mut q = vec![("language", lang.to_owned())];
        if with_credits {
            q.push(("append_to_response", "credits".to_owned()));
        }
        let body = self.call(auth, path, vec![id.to_string()], q)?;
        trim::detail(&body, media, id).ok_or_else(invalid)
    }

    /// `/3/tv/{id}/season/{n}`
    pub fn season(
        &self,
        auth: &Auth,
        tv_id: i64,
        season: i64,
        lang: &str,
    ) -> Result<Season, TmdbError> {
        let q = vec![("language", lang.to_owned())];
        let body = self.call(
            auth,
            PATH_SEASON,
            vec![tv_id.to_string(), season.to_string()],
            q,
        )?;
        trim::season(&body, season).ok_or_else(invalid)
    }

    fn call(
        &self,
        auth: &Auth,
        path: &'static str,
        path_args: Vec<String>,
        query: Vec<(&'static str, String)>,
    ) -> Result<Value, TmdbError> {
        let req = TmdbRequest {
            path,
            path_args,
            query,
            auth,
            timeout: API_TIMEOUT,
        };
        let resp = self.http.get(&req).map_err(|e| match e {
            TransportError::Offline => TmdbError::Unavailable(UnavailableKind::Offline),
            TransportError::Timeout => TmdbError::Unavailable(UnavailableKind::Timeout),
            TransportError::TooLarge | TransportError::Other => invalid(),
        })?;
        self.classify(resp)
    }

    fn classify(&self, resp: TmdbResponse) -> Result<Value, TmdbError> {
        match resp.status {
            200..=299 => {
                if resp.body.len() > MAX_BODY {
                    return Err(invalid());
                }
                serde_json::from_slice(&resp.body).map_err(|_| invalid())
            }
            401 => Err(TmdbError::Config(ConfigKind::Rejected)),
            404 => Err(TmdbError::NotFound),
            429 => Err(TmdbError::Unavailable(UnavailableKind::RateLimited {
                retry_after: self.retry_after(resp.retry_after.as_deref()),
            })),
            500..=599 => Err(TmdbError::Unavailable(UnavailableKind::Server(resp.status))),
            _ => Err(invalid()), // 3xx(리다이렉트는 따라가지 않는다)·그 밖 4xx
        }
    }

    /// 초 또는 HTTP-date → 1초~10분. 없거나 해석 못 하면 10초
    fn retry_after(&self, raw: Option<&str>) -> Duration {
        let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
            return RETRY_DEFAULT;
        };
        let secs = if let Ok(n) = raw.parse::<u64>() {
            n
        } else if let Ok(date) = chrono::DateTime::parse_from_rfc2822(raw) {
            let wait_ms = date.timestamp_millis() - self.clock.now_ms();
            u64::try_from(wait_ms.max(0)).unwrap_or(0).div_ceil(1000)
        } else {
            return RETRY_DEFAULT;
        };
        Duration::from_secs(secs).clamp(RETRY_MIN, RETRY_MAX)
    }
}

fn invalid() -> TmdbError {
    TmdbError::Unavailable(UnavailableKind::InvalidResponse)
}
