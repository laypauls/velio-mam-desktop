//! 장면 검색 (자막 구간) — 질의 경로. 설계: `docs/requests/2026-11/20261129-131343-architect-moment-search-design.md` §2.
//!
//! 필터 -> 허용 자산 집합 -> 구간 색인 BM25 상위 1,000 (허용 집합은 상위 N 선택 단계 안에서 적용) -> 병합 -> 하이라이트 ->
//! 파일 묶음·정렬·페이지 -> 페이지 자산만 SQLite 에서 hydrate. 결과는 저장하지 않고 요청마다 다시 계산한다 (서버 무상태 커서).
//! 원본 미디어 파일은 열지 않는다.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use mam_core::query::{
    AssetSummary, MAX_QUERY_CHARS, MomentCoverage, MomentCoverageRequest, MomentHit, MomentMedia,
    MomentPage, MomentScope, MomentSearchRequest, MomentSort, MomentSource, SearchFilters,
    SearchMode,
};
use mam_core::scan::IngestError;
use mam_search::preprocess::normalize;
use mam_search::segments::{TOP_N, highlight_ranges, query_token_set};
use mam_search::{Filters, MediaType, SearchError};
use unicode_normalization::UnicodeNormalization;

use crate::moment_merge::{
    FileGroup, RawHit, decode_cursor, encode_cursor, fingerprint, group_by_file, merge, page_range,
    sort_by_key_asc, sort_by_key_desc, sort_by_relevance,
};
use crate::search_service::{SearchFailure, SearchService};

/// 정렬된 묶음 목록에서 한 페이지의 (시작, 끝) 위치
type PageSpan = (usize, usize);

/// 페이지당 파일 묶음 수 상한
const MAX_PAGE_FILES: i64 = 100;
/// 제외 폴더 수 상한 (필터 질의의 MustNot 절 수를 제한한다)
const MAX_EXCLUDED_FOLDERS: usize = 500;

/// 전사가 있는 자산 id — 허용 집합과 대조해 센다 (구간 테이블은 건드리지 않는다: 전사 UNIQUE 인덱스의 커버링 스캔).
pub(crate) const TRANSCRIBED_ASSETS_SQL: &str = "SELECT asset_id FROM transcripts";

fn invalid(what: &'static str) -> SearchFailure {
    SearchFailure::Ingest(IngestError::InvalidInput(what))
}

fn non_negative(v: Option<i64>, what: &'static str) -> Result<Option<i64>, SearchFailure> {
    match v {
        Some(n) if n < 0 => Err(invalid(what)),
        other => Ok(other),
    }
}

impl SearchService {
    /// 범위·필터 검증 + 허용 집합용 필터. 범위(`scope`)가 유형·제외 폴더를 정하므로 `filters` 쪽은 비어 있어야 한다.
    fn moment_filters(
        &self,
        scope: &MomentScope,
        filters: &SearchFilters,
    ) -> Result<Filters, SearchFailure> {
        if !filters.media_types.is_empty() {
            return Err(invalid("mediaTypes"));
        }
        if filters.folder.is_some() {
            return Err(invalid("folder"));
        }
        if scope.excluded_folder_ids.len() > MAX_EXCLUDED_FOLDERS {
            return Err(invalid("excludedFolderIds"));
        }
        let mut excluded: Vec<u64> = scope
            .excluded_folder_ids
            .iter()
            .map(|id| u64::try_from(*id).map_err(|_| invalid("excludedFolderIds")))
            .collect::<Result<_, _>>()?;
        let mut f = self.filters(filters)?;
        f.media_types = match scope.media {
            MomentMedia::All => vec![MediaType::Video, MediaType::Audio],
            MomentMedia::Video => vec![MediaType::Video],
            MomentMedia::Audio => vec![MediaType::Audio],
        };
        f.hidden_folder_ids.append(&mut excluded);
        f.hidden_folder_ids.sort_unstable();
        f.hidden_folder_ids.dedup();
        Ok(f)
    }

