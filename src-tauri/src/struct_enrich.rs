//! 트리의 보강(enrichment) 원천 계산 (명세 §6.1) — `struct_api`(트리 머리)·`struct_series`(시리즈 카드)·`tmdb_api`(E 선택)가 같은 함수를 쓴다.
//!
//! 보강 provider 는 런타임의 `EnrichTargets` 레지스트리(켜짐 ∧ 상태 Ok ∧ 원천 권한 허용 ∧ shape 일치, 같은 `(shape, source)` 는 하나만 활성)에서 묻는다.
//! 레거시 자기 보강(트리 플러그인이 `meta.tmdb` 를 선언하고 허용됨)은 보강이 같은 원천을 이미 내면 뺀다(보강 우선). 동의 전에는 빈 배열이다.

use mam_plugin_runtime::{Permission, PluginRuntime, ProviderInvoker};

use crate::struct_dto::EnrichmentRef;

/// 원천 이름 — `mam_plugin_manifest::SOURCES` 의 `tmdb`
pub(crate) const TMDB_SOURCE: &str = "tmdb";

/// 구성 provider(`plugin`/`provider`)를 보강하는 원천 목록 — 보강 provider 먼저(레지스트리 순), 레거시 자기 보강은 같은 원천이 없을 때만 뒤에 붙는다
pub(crate) fn enrichments_of(
    rt: &PluginRuntime,
    plugin: &str,
    provider: &str,
) -> Vec<EnrichmentRef> {
    let mut out: Vec<EnrichmentRef> = Vec::new();
    for e in rt
        .gateway()
        .enrich_targets()
        .enrichers_for(plugin, provider)
    {
        // 같은 (플러그인, 원천) 는 한 번만 — 한 플러그인이 같은 원천의 보강 provider 를 둘 가질 수 없지만 방어적으로 거른다
        if !out
            .iter()
            .any(|x| x.plugin_id == e.plugin && x.source == e.source)
        {
            out.push(EnrichmentRef {
                plugin_id: e.plugin,
                source: e.source,
            });
        }
    }
    if !out.iter().any(|x| x.source == TMDB_SOURCE)
        && rt.declares_permission(plugin, Permission::MetaTmdb)
        && rt.allows(plugin, Permission::MetaTmdb)
    {
        out.push(EnrichmentRef {
            plugin_id: plugin.to_owned(),
            source: TMDB_SOURCE,
        });
    }
    out
}

/// `enrichments` 에서 TMDB 원천을 맡는 플러그인(E) 하나
pub(crate) fn tmdb_enricher(enrichments: &[EnrichmentRef]) -> Option<&str> {
    enrichments
        .iter()
        .find(|x| x.source == TMDB_SOURCE)
        .map(|x| x.plugin_id.as_str())
}
