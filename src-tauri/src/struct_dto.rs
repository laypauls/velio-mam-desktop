//! 구성 보기 command 의 공용 조각 — 실패 타입과 단일 오류 변환(`struct_error`), 인자 검사, manifest 값 해석, 응답 DTO.
//! 본문은 `struct_api::StructApi`, Tauri 연결은 `struct_commands`.

use mam_core::plugin_struct::StructParams;
use mam_core::scan::IngestError;
use mam_plugin_runtime::{AssetKind, ProviderInvoker, ProviderKind, ProviderSpec, RunError};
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

/// manifest 구성 provider -> 집계·갤러리 값. 구성 provider 가 아니면 `None`
pub(crate) fn params_of_spec(spec: &ProviderSpec) -> Option<StructParams> {
    if spec.kind != ProviderKind::Structure {
        return None;
    }
    let opts = spec.structure?;
    Some(StructParams {
        asset_kinds: spec.asset_kinds.iter().copied().map(kind_name).collect(),
        min_members: opts.min_members,
        min_confidence: opts.min_confidence,
    })
}

/// 검색 분기용 — 활성·Ok·구성 provider 가 아니면 `None`
pub(crate) fn resolve_params(
    invoker: &dyn ProviderInvoker,
    plugin: &str,
    provider: &str,
) -> Option<StructParams> {
    params_of_spec(&invoker.provider(plugin, provider).ok()?)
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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StructMergeInfo {
    pub node_id: i64,
    pub title: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StructUpdated {
    pub updated: usize,
}
