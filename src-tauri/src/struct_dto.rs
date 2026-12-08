//! 구성 보기 command 의 공용 조각 — 실패 타입과 단일 오류 변환(`struct_error`), 인자 검사, manifest 값 해석, 응답 DTO.
//! 본문은 `struct_api::StructApi`, Tauri 연결은 `struct_commands`.

use mam_core::plugin_struct::{ExcludeRef, StructParams};
use mam_core::scan::IngestError;
use mam_plugin_runtime::{
    AssetKind, PluginRuntime, ProviderInvoker, ProviderKind, ProviderSpec, RunError, StructOpts,
    StructViewSpec,
};
use serde::Serialize;

use crate::error::{CommandError, ErrorCode};

const MAX_ID_CHARS: usize = 256;

/// 구성 command 의 실패 — [`struct_error`] 가 계약 `ErrorCode` 로 바꾼다
#[derive(Debug)]
pub(crate) enum StructFail {
    Run(RunError),
    Ingest(IngestError),
    Invalid(&'static str),
}

impl From<RunError> for StructFail {
    fn from(e: RunError) -> Self {
        Self::Run(e)
    }
}

impl From<IngestError> for StructFail {
    fn from(e: IngestError) -> Self {
        Self::Ingest(e)
    }
}

/// 구성 command 오류 변환의 유일한 자리 (명세 §7.2 오류 열). 플러그인 제공 텍스트·경로는 싣지 않는다.
pub(crate) fn struct_error(e: StructFail) -> CommandError {
    match e {
        StructFail::Invalid(what) => {
            CommandError::new(ErrorCode::InvalidInput, format!("invalid input: {what}"))
        }
        // 활성이 아닌 플러그인·없는 구성 — 플러그인 런타임의 표(`plugin_errors.rs`)와 같다
        StructFail::Run(e) => e.into(),
        // `NotFound`(없는 구성·노드·합친 기록) / `InvalidInput`(깊이 다름·순환·상한 …) 는 코어 오류 표를 따른다
        StructFail::Ingest(e) => e.into(),
    }
}

pub(crate) fn check_id(s: &str) -> Result<(), StructFail> {
    if s.is_empty() || s.chars().count() > MAX_ID_CHARS || s.contains('\0') {
        return Err(StructFail::Invalid("id"));
    }
    Ok(())
}

pub(crate) fn check_node(n: i64) -> Result<i64, StructFail> {
    if n < 1 {
        return Err(StructFail::Invalid("nodeId"));
    }
    Ok(n)
}

/// 자산 id 목록 검사 — 각 id ≥ 1, 개수 `1..=max`(`allow_empty` 이면 빈 목록도 허용). 중복은 순서를 지키며 제거한다
pub(crate) fn check_assets(
    ids: Vec<i64>,
    max: usize,
    allow_empty: bool,
) -> Result<Vec<i64>, StructFail> {
    if ids.len() > max || (!allow_empty && ids.is_empty()) || ids.iter().any(|a| *a < 1) {
        return Err(StructFail::Invalid("assetIds"));
    }
    let mut seen = std::collections::HashSet::new();
    Ok(ids.into_iter().filter(|a| seen.insert(*a)).collect())
}

pub(crate) fn kind_name(k: AssetKind) -> String {
    match k {
        AssetKind::Image => "image",
        AssetKind::Video => "video",
        AssetKind::Audio => "audio",
    }
    .to_owned()
}

/// manifest 값 -> 집계·갤러리 값 (`view` = `PluginRuntime::struct_view_spec` 의 제외 대상 선언)
pub(crate) fn params_from(
    kinds: &[AssetKind],
    opts: StructOpts,
    view: &StructViewSpec,
) -> StructParams {
    StructParams {
        asset_kinds: kinds.iter().copied().map(kind_name).collect(),
        min_members: opts.min_members,
        min_confidence: opts.min_confidence,
        exclude_by: view
            .exclude
            .iter()
            .map(|x| ExcludeRef {
                provider_id: x.provider_id.clone(),
                asset_kinds: x.asset_kinds.iter().copied().map(kind_name).collect(),
                min_confidence: x.min_confidence,
            })
            .collect(),
    }
}

/// manifest 구성 provider -> 집계·갤러리 값. 구성 provider 가 아니면 `None`
pub(crate) fn params_of_spec(spec: &ProviderSpec, view: &StructViewSpec) -> Option<StructParams> {
    if spec.kind != ProviderKind::Structure {
        return None;
    }
    Some(params_from(&spec.asset_kinds, spec.structure?, view))
}

/// 검색 분기용 — 활성·Ok·구성 provider 가 아니면 `None` (제목은 쓰지 않으므로 로케일은 `en`)
pub(crate) fn resolve_params(
    rt: &PluginRuntime,
    plugin: &str,
    provider: &str,
) -> Option<StructParams> {
    let spec = rt.provider(plugin, provider).ok()?;
    let view = rt.struct_view_spec(plugin, provider, "en").ok()?;
    params_of_spec(&spec, &view)
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StructTreeInfo {
    pub plugin_id: String,
    pub provider_id: String,
    /// 번역된 구성 제목
    pub title: String,
    /// 번역된 플러그인 이름 (툴팁)
    pub plugin_name: String,
    pub max_depth: u8,
    pub classified: i64,
    pub unclassified: i64,
    pub review: i64,
    pub unprocessed: i64,
    /// 범위(전역·그룹) 집계의 1단 표시 노드 수 — 그룹이 인식한 시리즈 수 (집계가 없으면 0)
    pub root_count: i64,
    /// 이 구성의 unclassified 에서 뺀 같은 플러그인의 다른 구성 (선언 순)
    pub excluded_by: Vec<StructExcludedBy>,
    /// 이 트리를 보강하는 원천 — 켜짐 ∧ 상태 Ok ∧ shape 일치 ∧ 원천 권한(동의) 허용인 보강 provider + 레거시 자기 보강. 동의 전에는 빈 배열
    pub enrichments: Vec<EnrichmentRef>,
}

/// 트리를 보강하는 플러그인 하나 — `plugin_id` 는 동의·키·캐시·포스터 이미지의 주체(노드 소유자와 다를 수 있다)
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EnrichmentRef {
    pub plugin_id: String,
    /// 원천 이름 (1차 `"tmdb"`)
    pub source: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StructExcludedBy {
    pub provider_id: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StructMergeInfo {
    pub node_id: i64,
    pub title: String,
}

/// 그룹 시리즈 그리드의 카드 한 장 (`struct_group_series`)
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StructSeriesItem {
    pub plugin_id: String,
    pub provider_id: String,
    pub node_id: i64,
    pub title: String,
    /// 하위 포함 건수 (그룹 범위)
    pub count: i64,
    /// 노드 소속 중 구성 정렬 첫 자산 (표시 대상이 없으면 `null`)
    pub cover_asset_id: Option<i64>,
    /// 이 트리의 보강 원천 — 비어 있지 않으면 화면이 linked 노드만 포스터를 조회한다 (`StructTreeInfo.enrichments` 와 같은 계산)
    pub enrichments: Vec<EnrichmentRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StructSeriesPage {
    pub items: Vec<StructSeriesItem>,
    pub next_cursor: Option<String>,
    pub total: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StructUpdated {
    pub updated: usize,
}
