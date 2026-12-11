//! 플러그인 런타임 — 레지스트리·설치/제거·provider 호출(P6)과 작업 대기열 연동(P5)을 한 crate 에 둔다.
//!
//! `mam-core` 는 플러그인을 모른다(`JobKind::Plugin` 변종만). 이 crate 는 실제 SQLite·워커로 Tauri 없이 시험할 수 있고,
//! `src-tauri` 만 이 crate 에 의존한다. 모듈 소유: `api` 골격(동결) / `runtime`·`install` P6 / `jobs` P5.

pub mod api;
pub mod install;
pub mod jobs;
pub mod runtime;

pub use api::*;
pub use jobs::{PluginJobs, PluginJobsDeps, RequeueError};
pub use mam_plugin_gateway::{
    EnrichTargets, EnricherDecl, FileIssue, FileIssueKind, GatewayConfig, SecretState, TreeDecl,
};
pub use mam_plugin_host::SystemClock as HostSystemClock;
pub use mam_plugin_manifest::{TMDB_API_KEY_SECRET, clean_text};

/// 문자열이 매니페스트 플러그인 ID 문법(`PluginId` — 점으로 나눈 2개 이상의 세그먼트)을 만족하는지.
/// 데이터 폴더 이름처럼 외부에서 온 이름을 ID 로 취급해도 되는지만 가린다(복원 후 정리가 `vacation`·`2024` 같은 폴더를 건드리지 않도록).
pub fn is_plugin_id(name: &str) -> bool {
    mam_plugin_manifest::PluginId::try_from(name).is_ok()
}
pub use install::bundled::LockRetry;
pub use runtime::{
    PluginRuntime, RuntimeDeps, SettingsCmdError, SettingsStatus, StructExcludeSpec,
    StructViewSpec, locate_worker, locate_worker_default,
};
