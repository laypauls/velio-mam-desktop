//! 사용자 동작이 부르는 보강 touch — "고정 해제"(`tmdb_reset_link`)가 그 노드의 보강 작업을 다시 걸게 한다 (명세 §3.2, 우선순위 `RESET_LINK`).
//!
//! 대상은 그 구성 provider 의 1단 노드를 맡는 **켜진 보강자**(`EnrichTargets`)다 — 작업 행이 아직 없으면(시드 전) 만든다(`touch_node` 는 upsert).
//! 보강자가 없으면(레거시: 구성이 `meta.tmdb` 를 직접 가진 경우) 아무것도 하지 않고 `0` — 호출자가 자산 재대기를 쓴다.

use mam_db::enrich_tasks::{Enricher, NodeKey, touch_node};
use mam_db::plugin_registry;
use mam_db::plugin_struct::nodes::get_node;
use mam_db::plugin_tasks::with_immediate_tx;
use mam_db::{DbError, PoolError, Priority};

use super::core::{Core, put_err};

/// 노드 하나(`node_id`, 1단 노드여야 한다)의 보강 작업을 touch 한다. touch 한 작업 수 — 같은 트랜잭션, 커밋 뒤 디스패처를 깨운다
pub(super) fn touch_enrichment_node(
    core: &Core,
    plugin: &str,
    provider: &str,
    node_id: i64,
    priority: i64,
) -> Result<usize, PoolError> {
    let enrichers = core
        .gateway
        .enrich_targets()
        .enrichers_for(plugin, provider);
    if enrichers.is_empty() {
        return Ok(0);
    }
    let (owner, owner_provider, now) = (plugin.to_owned(), provider.to_owned(), core.now());
    let touched = core
        .pool
        .write_until(Priority::High, core.deadline(), move |c| {
            with_immediate_tx(c, |tx| -> Result<usize, DbError> {
                let Some(npr) = plugin_registry::lookup(tx, &owner)? else {
                    return Ok(0);
                };
                let Some(nvr) = plugin_registry::lookup_provider(tx, npr, &owner_provider)? else {
                    return Ok(0);
                };
                let node = match get_node(tx, node_id)? {
                    Some(n) if n.plugin_ref == npr && n.provider_ref == nvr && n.depth == 1 => n,
                    _ => return Ok(0),
                };
                let mut touched = 0;
                for e in &enrichers {
                    let epr = plugin_registry::ensure(tx, &e.plugin).map_err(put_err)?;
                    let evr = plugin_registry::ensure_provider(tx, epr, &e.provider)?;
                    touch_node(
                        tx,
                        Enricher {
                            plugin_ref: epr,
                            provider_ref: evr,
                        },
                        NodeKey {
                            plugin_ref: npr,
                            provider_ref: nvr,
                            key_path: &node.key_path,
                        },
                        priority,
                        now,
                    )?;
                    touched += 1;
                }
                Ok(touched)
            })
        })?;
    if touched > 0 {
        core.gateway.enrich_targets().wake();
    }
    Ok(touched)
}
