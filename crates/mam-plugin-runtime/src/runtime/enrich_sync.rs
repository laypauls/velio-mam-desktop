//! 보강 대상 레지스트리(`EnrichTargets`) 동기화와 Q6 충돌 판정 (명세 §3.2·§6.3).
//!
//! 레지스트리는 런타임 항목(`Entry`)에서 파생하는 값이라, 항목이 바뀌는 곳(`put_entry`·`take_entry` — 설치·활성·권한·업그레이드·제거·자동 비활성·부팅)에서
//! 전체를 다시 만든다. 권한 레지스트리(`refresh_grants`)와 같은 생명주기 지점이다. 락은 레지스트리 읽기 락 → 보강 레지스트리 락 순서로만 잡는다.

use std::collections::BTreeMap;
use std::sync::Arc;

use mam_plugin_gateway::{EnricherDecl, TreeDecl};
use mam_plugin_manifest::{Manifest, source_def};

use super::{Entry, PluginRuntime};
use crate::api::{Origin, PluginStatus};

/// 같은 `(shape, source)` 보강자가 둘 이상 켜져 있을 때(복원·동봉 경로 등 켜기 검사를 거치지 않은 경우)의 결정적 선택 —
/// 한 쌍에 활성은 최대 하나: 동봉 출처 우선, 그 다음 플러그인 id 사전순. 밀려난 쪽은 `active=false` 로 내리고 `(plugin, provider)` 목록을 돌려준다
fn pick_one_per_pair(list: &mut [(EnricherDecl, Origin)]) -> Vec<(String, String)> {
    let mut groups: BTreeMap<(&'static str, &'static str), Vec<usize>> = BTreeMap::new();
    for (i, (d, _)) in list.iter().enumerate() {
        if d.active {
            groups.entry((d.shape, d.source)).or_default().push(i);
        }
    }
    let mut losers = Vec::new();
    for idxs in groups.values().filter(|v| v.len() > 1) {
        let winner = idxs.iter().copied().min_by_key(|&i| {
            (
                list[i].1 != Origin::Bundled,
                list[i].0.plugin.clone(),
                list[i].0.provider.clone(),
            )
        });
        for &i in idxs.iter().filter(|&&i| Some(i) != winner) {
            list[i].0.active = false;
            losers.push((list[i].0.plugin.clone(), list[i].0.provider.clone()));
        }
    }
    losers.sort();
    losers
}

impl PluginRuntime {
    fn entries_snapshot(&self) -> Vec<Arc<Entry>> {
        self.registry
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .cloned()
            .collect()
    }

    /// 레지스트리의 항목에서 보강자·대상 구성 목록을 다시 만들어 게이트웨이의 `EnrichTargets` 에 넘긴다.
    /// 보강자 `active` = 켜짐 ∧ 상태 Ok ∧ 호스트 있음 ∧ 원천 권한(`meta.tmdb` = 동의로만) 허용 /
    /// 대상 구성 `active` = 켜짐 ∧ 상태 Ok ∧ 호스트 있음. 내용이 같으면 아무 일도 없다
    pub(crate) fn sync_enrich_targets(&self) {
        let mut enrichers: Vec<(EnricherDecl, Origin)> = Vec::new();
        let mut trees = Vec::new();
        for e in self.entries_snapshot() {
            let Some(pkg) = e.pkg.as_ref() else {
                continue;
            };
            let runnable = e.runnable();
            let p = &pkg.manifest.contributes.providers;
            for x in &p.enrichment {
                let allowed =
                    source_def(x.source).is_some_and(|d| e.granted.contains(&d.permission));
                enrichers.push((
                    EnricherDecl {
                        plugin: e.id.clone(),
                        provider: x.id.to_string(),
                        shape: x.target_shape,
                        source: x.source,
                        active: runnable && allowed,
                    },
                    e.origin,
                ));
            }
            for x in p.structure.iter().filter(|x| x.shape.is_some()) {
                if let Some(shape) = x.shape {
                    trees.push(TreeDecl {
                        plugin: e.id.clone(),
                        provider: x.id.to_string(),
                        shape,
                        active: runnable,
                    });
                }
            }
        }
        // 안정된 순서 — 같은 내용이면 `replace` 가 변화로 보지 않는다
        enrichers.sort_by(|a, b| (&a.0.plugin, &a.0.provider).cmp(&(&b.0.plugin, &b.0.provider)));
        trees.sort_by(|a, b| (&a.plugin, &a.provider).cmp(&(&b.plugin, &b.provider)));
        let losers = pick_one_per_pair(&mut enrichers);
        self.warn_enrich_losers(&losers);
        let enrichers = enrichers.into_iter().map(|(d, _)| d).collect();
        self.gateway.enrich_targets().replace(enrichers, trees);
    }

    /// 밀려난 보강자 목록이 바뀌었을 때만 경고한다 (`put_entry` 마다 불리므로 같은 상태를 되풀이해 기록하지 않는다)
    fn warn_enrich_losers(&self, losers: &[(String, String)]) {
        let now: Vec<String> = losers.iter().map(|(p, v)| format!("{p}/{v}")).collect();
        let mut last = self.enrich_losers.lock().unwrap_or_else(|p| p.into_inner());
        if *last != now {
            if !now.is_empty() {
                tracing::warn!(
                    inactive = %now.join(", "),
                    "several enabled plugins provide the same enrichment; only one per shape and source runs (bundled first, then plugin id order)"
                );
            }
            *last = now;
        }
    }

    /// Q6 — 이 플러그인을 켜면 같은 `(targetShape, source)` 의 보강 provider 를 가진 **다른 켜진** 플러그인과 겹치는가
    pub(crate) fn enrichment_conflict(&self, entry: &Entry) -> bool {
        entry
            .pkg
            .as_ref()
            .is_some_and(|pkg| self.conflicts_with_enabled(&entry.id, &pkg.manifest))
    }

    /// 매니페스트(설치 전 포함)의 보강 `(targetShape, source)` 가 `id` 가 아닌 **켜진·Ok** 플러그인과 겹치는가 — 켜기·켠 채 설치가 같은 판정을 쓴다
    pub(crate) fn conflicts_with_enabled(&self, id: &str, manifest: &Manifest) -> bool {
        let mine: Vec<(&str, &str)> = manifest
            .contributes
            .providers
            .enrichment
            .iter()
            .map(|x| (x.target_shape, x.source))
            .collect();
        if mine.is_empty() {
            return false;
        }
        self.entries_snapshot().iter().any(|o| {
            o.id != id
                && o.enabled
                && o.status == PluginStatus::Ok
                && o.pkg.as_ref().is_some_and(|op| {
                    op.manifest
                        .contributes
                        .providers
                        .enrichment
                        .iter()
                        .any(|x| mine.contains(&(x.target_shape, x.source)))
                })
        })
    }
}