    /// 장면 검색 한 페이지 (blocking — `spawn_blocking` 에서 호출).
    pub fn search_moments(&self, req: &MomentSearchRequest) -> Result<MomentPage, SearchFailure> {
        let started = Instant::now();
        let limit = usize::try_from(req.limit)
            .ok()
            .filter(|_| (1..=MAX_PAGE_FILES).contains(&req.limit))
            .ok_or_else(|| invalid("limit"))?;
        let text = req.query.trim();
        if text.is_empty() || text.contains('\0') || text.chars().count() > MAX_QUERY_CHARS {
            return Err(invalid("query"));
        }
        let min_ms = non_negative(req.moment_min_ms, "momentMinMs")?;
        let max_ms = non_negative(req.moment_max_ms, "momentMaxMs")?;
        if let (Some(min), Some(max)) = (min_ms, max_ms)
            && min > max
        {
            return Err(invalid("momentMs"));
        }
        let offset = match req.cursor.as_deref() {
            Some(c) => Some(decode_cursor(c).ok_or(SearchError::StaleCursor)?),
            None => None,
        };
        let filters = self.moment_filters(&req.scope, &req.filters)?;
        let print = fingerprint(&[
            text,
            &format!("{filters:?}"),
            &format!("{:?}", req.scope),
            &format!("{:?}", req.sort),
            &format!("{:?}", req.mode),
            &format!("{min_ms:?}/{max_ms:?}"),
        ]);
        let generation = self.segments.generation();
        let start = match offset {
            Some((g, p, o)) if g == generation && p == print => o,
            Some(_) => return Err(SearchError::StaleCursor.into()),
            None => 0,
        };

        // 필터 선적용: 허용 자산 집합을 상위 N 선택 단계 안에서 적용한다 (db.md §4)
        let allowed = self.vectors.allowed.assets(&self.handle, &filters)?;
        let pred_set = Arc::clone(&allowed);
        let top = self
            .segments
            .top_hits(text, Arc::new(move |id| pred_set.contains(id)), TOP_N)?;
        let tokens = query_token_set(text)?;
        let mut raw = Vec::with_capacity(top.hits.len());
        for h in top.hits {
            let normalized = normalize(&h.text);
            raw.push(RawHit {
                asset_id: h.asset_id,
                seq: h.seq,
                start_ms: h.start_ms as i64,
                end_ms: h.end_ms as i64,
                score: h.score,
                highlights: highlight_ranges(&normalized, &tokens)?,
                text: normalized,
            });
        }
        let mut groups = group_by_file(merge(raw), min_ms, max_ms);
        let total: usize = groups.iter().map(|g| g.moments.len()).sum();
        let total_files = groups.len();

        let (page, hydrated) = self.order_and_hydrate(&mut groups, req.sort, start, limit)?;
        let next_offset = page_range(total_files, start, limit).1;
        let mut items = Vec::new();
        let mut assets = Vec::with_capacity(hydrated.len());
        for g in &groups[page.0..page.1] {
            // hydrate 가 못 찾은 자산(그 사이 삭제)은 묶음째 뺀다
            let Some(summary) = hydrated.get(&(g.asset_id as i64)) else {
                continue;
            };
            assets.push(summary.clone());
            items.extend(g.moments.iter().map(hit_of));
        }
        Ok(MomentPage {
            items,
            assets,
            total: i64::try_from(total).unwrap_or(i64::MAX),
            total_files: i64::try_from(total_files).unwrap_or(i64::MAX),
            total_is_capped: top.capped,
            next_cursor: next_offset.map(|o| encode_cursor(generation, print, o)),
            took_ms: i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX),
            degraded: (req.mode == Some(SearchMode::Hybrid)).then_some(true),
        })
    }

    /// 정렬하고 페이지 범위의 자산을 hydrate 한다. 관련도 정렬은 페이지 자산만, 파일명·촬영일 정렬은 묶음 전체(≤1,000)를 1회 조회한다.
    fn order_and_hydrate(
        &self,
        groups: &mut [FileGroup],
        sort: MomentSort,
        start: usize,
        limit: usize,
    ) -> Result<(PageSpan, HashMap<i64, AssetSummary>), SearchFailure> {
        if start > groups.len() && start > 0 {
            return Err(SearchError::StaleCursor.into());
        }
        let to_ids = |gs: &[FileGroup]| gs.iter().map(|g| g.asset_id as i64).collect::<Vec<_>>();
        if sort == MomentSort::Relevance {
            sort_by_relevance(groups);
            let end = page_range(groups.len(), start, limit).0;
            let ids = to_ids(&groups[start.min(end)..end]);
            return Ok(((start.min(end), end), by_id(self.query.hydrate(&ids)?)));
        }
        let all = by_id(self.query.hydrate(&to_ids(groups))?);
        // 정렬 키 — 조회에 실패한 자산은 키가 없어 맨 뒤로 간다
        match sort {
            MomentSort::FileName => sort_by_key_asc(groups, |g| {
                all.get(&(g.asset_id as i64))
                    .map(|a| a.file_name.nfc().collect::<String>().to_lowercase())
            }),
            _ => {
                let modified = self.captured_fallback_enabled();
                sort_by_key_desc(groups, |g| {
                    all.get(&(g.asset_id as i64))
                        .and_then(|a| a.captured_at.or(modified.then_some(a.modified_at)))
                });
            }
        }
        let end = page_range(groups.len(), start, limit).0;
        Ok(((start.min(end), end), all))
    }

    /// 같은 범위·필터에서 자막이 있는 자산 수 / 전체 자산 수 (동영상·음성).
    pub fn moment_coverage(
        &self,
        req: &MomentCoverageRequest,
    ) -> Result<MomentCoverage, SearchFailure> {
        let filters = self.moment_filters(&req.scope, &req.filters)?;
        let allowed = self.vectors.allowed.assets(&self.handle, &filters)?;
        let counted = self
            .pool
            .read(|c| Ok(count_transcribed(c, &allowed)))
            .map_err(IngestError::from)?;
        let subtitled = counted.map_err(IngestError::from)?;
        Ok(MomentCoverage {
            subtitled,
            total: i64::try_from(allowed.len()).unwrap_or(i64::MAX),
        })
    }
}

fn count_transcribed(
    c: &rusqlite::Connection,
    allowed: &mam_vector::IdSet,
) -> rusqlite::Result<i64> {
    let mut stmt = c.prepare_cached(TRANSCRIBED_ASSETS_SQL)?;
    let mut rows = stmt.query([])?;
    let mut n = 0i64;
    while let Some(r) = rows.next()? {
        if u64::try_from(r.get::<_, i64>(0)?).is_ok_and(|id| allowed.contains(id)) {
            n += 1;
        }
    }
    Ok(n)
}

fn by_id(v: Vec<AssetSummary>) -> HashMap<i64, AssetSummary> {
    v.into_iter().map(|a| (a.asset_id, a)).collect()
}

fn hit_of(m: &crate::moment_merge::Moment) -> MomentHit {
    MomentHit {
        asset_id: m.asset_id as i64,
        start_ms: m.start_ms,
        end_ms: m.end_ms,
        source: MomentSource::Subtitle,
        text: Some(m.text.clone()),
        highlights: m.highlights.clone(),
        frame: None,
    }
}

#[cfg(test)]
#[path = "search_moments_tests.rs"]
mod tests;
