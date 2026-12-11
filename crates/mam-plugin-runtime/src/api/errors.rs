//! 런타임 오류 — command 경계(`src-tauri/src/plugin_errors.rs`)가 계약 코드로 바꾼다. 메시지에 호스트 경로를 싣지 않는다.

use mam_db::PoolError;
use mam_plugin_host::{InvokeError, ScopeTooLarge};
use mam_plugin_manifest::{EngineError, LocaleError, ManifestError, Permission};

#[derive(Debug, thiserror::Error)]
pub enum RunError {
    #[error("plugin not installed")]
    NotInstalled,
    /// 사용자가 껐거나 반복 결함으로 자동 비활성화됐다
    #[error("plugin disabled")]
    Disabled,
    #[error("unknown command or provider")]
    UnknownTarget,
    #[error("permission not granted")]
    PermissionDenied(Permission),
    #[error(transparent)]
    Scope(#[from] ScopeTooLarge),
    #[error(transparent)]
    Invoke(#[from] InvokeError),
}

#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error("path must be absolute")]
    NotAbsolute,
    #[error("path is not a directory")]
    NotADirectory,
    #[error("path overlaps the app data folder")]
    OverlapsDataDir,
    #[error("plugin.json not found")]
    ManifestMissing,
    #[error(transparent)]
    Manifest(#[from] ManifestError),
    #[error(transparent)]
    Engine(#[from] EngineError),
    #[error("invalid locale file `{file_stem}`: {source}")]
    Locale {
        file_stem: String,
        source: LocaleError,
    },
    #[error("main script not found")]
    MainMissing,
    #[error("main script is outside the plugin folder")]
    MainEscapes,
    #[error("main script is too large")]
    MainTooLarge,
    #[error("main script is not valid UTF-8")]
    MainNotUtf8,
    #[error("too many locale files")]
    TooManyLocaleFiles,
    #[error("plugin changed since it was inspected")]
    PreviewMismatch,
    #[error("unknown or undeclared permission")]
    UnknownPermission,
    /// 범위 설정 오류 - 빈 폴더 목록, 없는 폴더, 등록 해제 중인 폴더
    #[error("invalid plugin scope")]
    InvalidScope,
    #[error("plugin not installed")]
    NotInstalled,
    #[error("another plugin operation is in progress")]
    Busy,
    /// 기본 제공(동봉) 플러그인은 선언한 권한을 모두 허용해야 켤 수 있다 (AI 외부 전송용 `consent_required` 와 구분)
    #[error("all declared permissions must be granted to enable a bundled plugin")]
    ConsentRequired,
    /// 같은 `(targetShape, source)` 의 보강 provider 를 가진 다른 플러그인이 이미 켜져 있다 — 켜기를 거부한다 (Q6, 원천당 보강자 1개)
    #[error("another enabled plugin already provides the same enrichment")]
    EnrichmentConflict,
    /// 동봉 소스 복사 대상이 거부됐다 — 값은 계약 메시지 상수(`bundled_copy::MSG_*`)
    #[error("{0}")]
    InvalidDest(&'static str),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Db(#[from] PoolError),
}
