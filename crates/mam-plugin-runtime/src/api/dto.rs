//! IPC DTO — TS 계약(`src/lib/ipc-contract-plugin.ts`)과 1:1. 모든 필드 camelCase.
//! 모양은 `src-tauri/src/plugin_ipc_fixture.json` 이 고정한다 (Rust·TS 시험이 같은 파일을 읽는다).

use mam_plugin_manifest::{AssetKind, Permission};
use serde::{Deserialize, Serialize};

use super::{ProviderKind, StructOpts};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginStatus {
    Ok,
    /// 패키지가 없거나 손상됐다 (목록에는 남는다)
    Broken,
    /// manifest 의 `engines.mam` 이 이 앱 버전과 맞지 않는다
    Incompatible,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum InstallChange {
    Install,
    Upgrade,
    Reinstall,
    Downgrade,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommandInfo {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginProviderInfo {
    pub id: String,
    pub title: String,
    pub kind: ProviderKind,
    pub asset_kinds: Vec<AssetKind>,
    pub file_extension: Option<String>,
    /// `kind == structure` 일 때만, 아니면 `null`
    pub structure: Option<StructOpts>,
    /// `kind == enrichment` 일 때만, 아니면 `null`
    pub enrichment: Option<PluginEnrichmentInfo>,
}

/// 보강 provider 의 대상 형태·원천 (`manifest` 의 `targetShape`·`source`)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginEnrichmentInfo {
    pub target_shape: &'static str,
    pub source: &'static str,
}

/// 자동 처리 범위 - `{"mode":"all"}` 또는 `{"mode":"folders","folderIds":[1,2]}`. 수동 실행(메뉴 명령·내보내기)에는 적용하지 않는다.
/// 읽기에서 `folderIds` 가 비면 "선택 폴더가 모두 제거됨" - 자동 처리가 멈춘다(전체로 복귀하지 않는다).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(
    tag = "mode",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum PluginScope {
    #[default]
    All,
    Folders {
        folder_ids: Vec<i64>,
    },
}

/// 설치 출처 - `bundled` 는 앱이 동봉한(기본 제공) 플러그인. 설정 키 `plugin_origin:<id>` 가 없으면 `user`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    Bundled,
    #[default]
    User,
}

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bundled => "bundled",
            Self::User => "user",
        }
    }

    /// 저장 원문 -> 출처. `bundled` 가 아니면(없음·손상 포함) `user` - 사용자 수정본 보호 쪽으로 닫는다
    pub fn parse(raw: Option<&str>) -> Self {
        if raw == Some("bundled") {
            Self::Bundled
        } else {
            Self::User
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginInfo {
    pub id: String,
    pub version: String,
    pub display_name: String,
    pub description: Option<String>,
    pub status: PluginStatus,
    pub enabled: bool,
    /// 항상 true — v1 은 서명 검증이 없다
    pub unsigned: bool,
    pub permissions: Vec<Permission>,
    pub granted: Vec<Permission>,
    pub commands: Vec<CommandInfo>,
    pub providers: Vec<PluginProviderInfo>,
    pub installed_at: i64,
    pub worker_available: bool,
    /// 자동 처리 범위 (설치돼 있고 범위 행이 없으면 `all`)
    pub scope: PluginScope,
    pub origin: Origin,
    /// 같은 id 의 동봉본이 있다 (되돌리기·편집용 복사본 가능)
    pub bundled_available: bool,
    /// 은퇴한 동봉 플러그인이면 통합된 플러그인 id (동봉 출처 설치본만 — 사용자가 직접 설치한 같은 id 는 `None`)
    pub retired_into: Option<String>,
    /// 이관 안내 — 이 플러그인으로 은퇴한 플러그인의 연결을 복사했고 사용자가 아직 닫지 않았을 때만
    pub merge_notice: Option<MergeNotice>,
    /// 겹칠 때 처리 순서 (설정 파일 예약 키 `order`, 0..=9999, 없거나 무효면 템플릿 기본 → 100). 작을수록 먼저
    pub order: i32,
}

/// 은퇴한 플러그인에서 연결을 이관받은 직후의 1회 안내 (`plugin_dismiss_merge_notice` 로 닫는다)
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeNotice {
    /// 이관된 연결(`linked`) 수 — 동의하면 복원되는 건수
    pub links: i64,
}

/// 동봉 플러그인 목록 항목 (설치 여부와 무관)
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BundledPluginInfo {
    pub id: String,
    pub version: String,
    pub display_name: String,
    pub installed: bool,
    /// 사용자가 제거해 시작 시 다시 설치하지 않는 상태
    pub removed: bool,
}

/// `plugin_copy_bundled_source` 결과
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BundledCopyResult {
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledSummary {
    pub version: String,
    pub granted: Vec<Permission>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginPreview {
    pub id: String,
    pub version: String,
    pub display_name: String,
    pub description: Option<String>,
    pub permissions: Vec<Permission>,
    pub commands: Vec<CommandInfo>,
    pub providers: Vec<PluginProviderInfo>,
    pub unsigned: bool,
    pub installed: Option<InstalledSummary>,
    pub change: InstallChange,
    pub added_permissions: Vec<Permission>,
    /// 설치돼 있지 않아도 같은 ID 의 보존 데이터(KV·작업)가 남아 있다 — 동의 대화상자가 덮어쓰기 경고를 띄운다
    pub has_kept_data: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MenuItemInfo {
    pub plugin_id: String,
    pub command_id: String,
    pub title: String,
    /// manifest 원문 — UI 가 평가한다 (보안 경계가 아니다)
    pub when: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportProviderInfo {
    pub plugin_id: String,
    pub provider_id: String,
    pub title: String,
    pub file_extension: String,
    pub asset_kinds: Vec<AssetKind>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginContributions {
    pub menu_items: Vec<MenuItemInfo>,
    pub export_providers: Vec<ExportProviderInfo>,
}

/// 메뉴 명령 결과 — 문자열이면 제어 문자를 제거하고 200자로 자른 메시지, 아니면 `null`
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginCommandResult {
    pub message: Option<String>,
}

// ---- P5 command 결과 (골격에서 함께 고정) ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunAllResult {
    pub started: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportResult {
    pub bytes_written: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginTaskCount {
    pub plugin_id: String,
    pub pending: u64,
    pub failed: u64,
}

impl From<mam_db::plugin_scope::Scope> for PluginScope {
    fn from(s: mam_db::plugin_scope::Scope) -> Self {
        match s {
            mam_db::plugin_scope::Scope::All => Self::All,
            mam_db::plugin_scope::Scope::Folders(folder_ids) => Self::Folders { folder_ids },
        }
    }
}

impl From<PluginScope> for mam_db::plugin_scope::Scope {
    fn from(s: PluginScope) -> Self {
        match s {
            PluginScope::All => Self::All,
            PluginScope::Folders { folder_ids } => Self::Folders(folder_ids),
        }
    }
}
