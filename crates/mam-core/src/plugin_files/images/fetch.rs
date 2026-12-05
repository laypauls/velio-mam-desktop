//! 이미지 HTTP 주입 trait. 제품 구현(ureq 3: 리다이렉트 0·본문 상한·rustls)은 원천이 처음 생기는 Phase B 에서 만든다.
//! 시험은 URL → 응답 표를 가진 Stub 만 쓴다 — 실제 네트워크 호출 0건.

use std::time::Duration;

use super::source::AllowedUrl;

/// 전송 실패 종류 — 응답 본문·헤더·URL 은 담지 않는다
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchError {
    Offline,
    Timeout,
    /// 2xx 가 아닌 응답
    Status(u16),
    /// 3xx — 따라가지 않는다
    Redirect,
    /// 본문이 `max_bytes` 를 넘음
    TooLarge,
    Other,
}

pub trait ImageFetcher: Send + Sync {
    /// 계약: 리다이렉트를 따라가지 않는다(3xx → `Redirect`), 본문은 `max_bytes + 1` 바이트까지만 읽는다(초과 → `TooLarge`),
    /// 쿠키·인증 헤더를 보내지 않는다, 2xx 가 아니면 `Status(code)`
    fn get(
        &self,
        url: &AllowedUrl,
        max_bytes: u64,
        timeout: Duration,
    ) -> Result<Vec<u8>, FetchError>;
}
