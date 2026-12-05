//! 비밀 값 래퍼 — `Debug` 는 값을 찍지 않고, drop 에서 메모리를 지운다. `Serialize`·`Clone`·`Display` 구현 없음.

use zeroize::Zeroize;

/// 호스트 내부 Rust 코드가 `expose()` 로만 읽는다. 플러그인 스크립트·로그·IPC 로 나가지 않는다
pub struct SecretValue(String);

impl SecretValue {
    pub(crate) fn new(value: String) -> Self {
        Self(value)
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretValue(***)")
    }
}

impl Drop for SecretValue {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SecretError {
    /// 선언하지 않은 플러그인이거나 manifest `secrets` 에 없는 키
    #[error("secret is not declared")]
    NotDeclared,
}
