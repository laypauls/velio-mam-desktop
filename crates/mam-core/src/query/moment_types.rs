//! 장면 검색(자막 구간) 계약 타입 — 프론트 `src/lib/ipc-contract-moments.ts` 와 1:1 (serde camelCase).
//! 설계: `docs/requests/2026-11/20261129-131343-architect-moment-search-design.md` §3.

use serde::{Deserialize, Serialize};

use super::{AssetSummary, SearchFilters, SearchMode};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MomentMedia {
    All,
    Video,
    Audio,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MomentSort {
    Relevance,
    FileName,
    CapturedAt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MomentSource {
    Subtitle,
    Scene,
    Approx,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MomentScope {
    pub media: MomentMedia,
    pub excluded_folder_ids: Vec<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MomentSearchRequest {
    pub query: String,
    pub scope: MomentScope,
    /// `media_types` 는 비어야 하고 `folder` 는 `None` (범위는 `scope` 로 정한다)
    pub filters: SearchFilters,
    pub sort: MomentSort,
    #[serde(default)]
    pub mode: Option<SearchMode>,
    #[serde(default)]
    pub moment_min_ms: Option<i64>,
    #[serde(default)]
    pub moment_max_ms: Option<i64>,
    /// 페이지당 파일 묶음 수 1..=100
    pub limit: i64,
    #[serde(default)]
    pub cursor: Option<String>,
}

/// C 단계(화면 검색)용 프레임 참조 — A·B 단계는 항상 `None`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MomentFrameRef {
    /// `"scene"` | `"strip"`
    pub kind: String,
    pub index: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MomentHit {
    pub asset_id: i64,
    pub start_ms: i64,
    pub end_ms: i64,
    pub source: MomentSource,
    /// 자막 구간이면 항상 `Some` — 분석기와 같은 NFKC 정규화 문자열
    pub text: Option<String>,
    /// `text` 안 UTF-16 `[시작, 끝)`
    pub highlights: Vec<[u32; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame: Option<MomentFrameRef>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MomentPage {
    /// 묶음 순서 -> 묶음 안 시각순
    pub items: Vec<MomentHit>,
    /// 이 페이지의 묶음 순서 그대로
    pub assets: Vec<AssetSummary>,
    /// 병합 후 장면 수 (상위 1,000 히트 기준)
    pub total: i64,
    pub total_files: i64,
    /// 원시 히트가 1,000개에 걸렸다
    pub total_is_capped: bool,
    pub next_cursor: Option<String>,
    pub took_ms: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub degraded: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MomentCoverageRequest {
    pub scope: MomentScope,
    pub filters: SearchFilters,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MomentCoverage {
    pub subtitled: i64,
    pub total: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SubtitleExportFormat {
    Srt,
    Vtt,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleExportResult {
    pub bytes_written: i64,
    pub inside_managed_folder: bool,
}
