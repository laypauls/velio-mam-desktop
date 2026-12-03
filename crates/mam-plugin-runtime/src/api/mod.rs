//! P5·P6 사이의 동결된 인터페이스 — 런타임(P6)이 구현하고 작업 실행기(P5)가 쓰는 trait, IPC DTO, 오류 타입.
//! 이 폴더는 골격 단계에서 완성됐다 — P5·P6 어느 쪽도 시그니처를 바꾸지 않는다(바꾸려면 메인 세션과 합의).

use std::sync::Arc;

use serde::Serialize;
use serde_json::Value;

mod dto;
mod errors;

pub use dto::*;
pub use errors::{InstallError, RunError};
pub use mam_plugin_host::{InvokeError, ScopeTooLarge};
pub use mam_plugin_manifest::{
    AssetKind, EngineError, LocaleError, ManifestError, Permission, PluginId,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ProviderKind {
    Metadata,
    Analysis,
    Export,
    /// 구성 보기 provider — 반환값(트리 경로)을 호스트가 `plugin_struct_*` 에 기록한다 (자동 실행 대상)
    Structure,
}

/// 구성 provider 의 manifest 값 — `ProviderSpec.structure`(실행·피드·집계)와 `PluginProviderInfo.structure`(IPC) 둘 다 쓴다
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StructOpts {
    /// 경로 길이 상한 (1..=4)
    pub max_depth: u8,
    /// 1단 노드가 이 수 미만이면 "분류되지 않음" 으로 합친다
    pub min_members: u32,
    /// 이 값 미만의 신뢰도는 "확인 필요"
    pub min_confidence: f64,
    /// 같은 폴더 파일이 바뀌면 형제를 다시 처리한다(`asset.read.location` 필요)
    pub uses_siblings: bool,
}

#[derive(Debug, Clone)]
pub struct ProviderSpec {
    pub plugin: PluginId,
    pub provider: String,
    pub kind: ProviderKind,
    /// 비어 있으면 모든 종류
    pub asset_kinds: Vec<AssetKind>,
    pub file_extension: Option<String>,
    /// `kind == Structure` 일 때만
    pub structure: Option<StructOpts>,
}

/// `PluginRuntime`(P6)이 구현하고 `PluginJobs`(P5)가 쓴다. P5 시험은 자체 구현을 쓴다.
pub trait ProviderInvoker: Send + Sync {
    /// 설치됨 + 활성 + 상태 Ok 인 플러그인의 Metadata/Analysis provider 만 (내보내기는 자동 실행하지 않는다)
    fn auto_providers(&self) -> Vec<ProviderSpec>;
    fn provider(&self, plugin: &str, provider: &str) -> Result<ProviderSpec, RunError>;
    /// `GrantRegistry` 기준 — 지금 이 권한이 유효한가
    fn allows(&self, plugin: &str, perm: Permission) -> bool;
    /// 블로킹 — 작업 스레드 또는 `spawn_blocking` 에서만. 자산을 정렬·중복 제거해 `InvokeScope` 를 만들고,
    /// 호출 중에는 런타임 락을 쥐지 않는다.
    fn invoke_provider(
        &self,
        plugin: &str,
        provider: &str,
        assets: Vec<i64>,
        params: Value,
    ) -> Result<Value, RunError>;
}

/// `PluginJobs`(P5)가 구현하고 `PluginRuntime`(P6)이 부른다. 기본 구현은 아무것도 하지 않아 P6 시험이 단독으로 돈다.
pub trait JobHooks: Send + Sync {
    /// 설정 커밋 뒤, 항목이 보이는 시점
    fn installed(&self, _plugin: &PluginId, _fresh: bool) {}
    /// `enabled=true` 커밋 + 권한 갱신 뒤
    fn enabled(&self, _plugin: &PluginId) {}
}

pub struct NoopHooks;
impl JobHooks for NoopHooks {}

pub const PLUGIN_CHANGED_EVENT: &str = "plugin://changed";
/// 구성 데이터 기록 알림 — 구성당 최대 1회/초, 마지막 변경은 반드시 1회 보낸다 (`jobs/struct_notify.rs`)
pub const STRUCT_CHANGED_EVENT: &str = "plugin://struct-changed";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StructChanged {
    pub plugin_id: String,
    pub provider_id: String,
}

pub type StructSink = Arc<dyn Fn(StructChanged) + Send + Sync>;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginChanged {
    pub plugin_id: String,
    pub reason: ChangeReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ChangeReason {
    Installed,
    Upgraded,
    Uninstalled,
    Enabled,
    Disabled,
    AutoDisabled,
    PermissionsChanged,
}

pub type ChangeSink = Arc<dyn Fn(PluginChanged) + Send + Sync>;
