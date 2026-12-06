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
use crate::library_groups::{self, FolderRange};

/// 전역 집계로 보관하는 구성 수 상한
pub const MAX_CACHED: usize = 32;
/// 그룹 집계로 보관하는 (구성, 그룹) 수 상한 — 전역과 따로 센다
pub const MAX_GROUP_CACHED: usize = 16;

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

/// 그룹 지문 (명세 §4.1) — 전역 지문 `base_fp` ⊕ `group_id` ⊕ 그룹 소속 폴더 범위 목록(`RANGES_SQL` 행, `folder_id` 순).
/// 그룹이 없으면 `None`. 범위를 함께 돌려줘 **지문과 계산이 같은 범위**를 쓴다 (질의 2개 — 1ms 미만).
/// 이름·순서 변경은 지문에 닿지 않는다 (캐시 유지가 의도). 연결 추가·삭제·폴더 이전·숨김은 범위 행·전역 지문으로 반영된다.
/// 전역 [`fingerprint`] 는 바꾸지 않는다.
pub fn group_fingerprint(
    conn: &Connection,
    base_fp: u64,
    group_id: i64,
) -> rusqlite::Result<Option<(u64, Vec<FolderRange>)>> {
    let Some(ranges) = library_groups::ranges::load(conn, group_id)? else {
        return Ok(None);
    };
    let mut h = DefaultHasher::new();
    base_fp.hash(&mut h);
    group_id.hash(&mut h);
    ranges.hash(&mut h);
    Ok(Some((h.finish(), ranges)))
}

/// 최근 사용 순 목록 — 맨 뒤가 가장 최근. 상한을 넘으면 가장 오래 쓰지 않은 것부터 버린다
struct Lru<K> {
    entries: Vec<(K, Arc<Census>)>,
    cap: usize,
}

impl<K: PartialEq + Copy> Lru<K> {
    fn new(cap: usize) -> Self {
        Self {
            entries: Vec::new(),
            cap,
        }
    }

    fn get(&mut self, key: K, fingerprint: u64) -> Option<Arc<Census>> {
        let pos = self.entries.iter().position(|(k, _)| *k == key)?;
        if self.entries[pos].1.fingerprint != fingerprint {
            return None;
        }
        let entry = self.entries.remove(pos);
        let hit = Arc::clone(&entry.1);
        self.entries.push(entry);
        Some(hit)
    }

    fn put(&mut self, key: K, census: Arc<Census>) {
        self.entries.retain(|(k, _)| *k != key);
        self.entries.push((key, census));
        if self.entries.len() > self.cap {
            self.entries.remove(0);
        }
    }
}

/// 집계 캐시 — 전역(`(plugin_ref, provider_ref)`, 상한 [`MAX_CACHED`])과 그룹(`(plugin_ref, provider_ref, group_id)`,
/// 상한 [`MAX_GROUP_CACHED`])을 **따로** 보관한다 — 그룹 집계가 전역 항목을 밀어내지 않는다
pub(super) struct CensusCache {
    global: Lru<(i64, i64)>,
    group: Lru<(i64, i64, i64)>,
}

impl Default for CensusCache {
    fn default() -> Self {
        Self {
            global: Lru::new(MAX_CACHED),
            group: Lru::new(MAX_GROUP_CACHED),
        }
    }
}

impl CensusCache {
    /// 지문이 같은 항목만 돌려준다 (다르면 `None` — 호출자가 다시 계산해 [`put`](Self::put) 한다)
    pub(super) fn get(&mut self, key: (i64, i64), fingerprint: u64) -> Option<Arc<Census>> {
        self.global.get(key, fingerprint)
    }

    pub(super) fn put(&mut self, key: (i64, i64), census: Arc<Census>) {
        self.global.put(key, census);
    }

    /// 그룹 집계 — 지문(그룹 지문)이 같을 때만
    pub(super) fn get_group(
        &mut self,
        key: (i64, i64, i64),
        fingerprint: u64,
    ) -> Option<Arc<Census>> {
        self.group.get(key, fingerprint)
    }

    pub(super) fn put_group(&mut self, key: (i64, i64, i64), census: Arc<Census>) {
        self.group.put(key, census);
    }

    /// 이 구성의 그룹 집계가 캐시된 그룹 id (유효성은 호출자가 지문으로 확인한다)
    pub(super) fn group_ids(&self, pr: i64, vr: i64) -> Vec<i64> {
        self.group
            .entries
            .iter()
            .filter(|((p, v, _), _)| *p == pr && *v == vr)
            .map(|((_, _, g), _)| *g)
            .collect()
    }

    /// 그룹이 지워졌을 때 그 그룹의 항목을 비운다 (메모리 회수 — 정확성과 무관: 번호는 다시 쓰이지 않는다)
    pub(super) fn forget_group(&mut self, group_id: i64) {
        self.group.entries.retain(|((_, _, g), _)| *g != group_id);
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.global.entries.len()
    }

    #[cfg(test)]
    pub(super) fn group_len(&self) -> usize {
        self.group.entries.len()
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

    #[test]
    fn t_libgrp_38a_group_entries_are_capped_at_16_apart_from_global_ones_and_can_be_forgotten() {
        // Arrange
        let mut cache = CensusCache::default();
        cache.put((1, 1), census(7));

        // Act: 그룹 17 개
        for g in 0..=MAX_GROUP_CACHED as i64 {
            cache.put_group((1, 1, g), census(g as u64));
        }

        // Assert: 그룹은 16 개, 가장 오래된 것(0)이 밀려나고 전역 항목은 그대로
        assert_eq!(cache.group_len(), MAX_GROUP_CACHED);
        assert!(cache.get_group((1, 1, 0), 0).is_none());
        assert!(cache.get_group((1, 1, 1), 1).is_some());
        assert!(
            cache.get_group((1, 1, 1), 99).is_none(),
            "지문이 다르면 미적중"
        );
        assert!(cache.get((1, 1), 7).is_some());
        assert_eq!(cache.len(), 1);

        // Act: 그룹 삭제 시 비우기
        cache.forget_group(2);
        assert!(cache.get_group((1, 1, 2), 2).is_none());
        assert_eq!(cache.group_len(), MAX_GROUP_CACHED - 1);
    }
}
