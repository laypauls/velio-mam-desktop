//! 집계 캐시와 지문 (명세 §2.6) — 지문이 같을 때만 [`Census`] 를 다시 쓴다.
//!
//! 지문 = `plugin_struct_gens.generation`(구성 쓰기마다 +1) · `MAX(search_outbox.event_id)`(위치 이동·삭제·presence 등 자산 변경) ·
//! 숨김 폴더 id 목록 · `plugin_scopes`(mode, updated_at)·`plugin_scope_folders` 행 수 · manifest 값(assetKinds·minMembers·minConfidence)의 해시 ·
//! `excludeClassifiedBy` 각 구성의 (provider id, 레지스트리 ref, `plugin_struct_gens`, 종류, minConfidence).
//! 읽는 비용은 PK·인덱스 끝 조회 몇 번이다 (1ms 미만).

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use mam_db::plugin_registry;
use rusqlite::{Connection, OptionalExtension};

use super::census::Census;
use super::{StructParams, kinds_json_of};

/// 보관하는 구성 수 상한
pub const MAX_CACHED: usize = 32;

/// 구성의 현재 지문 — 같은 값이면 [`Census`] 를 다시 계산하지 않아도 된다
pub fn fingerprint(
    conn: &Connection,
    plugin_ref: i64,
    provider_ref: i64,
    params: &StructParams,
) -> rusqlite::Result<u64> {
    let mut h = DefaultHasher::new();
    let generation_of = |vr: i64| -> rusqlite::Result<i64> {
        Ok(conn
            .prepare_cached(
                "SELECT generation FROM plugin_struct_gens WHERE plugin_ref = ?1 AND provider_ref = ?2",
            )?
            .query_row([plugin_ref, vr], |r| r.get(0))
            .optional()?
            .unwrap_or(0))
    };
    let generation = generation_of(provider_ref)?;
    generation.hash(&mut h);
    let outbox: i64 = conn
        .prepare_cached("SELECT COALESCE(MAX(event_id), 0) FROM search_outbox")?
        .query_row([], |r| r.get(0))?;
    outbox.hash(&mut h);
    let hidden: Vec<i64> = conn
        .prepare_cached(
            "SELECT folder_id FROM managed_folders WHERE hidden = 1 ORDER BY folder_id",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    hidden.hash(&mut h);
    let scope: Option<(String, i64)> = conn
        .prepare_cached("SELECT mode, updated_at FROM plugin_scopes WHERE plugin_ref = ?1")?
        .query_row([plugin_ref], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    scope.hash(&mut h);
    let scope_folders: i64 = conn
        .prepare_cached("SELECT count(*) FROM plugin_scope_folders WHERE plugin_ref = ?1")?
        .query_row([plugin_ref], |r| r.get(0))?;
    scope_folders.hash(&mut h);
    params.kinds_json().hash(&mut h);
    params.min_members.hash(&mut h);
    params.min_confidence.to_bits().hash(&mut h);
    // 다른 구성 제외 — 대상 구성의 레지스트리 행(생기면 지문이 바뀐다)·세대(기록·수정·합치기마다 +1)·manifest 값
    for x in &params.exclude_by {
        x.provider_id.hash(&mut h);
        let vr = plugin_registry::lookup_provider(conn, plugin_ref, &x.provider_id)?;
        vr.hash(&mut h);
        vr.map_or(Ok(0), generation_of)?.hash(&mut h);
        kinds_json_of(&x.asset_kinds).hash(&mut h);
        x.min_confidence.to_bits().hash(&mut h);
    }
    Ok(h.finish())
}

/// 최근 사용 순 캐시 — 맨 뒤가 가장 최근
#[derive(Default)]
pub(super) struct CensusCache {
    entries: Vec<((i64, i64), Arc<Census>)>,
}

impl CensusCache {
    /// 지문이 같은 항목만 돌려준다 (다르면 `None` — 호출자가 다시 계산해 [`put`](Self::put) 한다)
    pub(super) fn get(&mut self, key: (i64, i64), fingerprint: u64) -> Option<Arc<Census>> {
        let pos = self.entries.iter().position(|(k, _)| *k == key)?;
        if self.entries[pos].1.fingerprint != fingerprint {
            return None;
        }
        let entry = self.entries.remove(pos);
        let hit = Arc::clone(&entry.1);
        self.entries.push(entry);
        Some(hit)
    }

    pub(super) fn put(&mut self, key: (i64, i64), census: Arc<Census>) {
        self.entries.retain(|(k, _)| *k != key);
        self.entries.push((key, census));
        if self.entries.len() > MAX_CACHED {
            self.entries.remove(0);
        }
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }
}

#[cfg(test)]
mod tests {
    //! 분류: Boundary (상한 32) / Business rule (지문이 다르면 미적중, 최근 사용 순 제거)
    use super::*;

    fn census(fp: u64) -> Arc<Census> {
        Arc::new(Census {
            fingerprint: fp,
            nodes: Default::default(),
            children: Default::default(),
            small_roots: vec![],
            small_nodes: vec![],
            remap_sources: Default::default(),
            classified: 0,
            unclassified: 0,
            review: 0,
            unprocessed: 0,
            excluded: 0,
            exclude: vec![],
            unclassified_ids: None,
            review_ids: None,
        })
    }

    #[test]
    fn t_pstruct_22a_cache_hits_only_on_equal_fingerprint_and_evicts_the_oldest_beyond_32() {
        // Arrange
        let mut cache = CensusCache::default();
        cache.put((1, 1), census(7));

        // Act / Assert: 지문이 같을 때만 적중
        assert!(cache.get((1, 1), 7).is_some());
        assert!(cache.get((1, 1), 8).is_none(), "지문이 다르면 미적중");
        assert!(cache.get((2, 2), 7).is_none());

        // Act: 33 개 넣는다 — 가장 오래 쓰지 않은 것이 밀려난다 ((1,1) 을 방금 썼으므로 (3,0) 이 먼저 나간다)
        for i in 0..MAX_CACHED as i64 {
            cache.put((3, i), census(1));
            if i == 0 {
                assert!(cache.get((1, 1), 7).is_some());
            }
        }

        // Assert
        assert_eq!(cache.len(), MAX_CACHED);
        assert!(cache.get((1, 1), 7).is_some(), "최근에 쓴 항목은 남는다");
        assert!(cache.get((3, 0), 1).is_none());
    }
}
