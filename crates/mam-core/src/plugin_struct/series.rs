//! 시리즈 카드용 조회 — 노드의 대표(첫) 자산. 질의 조각은 `placement/cover.rs`.

use std::collections::BTreeSet;

use super::placement::SERIES_COVER_SQL;
use super::{StructParams, StructScope, StructService};
use crate::scan::IngestError;

impl StructService {
    /// 노드(표시 하위 포함)마다 **구성 갤러리 순서의 첫 자산** — `roots` 와 같은 길이·순서. 표시 노드가 아니거나 표시 대상 소속이 없으면 `None`.
    /// 기본 필터(파일 없음 제외·오프라인 포함)이고 합쳐진 노드의 원래 노드 소속도 센다. **질의는 호출당 1회**(노드마다 반복하지 않음).
    /// 그룹 범위면 그룹 폴더 안의 소속만 본다 (그룹이 없으면 `NotFound`).
    pub fn series_covers(
        &self,
        scope: StructScope,
        plugin_id: &str,
        provider_id: &str,
        params: &StructParams,
        roots: &[i64],
    ) -> Result<Vec<Option<i64>>, IngestError> {
        let mut out = vec![None; roots.len()];
        self.read(|c| {
            let s = self.census_scoped(c, scope, plugin_id, provider_id, params)?;
            let mut rank_rows: Vec<[i64; 3]> = Vec::new();
            let mut sources: BTreeSet<i64> = BTreeSet::new();
            for (k, root) in roots.iter().enumerate() {
                let Some(subtree) = s.census.visible_subtree(*root) else {
                    continue;
                };
                let k = i64::try_from(k).unwrap_or(i64::MAX);
                for (rank, node) in subtree.iter().enumerate() {
                    rank_rows.push([*node, k, i64::try_from(rank).unwrap_or(i64::MAX)]);
                }
                sources.extend(s.census.origin_set(&subtree));
            }
            if rank_rows.is_empty() {
                return Ok(());
            }
            let rk = serde_json::to_string(&rank_rows).unwrap_or_else(|_| "[]".to_owned());
            let src = serde_json::to_string(&sources).unwrap_or_else(|_| "[]".to_owned());
            let kinds = params.kinds_json();
            let missing = 0i64;
            let mut stmt = c.prepare_cached(SERIES_COVER_SQL)?;
            let rows = stmt.query_map(
                rusqlite::params![
                    s.pr,
                    s.vr,
                    params.min_confidence,
                    kinds,
                    missing,
                    rk,
                    src,
                    s.group_json
                ],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
            )?;
            for row in rows {
                let (k, asset) = row?;
                if let Some(slot) = usize::try_from(k).ok().and_then(|k| out.get_mut(k)) {
                    *slot = Some(asset);
                }
            }
            Ok(())
        })?;
        Ok(out)
    }
}
