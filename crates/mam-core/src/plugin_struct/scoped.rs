//! 범위(전역·그룹) 지정 구성 조회 — `StructService` 의 `*_in` 메서드와 그룹 집계 캐시 경로 (명세 §3.3·§3.4·§4).
//!
//! 전역 메서드(`census`·`children`·`page` …)는 `StructScope::All` 로 이 메서드들에 위임한다. 그룹은 지문(전역 지문 ⊕ 그룹 범위)으로
//! 별도 캐시(`CensusCache` 의 그룹 LRU)에서 찾고, 미스면 폴더 범위마다 집계한다 (`census::compute` 의 `ranges`).

use std::sync::Arc;

use rusqlite::Connection;

use super::{
    COUNT_CACHE_MAX, Census, ChildrenPage, NodePath, PageRequest, StructPage, StructParams,
    StructScope, StructService, cache, census, count, gallery, nav, refs,
};
use crate::scan::IngestError;

/// 범위 집계 + 같은 읽기 연결에서 이어 쓰는 값 (`group_json` = 그룹 거름 질의의 마지막 인자, 전역은 `None`)
pub(super) struct Scoped {
    pub(super) census: Arc<Census>,
    pub(super) pr: i64,
    pub(super) vr: i64,
    pub(super) group_json: Option<String>,
}

impl StructService {
    /// [`census`](Self::census) 의 범위 지정 판 — `Group` 은 그룹 폴더 범위 안의 소속만 센다 (그룹이 없으면 `NotFound`)
    pub fn census_in(
        &self,
        scope: StructScope,
        plugin_id: &str,
        provider_id: &str,
        params: &StructParams,
    ) -> Result<Arc<Census>, IngestError> {
        self.read(|c| {
            Ok(self
                .census_scoped(c, scope, plugin_id, provider_id, params)?
                .census)
        })
    }

    /// 범위(전역·그룹)별 집계 — 그룹은 지문(전역 지문 ⊕ 그룹 범위)으로 별도 캐시에서 찾고, 미스면 폴더 범위마다 계산한다.
    /// 그룹 범위는 지문과 같은 질의에서 읽어 **지문과 계산이 같은 범위**를 쓴다.
    pub(super) fn census_scoped(
        &self,
        conn: &Connection,
        scope: StructScope,
        plugin_id: &str,
        provider_id: &str,
        params: &StructParams,
    ) -> Result<Scoped, IngestError> {
        let (pr, vr) = refs(conn, plugin_id, provider_id)?;
        let base = cache::fingerprint(conn, pr, vr, params)?;
        match scope {
            StructScope::All => {
                let cached = self.lock().get((pr, vr), base);
                let census = match cached {
                    Some(hit) => hit,
                    None => {
                        let fresh = Arc::new(census::compute(
                            conn,
                            pr,
                            vr,
                            params,
                            base,
                            self.id_list_cap,
                            None,
                        )?);
                        self.lock().put((pr, vr), Arc::clone(&fresh));
                        fresh
                    }
                };
                Ok(Scoped {
                    census,
                    pr,
                    vr,
                    group_json: None,
                })
            }
            StructScope::Group(group_id) => {
                let (fp, ranges) =
                    cache::group_fingerprint(conn, base, group_id)?.ok_or(IngestError::NotFound)?;
                let group_json = Some(crate::library_groups::ranges::to_json(&ranges));
                let key = (pr, vr, group_id);
                let cached = self.lock().get_group(key, fp);
                let census = match cached {
                    Some(hit) => hit,
                    None => {
                        let fresh = Arc::new(census::compute(
                            conn,
                            pr,
                            vr,
                            params,
                            fp,
                            self.id_list_cap,
                            Some(&ranges),
                        )?);
                        self.lock().put_group(key, Arc::clone(&fresh));
                        fresh
                    }
                };
                Ok(Scoped {
                    census,
                    pr,
                    vr,
                    group_json,
                })
            }
        }
    }

    /// 레지스트리에 아직 없는 구성(선언만 됨 — 업그레이드 직후 등)의 "분류 전" 수 — `census_in` 이 `NotFound` 일 때 쓴다.
    /// 범위 안 대상 자산 전부를 센다. 읽기 전용이라 레지스트리 행을 만들지 않는다. 그룹이 없으면 `NotFound`.
    pub fn unprocessed_unregistered(
        &self,
        scope: StructScope,
        plugin_id: &str,
        params: &StructParams,
    ) -> Result<i64, IngestError> {
        self.read(|c| {
            let pr = mam_db::plugin_registry::lookup(c, plugin_id)?;
            let n = match scope {
                StructScope::All => census::unprocessed_unregistered(c, pr, params, None)?,
                StructScope::Group(g) => {
                    let (_, ranges) =
                        cache::group_fingerprint(c, 0, g)?.ok_or(IngestError::NotFound)?;
                    census::unprocessed_unregistered(c, pr, params, Some(&ranges))?
                }
            };
            Ok(n)
        })
    }

