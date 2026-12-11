//! TMDB 자격 증명 — 메모리에서 지워지는 `ApiKey` 와 형식 판별 (`Auth`).
//!
//! 키는 `Debug`·`Display`·직렬화 어디에도 값이 나오지 않는다(`ApiKey(***)`). 값은 [`ApiKey::expose`] 로만 꺼내며,
//! 호출자는 [`super::TmdbHttp`] 구현뿐이어야 한다(쿼리·헤더에 싣는다).

use std::fmt;

use zeroize::Zeroize;

/// 자격 증명 값 — `Drop` 에서 0 으로 덮는다. `Serialize` 를 구현하지 않는다
pub struct ApiKey(String);

impl ApiKey {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// 요청에 싣기 위한 원문 — 로그·오류에 넣지 말 것
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl Clone for ApiKey {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl Drop for ApiKey {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiKey(***)")
    }
}

/// 키 형식이 맞지 않는다 — 값은 담지 않는다
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyFormat;

impl fmt::Display for KeyFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TMDB credential has an invalid format")
    }
}

impl std::error::Error for KeyFormat {}

/// 인증 방식 — V3 는 `api_key` 쿼리, Bearer 는 `Authorization` 헤더 (조립은 `TmdbHttp` 구현)
#[derive(Debug, Clone)]
pub enum Auth {
    V3(ApiKey),
    Bearer(ApiKey),
}

const MAX_BEARER_LEN: usize = 1024;

impl Auth {
    /// trim 뒤 32자 hex(대소문자 무시) = V3, 점으로 나뉜 3조각 base64url 이고 1024자 이하 = Bearer, 그 밖은 `KeyFormat`
    pub fn parse(raw: &str) -> Result<Self, KeyFormat> {
        let s = raw.trim();
        if s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(Self::V3(ApiKey::new(s)));
        }
        let b64 = |p: &str| {
            !p.is_empty()
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        };
        let parts: Vec<&str> = s.split('.').collect();
        if s.len() <= MAX_BEARER_LEN && parts.len() == 3 && parts.iter().all(|p| b64(p)) {
            return Ok(Self::Bearer(ApiKey::new(s)));
        }
        Err(KeyFormat)
    }

    pub fn key(&self) -> &ApiKey {
        match self {
            Self::V3(k) | Self::Bearer(k) => k,
        }
    }

    /// 키 변경 감지용 지문(blake3 앞 16바이트) — 메모리에만 두고 로그에 남기지 않는다
    pub fn fingerprint(&self) -> [u8; 16] {
        let h = blake3::hash(self.key().expose().as_bytes());
        let mut out = [0u8; 16];
        out.copy_from_slice(&h.as_bytes()[..16]);
        out
    }
}
