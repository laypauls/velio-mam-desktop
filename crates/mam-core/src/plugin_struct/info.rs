//! 카드 보조 표시용 자산별 구성 정보 (`struct_asset_info`) — 라벨·수정 여부·확인 필요 제안 경로.

use mam_db::plugin_struct::nodes::resolve;
use rusqlite::{Connection, params};
use serde::Serialize;

use super::StructParams;
use super::census::Census;
use super::nav::{PathEntry, path_entries};
use crate::scan::IngestError;

/// 한 번에 받는 자산 수 상한
pub const MAX_INFO_ASSETS: usize = 200;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetStructInfo {
    pub asset_id: i64,
    pub label: Option<String>,
    /// 사용자 수정(옮기기)이 있다
    pub overridden: bool,
    /// 확인 필요(수정 없음·신뢰도 < minConfidence)일 때 플러그인이 제안한 노드의 경로 (재매핑을 따라간 최종 노드)
    pub suggestion: Option<Vec<PathEntry>>,
}

const INFO_SQL: &str = "SELECT m.label, m.node_id, m.confidence, (o.asset_id IS NOT NULL)
 FROM plugin_struct_members m
 LEFT JOIN plugin_struct_overrides o
   ON o.plugin_ref = m.plugin_ref AND o.provider_ref = m.provider_ref AND o.asset_id = m.asset_id
 WHERE m.plugin_ref = ?1 AND m.provider_ref = ?2 AND m.asset_id = ?3";

pub(super) fn asset_infos(
    conn: &Connection,
    plugin_ref: i64,
    provider_ref: i64,
    census: &Census,
    params: &StructParams,
    asset_ids: &[i64],
) -> Result<Vec<AssetStructInfo>, IngestError> {
    if asset_ids.len() > MAX_INFO_ASSETS {
        return Err(IngestError::InvalidInput("assetIds"));
    }
    let mut stmt = conn.prepare_cached(INFO_SQL)?;
    let mut out = Vec::with_capacity(asset_ids.len());
    for &asset_id in asset_ids {
        let row = stmt
            .query_row(params![plugin_ref, provider_ref, asset_id], |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<i64>>(1)?,
                    r.get::<_, f64>(2)?,
                    r.get::<_, bool>(3)?,
                ))
            })
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                e => Err(e),
            })?;
        let Some((label, node, confidence, overridden)) = row else {
            continue;
        };
        let suggestion = match node {
            Some(n) if !overridden && confidence < params.min_confidence => {
                Some(path_entries(census, resolve(conn, n)?))
            }
            _ => None,
        };
        out.push(AssetStructInfo {
            asset_id,
            label,
            overridden,
            suggestion,
        });
    }
    Ok(out)
}
