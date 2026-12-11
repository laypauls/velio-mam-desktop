//! 구성 보기 추가 manifest 값 (`excludeClassifiedBy`) — 동결 `api::StructOpts`·`ProviderSpec` 은 바꾸지 않는다.

use crate::api::{AssetKind, RunError};

use super::{PluginRuntime, l10n};

/// 이 구성의 "분류되지 않음"에서 뺄 같은 플러그인의 다른 구성 한 개
#[derive(Debug, Clone, PartialEq)]
pub struct StructExcludeSpec {
    pub provider_id: String,
    /// 번역된 구성 제목 (`[locale, "en"]`, 없으면 id)
    pub title: String,
    pub asset_kinds: Vec<AssetKind>,
    pub min_confidence: f64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct StructViewSpec {
    /// 선언 순
    pub exclude: Vec<StructExcludeSpec>,
}

impl PluginRuntime {
    /// 게이트·오류 순서는 `ProviderInvoker::provider` 와 같다: 미설치 `NotInstalled`, 꺼짐·깨짐 `Disabled`,
    /// 구성 provider 아님 `UnknownTarget`
    pub fn struct_view_spec(
        &self,
        plugin: &str,
        provider: &str,
        locale: &str,
    ) -> Result<StructViewSpec, RunError> {
        let entry = self.runnable(plugin)?;
        let pkg = entry.pkg.as_ref().ok_or(RunError::Disabled)?;
        let list = &pkg.manifest.contributes.providers.structure;
        let me = list
            .iter()
            .find(|x| x.id.as_str() == provider)
            .ok_or(RunError::UnknownTarget)?;
        let exclude = me
            .exclude_classified_by
            .iter()
            .filter_map(|id| list.iter().find(|x| x.id == *id))
            .map(|q| StructExcludeSpec {
                provider_id: q.id.to_string(),
                title: l10n::tr(&pkg.locales, &q.title, locale, q.id.as_str()),
                asset_kinds: q.asset_kinds.clone(),
                min_confidence: q.min_confidence,
            })
            .collect();
        Ok(StructViewSpec { exclude })
    }
}
