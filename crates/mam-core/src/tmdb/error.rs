//! TMDB 오류 모델 (3종) — 메시지는 고정 문자열이며 URL·키·본문을 담지 않는다.

use std::fmt;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigKind {
    Missing,
    InvalidFormat,
    /// 401
    Rejected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnavailableKind {
    Offline,
    Timeout,
    RateLimited { retry_after: Duration },
    Server(u16),
    InvalidResponse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TmdbError {
    Config(ConfigKind),
    /// 404
    NotFound,
    Unavailable(UnavailableKind),
}

impl fmt::Display for TmdbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Config(ConfigKind::Missing) => "TMDB credential is missing",
            Self::Config(ConfigKind::InvalidFormat) => "TMDB credential has an invalid format",
            Self::Config(ConfigKind::Rejected) => "TMDB rejected the credential",
            Self::NotFound => "TMDB entry not found",
            Self::Unavailable(UnavailableKind::Offline) => "TMDB is unreachable (offline)",
            Self::Unavailable(UnavailableKind::Timeout) => "TMDB request timed out",
            Self::Unavailable(UnavailableKind::RateLimited { .. }) => "TMDB rate limit reached",
            Self::Unavailable(UnavailableKind::Server(_)) => "TMDB server error",
            Self::Unavailable(UnavailableKind::InvalidResponse) => {
                "TMDB returned an invalid response"
            }
        })
    }
}

impl std::error::Error for TmdbError {}
