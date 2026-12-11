//! 메타 소유자(보강 플러그인 E)의 **대상 구성 트리** — E 가 연결을 만들어 주는 구성 플러그인·provider 목록 (명세 §6.2·§0.1).
//!
//! 호스트 TMDB 서브시스템은 키가 두 종류다: 노드 소유자(구성 플러그인, `tmdb_links` 의 `(plugin_ref, provider_ref, key_path)`)와
//! 메타 소유자(E, `tmdb_cache`·`tmdb_requests`·동의·키). 상태 집계·보수 패스는 "E 의 대상 트리"를 훑어야 하므로 목록을 주입받는다
//! (제품은 런타임의 `EnrichTargets` 레지스트리, 시험은 고정 표). 기본 [`SelfTargets`] = 레거시 — 자기 자신이 유일한 대상이다.

use std::collections::{BTreeSet, HashMap};

use mam_db::plugin_registry;
use rusqlite::Connection;

/// 대상 구성 하나 — `provider_id: None` 은 그 플러그인의 모든 구성 provider
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetTree {
    pub plugin_id: String,
    pub provider_id: Option<String>,
}

impl TargetTree {
    pub fn plugin(plugin_id: &str) -> Self {
        Self {
            plugin_id: plugin_id.to_owned(),
            provider_id: None,
        }
    }

    pub fn provider(plugin_id: &str, provider_id: &str) -> Self {
        Self {
            plugin_id: plugin_id.to_owned(),
            provider_id: Some(provider_id.to_owned()),
        }
    }
}

/// 메타 소유자 → 대상 구성 트리 (주입)
pub trait MetaTargets: Send + Sync {
    fn targets_of(&self, meta_plugin_id: &str) -> Vec<TargetTree>;
}

/// 레거시 — 메타 소유자가 곧 노드 소유자다 (자기 플러그인의 모든 구성 provider)
#[derive(Debug, Default, Clone, Copy)]
pub struct SelfTargets;

impl MetaTargets for SelfTargets {
    fn targets_of(&self, meta_plugin_id: &str) -> Vec<TargetTree> {
        vec![TargetTree::plugin(meta_plugin_id)]
    }
}

/// DB 정수 키로 푼 대상 — 같은 플러그인의 항목은 하나로 합친다
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedTarget {
    pub plugin_id: String,
    pub plugin_ref: i64,
    /// 대상 provider 의 `provider_ref` (`None` = 그 플러그인의 모든 provider)
    pub providers: Option<BTreeSet<i64>>,
}

impl ResolvedTarget {
    /// 이 provider 가 대상 트리에 속하는가
    pub fn has_provider(&self, provider_ref: i64) -> bool {
        self.providers
            .as_ref()
            .is_none_or(|set| set.contains(&provider_ref))
    }
}

/// 대상 목록을 정수 키로 푼다 (읽기 전용 — 레지스트리에 없는 플러그인·provider 는 건너뛴다. 아직 데이터가 없다는 뜻이다)
pub fn resolve(conn: &Connection, trees: &[TargetTree]) -> rusqlite::Result<Vec<ResolvedTarget>> {
    let mut by_plugin: HashMap<&str, ResolvedTarget> = HashMap::new();
    let mut order: Vec<&str> = Vec::new();
    for t in trees {
        let Some(pr) = plugin_registry::lookup(conn, &t.plugin_id)? else {
            continue;
        };
        let entry = by_plugin.entry(t.plugin_id.as_str()).or_insert_with(|| {
            order.push(t.plugin_id.as_str());
            ResolvedTarget {
                plugin_id: t.plugin_id.clone(),
                plugin_ref: pr,
                providers: Some(BTreeSet::new()),
            }
        });
        match &t.provider_id {
            None => entry.providers = None,
            Some(name) => {
                if let (Some(set), Some(vr)) = (
                    entry.providers.as_mut(),
                    plugin_registry::lookup_provider(conn, pr, name)?,
                ) {
                    set.insert(vr);
                }
            }
        }
    }
    Ok(order
        .into_iter()
        .filter_map(|id| by_plugin.remove(id))
        .collect())
}
