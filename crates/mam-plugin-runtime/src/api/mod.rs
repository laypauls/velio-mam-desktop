//! P5·P6 사이의 동결된 인터페이스 — 런타임(P6)이 구현하고 작업 실행기(P5)가 쓰는 trait, IPC DTO, 오류 타입.
//! 이 폴더는 골격 단계에서 완성됐다 — P5·P6 어느 쪽도 시그니처를 바꾸지 않는다(바꾸려면 메인 세션과 합의).

use std::sync::Arc;

use serde::Serialize;
use serde_json::Value;

mod dto;
mod errors;

pub use dto::*;
pub use errors::{InstallError, RunError};
pub use mam_plugin_host::{InvokeError, NodeScope, ScopeTooLarge};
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
    /// 보강 provider — 구성 노드 1개를 외부 원천과 연결한다. 자산 단위 작업(`plugin_tasks`)을 만들지 않는다
    Enrichment,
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
    /// manifest 가 선언한 결과 형태(`SHAPES` 이름) — 없으면 `null`. 시리즈 그리드가 `series` 구성만 모으고, 보강 provider 의 대상이 된다
    pub shape: Option<&'static str>,
}

/// 보강 provider 의 manifest 값 — 대상 구성 shape 와 원천 (`ProviderSpec.enrichment`)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnrichSpec {
    /// `mam_plugin_manifest::SHAPES` 의 이름
    pub target_shape: &'static str,
    /// `mam_plugin_manifest::SOURCES` 의 이름 — 결과의 `link.source` 가 같아야 하고, 이 원천의 권한이 허용돼야 호출한다
    pub source: &'static str,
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
    /// `kind == Structure` 이고 manifest 가 `shape` 를 선언했을 때만 — 있어야 결과의 `attrs` 를 기록한다 (IPC DTO 에는 싣지 않는다)
    pub shape: Option<&'static str>,
    /// `kind == Enrichment` 일 때만
    pub enrichment: Option<EnrichSpec>,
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
    /// 블로킹 — 보강 provider 를 노드 범위로 호출한다. 호출 범위의 자산은 0개이고 `node` 가 `InvokeScope.node` 가 된다
    /// (`meta.search`·`meta.details` 의 미스 대기자가 이 노드 작업이 된다). 기본 구현은 지원하지 않는다
    fn invoke_enrichment(
        &self,
        _plugin: &str,
        _provider: &str,
        _node: NodeScope,
        _params: Value,
    ) -> Result<Value, RunError> {
        Err(RunError::UnknownTarget)
    }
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
