//! `asset.siblings`(`asset.read.location`) — 호출 자산의 활성 위치와 같은 폴더의 직계 파일(자기 자신 포함, `path_key` 순).
//!
//! 범위 검사를 DB 접근보다 먼저 한다(범위 밖·없는 자산은 같은 `not_found`). 형제의 `assetId` 는 데이터일 뿐이다 —
//! 그 id 로 `asset.get` 을 부르면 호출 범위 밖이라 `not_found` 다. 경로·볼륨·드라이브는 돌려주지 않는다(`fileName` 만).
//! 직계 2,000개 또는 훑은 행 50,000개에 닿으면 `truncated: true` (`mam_core::plugin_struct::siblings`).

use mam_core::assets::sanitize_file_name;
use mam_core::plugin_struct::siblings::asset_siblings;
use mam_plugin_host::CallCx;
use serde_json::{Value, json};

use crate::errors::GwError;
use crate::gateway::Gateway;
use crate::params::{AssetParams, asset_id, parse};

impl Gateway {
    pub(crate) fn asset_siblings(&self, cx: &CallCx<'_>, params: Value) -> Result<Value, GwError> {
        let id = asset_id(&parse::<AssetParams>(params)?.asset_id)?;
        Self::in_scope(cx, id)?;
        let found = self
            .pool
            .read_until(self.read_deadline(cx), move |c| Ok(asset_siblings(c, id)?))?;
        // 활성 위치가 없으면 같은 폴더가 없다 — 빈 목록
        let sib = found.unwrap_or(mam_core::plugin_struct::siblings::Siblings {
            items: Vec::new(),
            truncated: false,
        });
        let items: Vec<Value> = sib
            .items
            .iter()
            .map(|s| {
                json!({
                    "assetId": s.asset_id,
                    "fileName": sanitize_file_name(&s.file_name).unwrap_or_default(),
                    "sizeBytes": s.size_bytes,
                    "mediaType": s.media_type,
                })
            })
            .collect();
        Ok(json!({ "items": items, "truncated": sib.truncated }))
    }
}
