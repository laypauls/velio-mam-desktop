//! `contributes`·`activationEvents` 타입(검증·구축은 `contributions.rs`).

use serde::{Serialize, Serializer};

use crate::ids::{CommandId, ProviderId, TitleKey};
use crate::shapes::{self, ShapeDef, SourceDef};
use crate::when::WhenExpr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AssetKind {
    Image,
    Video,
    Audio,
}

impl AssetKind {
    pub(crate) fn parse(s: &str) -> Option<Self> {
        match s {
            "image" => Some(Self::Image),
            "video" => Some(Self::Video),
            "audio" => Some(Self::Audio),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActivationEvent {
    OnCommand(CommandId),
    OnProvider(ProviderId),
}

impl Serialize for ActivationEvent {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::OnCommand(id) => s.serialize_str(&format!("onCommand:{id}")),
            Self::OnProvider(id) => s.serialize_str(&format!("onProvider:{id}")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Contributes {
    pub commands: Vec<Command>,
    pub menus: Menus,
    pub providers: Providers,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Command {
    pub id: CommandId,
    pub title: TitleKey,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Menus {
    pub asset_context: Vec<MenuItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MenuItem {
    pub command: CommandId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub when: Option<WhenExpr>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Providers {
    pub metadata: Vec<Provider>,
    pub analysis: Vec<Provider>,
    pub export: Vec<ExportProvider>,
    pub structure: Vec<StructureProvider>,
    pub enrichment: Vec<EnrichmentProvider>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Provider {
    pub id: ProviderId,
    pub title: TitleKey,
    pub asset_kinds: Vec<AssetKind>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportProvider {
    pub id: ProviderId,
    pub title: TitleKey,
    pub asset_kinds: Vec<AssetKind>,
    pub file_extension: String,
}

/// 구성 보기(structure) provider — 자산을 트리 노드 경로로 분류한다(기록은 호스트가 한다).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StructureProvider {
    pub id: ProviderId,
    pub title: TitleKey,
    pub asset_kinds: Vec<AssetKind>,
    pub max_depth: u8,
    pub min_members: u32,
    pub min_confidence: f64,
    pub uses_siblings: bool,
    /// 이 구성의 "분류되지 않음"에서 뺄 같은 플러그인의 다른 구성 id (선언 순)
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub exclude_classified_by: Vec<ProviderId>,
    /// 선언한 결과 형태(`SHAPES` 의 이름). 생략하면 형태 없음(`attrs` 불가)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shape: Option<&'static str>,
}

impl StructureProvider {
    /// 선언한 `shape` 의 호스트 정의
    pub fn shape_def(&self) -> Option<&'static ShapeDef> {
        self.shape.and_then(shapes::shape_def)
    }
}

/// 보강(enrichment) provider — 구성 노드 1개를 외부 원천과 연결한다(자산 단위 작업이 아님).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EnrichmentProvider {
    pub id: ProviderId,
    pub title: TitleKey,
    /// 대상 구성의 형태(`SHAPES` 의 이름)
    pub target_shape: &'static str,
    /// 원천 이름(`SOURCES` 의 이름)
    pub source: &'static str,
}

impl EnrichmentProvider {
    pub fn target_shape_def(&self) -> Option<&'static ShapeDef> {
        shapes::shape_def(self.target_shape)
    }

    pub fn source_def(&self) -> Option<&'static SourceDef> {
        shapes::source_def(self.source)
    }
}