    /// 그룹이 지워졌을 때 그 그룹의 집계 캐시를 비운다 (메모리 회수 — 정확성과 무관: 그룹 번호는 다시 쓰이지 않는다)
    pub fn forget_group(&self, group_id: i64) {
        self.lock().forget_group(group_id);
    }

    /// [`children`](Self::children) 의 범위 지정 판 — 그룹은 그룹 건수 > 0 인 노드만
    #[allow(clippy::too_many_arguments)]
    pub fn children_in(
        &self,
        scope: StructScope,
        plugin_id: &str,
        provider_id: &str,
        params: &StructParams,
        parent: Option<i64>,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<ChildrenPage, IngestError> {
        let census = self.census_in(scope, plugin_id, provider_id, params)?;
        nav::children_page(&census, parent, cursor, limit)
    }

    /// [`node_path`](Self::node_path) 의 범위 지정 판 — 그룹에서 안 보이는 노드는 `NotFound`, `count` 는 그룹 건수
    pub fn node_path_in(
        &self,
        scope: StructScope,
        plugin_id: &str,
        provider_id: &str,
        params: &StructParams,
        node: i64,
    ) -> Result<NodePath, IngestError> {
        let census = self.census_in(scope, plugin_id, provider_id, params)?;
        nav::node_path(&census, node)
    }

    /// [`page`](Self::page) 의 범위 지정 판 — 그룹은 그룹 집계 기준의 노드 집합·순서·`total`·커서에 그룹 폴더 범위 거름을 더한다
    pub fn page_in(
        &self,
        scope: StructScope,
        plugin_id: &str,
        provider_id: &str,
        params: &StructParams,
        req: &PageRequest,
    ) -> Result<StructPage, IngestError> {
        self.read(|c| {
            let s = self.census_scoped(c, scope, plugin_id, provider_id, params)?;
            let group = s.group_json.as_deref();
            let total = self.total_on(c, &s, params, req)?;
            gallery::page(c, s.pr, s.vr, &s.census, params, req, total, group)
        })
    }

    /// [`total`](Self::total) 의 범위 지정 판 — 그룹 지문이 캐시 키에 들어 있어 전역 건수와 섞이지 않는다
    pub fn total_in(
        &self,
        scope: StructScope,
        plugin_id: &str,
        provider_id: &str,
        params: &StructParams,
        req: &PageRequest,
    ) -> Result<i64, IngestError> {
        self.read(|c| {
            let s = self.census_scoped(c, scope, plugin_id, provider_id, params)?;
            self.total_on(c, &s, params, req)
        })
    }

    fn total_on(
        &self,
        conn: &Connection,
        s: &Scoped,
        params: &StructParams,
        req: &PageRequest,
    ) -> Result<i64, IngestError> {
        let base = count::census_total(&s.census, req.sel)?;
        let Some(filter) = count::filter_key(params, req) else {
            return Ok(base);
        };
        // 그룹 집계의 지문은 그룹 번호·범위를 해시하므로 전역·다른 그룹과 키가 겹치지 않는다
        let key = (s.pr, s.vr, s.census.fingerprint, filter);
        if let Some(hit) = self.counts().get(&key) {
            return Ok(*hit);
        }
        let n = count::count(
            conn,
            s.pr,
            s.vr,
            &s.census,
            params,
            req,
            s.group_json.as_deref(),
        )?;
        let mut counts = self.counts();
        if counts.len() >= COUNT_CACHE_MAX {
            counts.clear();
        }
        counts.insert(key, n);
        Ok(n)
    }
}

impl StructService {
    /// 이미 계산돼 있는 **그룹 집계 캐시**만 보고 `node` 가 어느 그룹에서든 표시 노드인지 답한다 — 집계를 계산하지 않는다.
    /// `Some(true)` = 표시, `Some(false)` = 유효한 캐시는 있으나 모두 숨김, `None` = 유효한 캐시 없음 (TMDB 전송 판정 — 명세 §17.4 ⑤)
    pub fn peek_group_visible(
        &self,
        plugin_ref: i64,
        provider_ref: i64,
        params: &StructParams,
        node: i64,
    ) -> Result<Option<bool>, IngestError> {
        self.read(|c| {
            let ids = self.lock().group_ids(plugin_ref, provider_ref);
            if ids.is_empty() {
                return Ok(None);
            }
            let base = cache::fingerprint(c, plugin_ref, provider_ref, params)?;
            let mut found = false;
            for g in ids {
                let Some((fp, _)) = cache::group_fingerprint(c, base, g)? else {
                    continue;
                };
                let hit = self.lock().get_group((plugin_ref, provider_ref, g), fp);
                if let Some(census) = hit {
                    found = true;
                    if census.is_visible(node) {
                        return Ok(Some(true));
                    }
                }
            }
            Ok(found.then_some(false))
        })
    }
}
