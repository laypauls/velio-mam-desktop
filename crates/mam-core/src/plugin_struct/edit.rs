//! 구성 사용자 수정 — 문자열 ID 를 정수 키로 바꿔 `mam_db::plugin_struct::edits` 를 한 트랜잭션(`Priority::High`)으로 실행한다.
//!
//! 플러그인·구성이 레지스트리에 없으면 `NotFound` (수정이 레지스트리 행을 만들지 않는다). 활성·Ok 플러그인 확인(`plugin_disabled`)과
//! `plugin://struct-changed` 방출은 호출자(`struct_commands`) 몫이다. 입력 개수 상한(1..=5000)은 여기서 검사한다.

use mam_db::plugin_registry;
use mam_db::plugin_struct::edits;

use super::{StructParams, StructService, map_struct_error, refs};
use crate::scan::IngestError;

/// 한 번에 옮기는 자산 수 상한
pub const MAX_EDIT_ASSETS: usize = 5_000;

fn check_ids(ids: &[i64]) -> Result<(), IngestError> {
    if ids.is_empty() || ids.len() > MAX_EDIT_ASSETS {
        return Err(IngestError::InvalidInput("assetIds"));
    }
    Ok(())
}

impl StructService {
    fn refs_now(&self, plugin_id: &str, provider_id: &str) -> Result<(i64, i64), IngestError> {
        self.read(|c| refs(c, plugin_id, provider_id))
    }

    /// 자산을 노드로 옮긴다 (`node = None` 은 구성에서 제외). 기록한 수 — 활성이 아닌 자산은 뺀다.
    pub fn move_assets(
        &self,
        plugin_id: &str,
        provider_id: &str,
        asset_ids: Vec<i64>,
        node: Option<i64>,
    ) -> Result<usize, IngestError> {
        check_ids(&asset_ids)?;
        let (pr, vr) = self.refs_now(plugin_id, provider_id)?;
        self.write(move |tx, now| edits::move_assets(tx, pr, vr, &asset_ids, node, now))
    }

    /// 수정을 지워 원래 분류로 되돌린다 (`reset`). 지운 수정 수.
    pub fn reset_assets(
        &self,
        plugin_id: &str,
        provider_id: &str,
        asset_ids: Vec<i64>,
    ) -> Result<usize, IngestError> {
        check_ids(&asset_ids)?;
        let (pr, vr) = self.refs_now(plugin_id, provider_id)?;
        self.write(move |tx, _| edits::reset_assets(tx, pr, vr, &asset_ids))
    }

    /// 확인 필요 자산의 제안을 수정으로 받아들인다. 기록한 수 — 확인 필요가 아닌 자산은 건너뛴다.
    pub fn accept_suggestions(
        &self,
        plugin_id: &str,
        provider_id: &str,
        params: &StructParams,
        asset_ids: Vec<i64>,
    ) -> Result<usize, IngestError> {
        check_ids(&asset_ids)?;
        let (pr, vr) = self.refs_now(plugin_id, provider_id)?;
        let min = params.min_confidence;
        self.write(move |tx, now| edits::accept_suggestions(tx, pr, vr, &asset_ids, min, now))
    }

    /// `from` 노드(와 하위)를 `to` 로 합친다. 최종 대상 노드 id.
    pub fn merge_node(
        &self,
        plugin_id: &str,
        provider_id: &str,
        from: i64,
        to: i64,
    ) -> Result<i64, IngestError> {
        let (pr, vr) = self.refs_now(plugin_id, provider_id)?;
        self.write(move |tx, now| edits::merge_node(tx, pr, vr, from, to, now))
    }

    /// 합치기를 푼다 (합친 기록이 없으면 `NotFound`)
    pub fn unmerge_node(
        &self,
        plugin_id: &str,
        provider_id: &str,
        from: i64,
    ) -> Result<(), IngestError> {
        let (pr, vr) = self.refs_now(plugin_id, provider_id)?;
        self.write(move |tx, _| edits::unmerge_node(tx, pr, vr, from))
    }

    /// 이 노드로 합쳐진 원래 노드 `(node_id, title)`
    pub fn merged_origins(
        &self,
        plugin_id: &str,
        provider_id: &str,
        node: i64,
    ) -> Result<Vec<(i64, String)>, IngestError> {
        self.read(|c| {
            let pr = plugin_registry::lookup(c, plugin_id)?.ok_or(IngestError::NotFound)?;
            let vr = plugin_registry::lookup_provider(c, pr, provider_id)?
                .ok_or(IngestError::NotFound)?;
            edits::merged_origins(c, pr, vr, node).map_err(map_struct_error)
        })
    }
}
