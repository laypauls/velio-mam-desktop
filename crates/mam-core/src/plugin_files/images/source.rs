//! 허용 원천 — Phase B 가 TMDB 규칙(크기 화이트리스트·파일명 정규식)을 꽂을 확장 지점.
//!
//! 플러그인(또는 외부 응답)이 주는 것은 **식별자**일 뿐이고, URL 은 원천이 호스트 규칙으로 조립한다. 조립 결과는
//! [`AllowedUrl`] 생성자가 한 번 더 검사한다(https 전용, IP 리터럴·포트·사용자 정보 금지, 경로 문자 제한).

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

const MAX_URL_LEN: usize = 2048;

/// 원천이 식별자를 거부했다 — 사유(입력 인용)는 담지 않는다
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("source reference rejected")]
pub struct SourceRefError;

pub trait ImageSource: Send + Sync {
    /// `[a-z][a-z0-9-]{0,31}` — DB `source` 값
    fn name(&self) -> &'static str;
    /// 식별자 → 호스트가 조립한 URL. 규칙에 맞지 않으면 `Err`
    fn resolve(&self, source_ref: &str) -> Result<AllowedUrl, SourceRefError>;
}

/// 검사를 통과한 https URL
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowedUrl(String);

impl AllowedUrl {
    /// 호스트 `[a-z0-9.-]+`(IP 리터럴·포트·사용자 정보 금지), 경로 `/` 로 시작하고 `[A-Za-z0-9._/-]`, `..`·`//` 금지, 전체 길이 ≤ 2048
    pub fn https(host: &str, path: &str) -> Option<Self> {
        if !valid_host(host) || !valid_path(path) {
            return None;
        }
        let url = format!("https://{host}{path}");
        (url.len() <= MAX_URL_LEN).then_some(Self(url))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn valid_host(host: &str) -> bool {
    if host.is_empty()
        || host.len() > 253
        || !host
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
        || host.contains("..")
        || host.starts_with(['.', '-'])
        || host.ends_with(['.', '-'])
    {
        return false;
    }
    // 마지막 레이블이 숫자로 시작하면 IP 주소(점 표기·십진 정수 형태)로 해석될 수 있다 — 도메인 이름만 허용
    let last = host.rsplit('.').next().unwrap_or("");
    host.contains('.') && !last.starts_with(|c: char| c.is_ascii_digit())
}

fn valid_path(path: &str) -> bool {
    path.starts_with('/')
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'/' | b'-'))
        && !path.contains("..")
        && !path.contains("//")
}

fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    name.len() <= 32
        && chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// 이름 → 원천. 제품 빌드는 아무것도 등록하지 않는다(Phase B 가 `tmdb` 등록)
#[derive(Default)]
pub struct ImageSourceRegistry {
    map: RwLock<HashMap<&'static str, Arc<dyn ImageSource>>>,
}

impl ImageSourceRegistry {
    /// 이름 문법이 맞지 않으면 등록하지 않고 `false`. 같은 이름은 교체한다
    pub fn register(&self, source: Arc<dyn ImageSource>) -> bool {
        let name = source.name();
        if !valid_name(name) {
            return false;
        }
        self.map
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .insert(name, source);
        true
    }

    pub fn get(&self, name: &str) -> Option<Arc<dyn ImageSource>> {
        self.map
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .get(name)
            .cloned()
    }

    pub fn is_empty(&self) -> bool {
        self.map
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 분류: Validation(URL 조립 검사) / Boundary(길이)

    #[test]
    fn t_pimage_src_01_allowed_url_accepts_plain_https_and_rejects_dangerous_shapes() {
        assert!(AllowedUrl::https("image.tmdb.org", "/t/p/original/a1.jpg").is_some());
        for host in [
            "",
            "127.0.0.1",
            "1.2.3.4",
            "2130706433",
            "a.b:8080",
            "user@a.b",
            "[::1]",
            "A.com",
            "localhost",
            ".a.com",
            "a..com",
            "a.com.",
            "-a.com",
            "a.1",
        ] {
            assert!(AllowedUrl::https(host, "/a.png").is_none(), "host {host}");
        }
        for path in [
            "a.png", "/a/../b", "/a//b", "/a?x=1", "/a#f", "/a%2e", "/a b", "/a\\b", "/한",
        ] {
            assert!(AllowedUrl::https("img.test", path).is_none(), "path {path}");
        }
        let long = format!("/{}", "a".repeat(MAX_URL_LEN));
        assert!(AllowedUrl::https("img.test", &long).is_none());
    }

    #[test]
    fn t_pimage_src_02_registry_validates_names() {
        struct S(&'static str);
        impl ImageSource for S {
            fn name(&self) -> &'static str {
                self.0
            }
            fn resolve(&self, _: &str) -> Result<AllowedUrl, SourceRefError> {
                Err(SourceRefError)
            }
        }
        let reg = ImageSourceRegistry::default();
        assert!(reg.is_empty());
        assert!(reg.register(Arc::new(S("tmdb"))));
        assert!(!reg.register(Arc::new(S("Tmdb"))));
        assert!(!reg.register(Arc::new(S(""))));
        assert!(!reg.register(Arc::new(S("1abc"))));
        assert!(reg.get("tmdb").is_some());
        assert!(reg.get("other").is_none());
    }
}
