//! 구성 하우스키핑 (명세 §1.3-3) — 자산 삭제로 남은 빈 노드를 구성당 `prune_interval`(기본 10분)에 1회 `Low` 쓰기로 정리한다.
//! 빈 노드는 집계가 0 이라 원래 보이지 않으므로 늦게 지워도 된다. 수정·재매핑 참조가 있거나 숨김 폴더에만 소속이 있는 노드는 지우지 않는다
//! (`prune_empty` 가 소속·수정·재매핑·자식 0 인 노드만 지운다).

use std::time::Instant;

use mam_db::plugin_registry;
use mam_db::plugin_struct::nodes::prune_empty;

use super::core::{Core, JobsTuning, PRUNE_LIMIT};
use crate::api::{ProviderKind, ProviderSpec};

/// 플러그인의 구성 provider 마다, 마지막 정리 뒤 간격이 지났으면 정리한다. 정리한 노드 수의 합
pub(super) fn run(core: &Core, t: &JobsTuning, plugin: &str, specs: &[ProviderSpec]) -> usize {
    let mut total = 0;
    for spec in specs.iter().filter(|s| s.kind == ProviderKind::Structure) {
        let key = (plugin.to_owned(), spec.provider.clone());
        {
            let mut last = core.pruned.lock().unwrap_or_else(|p| p.into_inner());
            if last
                .get(&key)
                .is_some_and(|at| at.elapsed() < t.prune_interval)
            {
                continue;
            }
            // 실패해도 다음 간격까지 다시 시도하지 않는다 (피드 틱마다 쓰기를 두드리지 않는다)
            last.insert(key, Instant::now());
        }
        let (id, provider) = (plugin.to_owned(), spec.provider.clone());
        let done = core.write_installed(plugin, move |tx, _| {
            let Some(plugin_ref) = plugin_registry::lookup(tx, &id)? else {
                return Ok(0);
            };
            let Some(provider_ref) = plugin_registry::lookup_provider(tx, plugin_ref, &provider)?
            else {
                return Ok(0);
            };
            Ok(prune_empty(tx, plugin_ref, provider_ref, PRUNE_LIMIT)?)
        });
        match done {
            Ok(Some(n)) => total += n,
            Ok(None) => {}
            Err(e) => {
                tracing::warn!(plugin, provider = spec.provider.as_str(), error = %e, "struct housekeeping failed");
            }
        }
    }
    total
}
