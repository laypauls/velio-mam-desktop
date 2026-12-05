//! 플러그인 구성(structure provider) 서비스 — 배치·집계·갤러리·캐시 (명세 §2·§4.1·§4.2).
//!
//! 구성 소속은 파생 인덱스(Tantivy)에 넣지 않는다(V8(a)) — 수정·재매핑·`minMembers`·숨김 때문에 위치가 **조회 시점**에만 정해진다.
//! 그래서 이 모듈이 SQLite 에서 직접 계산한다. SQL 은 [`placement`] 한 곳에 있고, 숨김 조각(`not_in_hidden_folder!`)과
//! 범위 조각(`mam_db::asset_in_scope!`)을 그대로 이어 붙인다.
//!
//! - [`census`]: 배치 위치별 건수 -> 하위 포함 합계·minMembers·표시 트리 ([`Census`])
//! - [`gallery`]: 노드·가상 노드(분류되지 않음·확인 필요) 갤러리 페이지 (키셋 커서)
//! - [`nav`]: 자식 목록·경로·노드 검색
//! - [`cache`]: 구성별 [`Census`] 캐시와 지문
//! - [`location`]: `asset.get` 의 관리 폴더 기준 상대 경로
//! - [`siblings`]: 같은 폴더의 직계 파일 (`asset.siblings`·형제 재처리)
//!
//! 정수 키(`plugin_ref`·`provider_ref`)는 DB 안에서만 쓴다 — 이 서비스의 인자는 문자열 ID 이고, 읽기는 레지스트리 `lookup` 만 쓴다
//! (행을 만들지 않는다). 쓰기(수정)는 `Priority::High`, 오류는 [`IngestError`] 로 돌려준다(`NotFound`·`InvalidInput`).

pub mod cache;
pub mod census;
mod count;
pub mod edit;
mod exclude;
pub mod gallery;
pub mod info;
pub mod location;
pub mod nav;
pub mod placement;
pub mod siblings;
mod virtual_nodes;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use mam_db::plugin_registry;
use mam_db::plugin_struct::StructError;
use mam_db::{DbPool, Priority};
use rusqlite::Connection;

pub use cache::fingerprint;
pub use census::{Census, NodeView};
pub use gallery::{NodeSel, PageRequest, StructPage};
pub use info::AssetStructInfo;
pub use nav::{ChildrenPage, NodeInfo, NodeMatch, NodePath, PathEntry};

use crate::SharedClock;
use crate::scan::IngestError;

/// manifest 의 구성 provider 값 — 집계·갤러리가 쓴다 (`providers.structure[]` 의 `assetKinds`·`minMembers`·`minConfidence`)
#[derive(Debug, Clone, PartialEq)]
pub struct StructParams {
    /// `"image"`·`"video"`·`"audio"` — 비면 전체
    pub asset_kinds: Vec<String>,
    /// 1단 노드가 이 건수 미만이면 "분류되지 않음" 으로 합친다 (1 = 끄기)
    pub min_members: u32,
    /// 이 신뢰도 미만은 "확인 필요"
    pub min_confidence: f64,
    /// manifest `excludeClassifiedBy` (선언 순) — 이 구성의 "분류되지 않음"에서 뺄 같은 플러그인의 다른 구성
    pub exclude_by: Vec<ExcludeRef>,
}

/// 다른 구성 제외 대상 한 개 (manifest `excludeClassifiedBy` 항목 + 그 구성의 manifest 값)
#[derive(Debug, Clone, PartialEq)]
pub struct ExcludeRef {
    /// 같은 플러그인의 구성 provider 이름 — 정수 ref 는 집계 때 `lookup_provider` 로만 푼다(행 생성 안 함)
    pub provider_id: String,
    /// 그 구성의 `assetKinds` (비면 전체)
    pub asset_kinds: Vec<String>,
    /// 그 구성의 `minConfidence` — 미만이면 그 구성의 "확인 필요"라 제외 근거가 아니다
    pub min_confidence: f64,
}

/// 종류 목록 -> JSON 배열 — 비면 전체 종류. 알 수 없는 문자열은 버린다 (`StructParams::kinds_json`·제외 대상 종류 공용)
pub(crate) fn kinds_json_of(kinds: &[String]) -> String {
    let known = ["image", "video", "audio"];
    let kinds: Vec<&str> = if kinds.is_empty() {
        known.to_vec()
    } else {
        known
            .into_iter()
            .filter(|k| kinds.iter().any(|a| a == k))
            .collect()
    };
    serde_json::to_string(&kinds).unwrap_or_else(|_| "[]".to_owned())
}

impl StructParams {
    /// 질의 인자 `?4` — 비면 전체 종류. 알 수 없는 문자열은 버린다
    pub fn kinds_json(&self) -> String {
        kinds_json_of(&self.asset_kinds)
    }
}

/// 구성 서비스 — 집계 캐시를 가진다. 읽기는 읽기 연결, 수정은 쓰기 스레드(High)에서 실행한다.
pub struct StructService {
    pub(crate) pool: Arc<DbPool>,
    pub(crate) clock: SharedClock,
    cache: Mutex<cache::CensusCache>,
    /// 필터 반영 건수 캐시 — 키에 지문이 들어 있어 구성이 바뀌면 자연히 미적중. 상한을 넘으면 비운다
    counts: Mutex<HashMap<CountKey, i64>>,
    /// "분류되지 않음"·"확인 필요" id 목록 상한 ([`census::DEFAULT_ID_LIST_CAP`]) — 넘으면 그 목록 없이 SQL 경로
    id_list_cap: usize,
}

/// `(plugin_ref, provider_ref, 지문, 노드 선택·필터)`
type CountKey = (i64, i64, u64, String);
const COUNT_CACHE_MAX: usize = 256;

impl StructService {
    pub fn new(pool: Arc<DbPool>, clock: SharedClock) -> Self {
        Self {
            pool,
            clock,
            cache: Mutex::new(cache::CensusCache::default()),
            counts: Mutex::new(HashMap::new()),
            id_list_cap: census::DEFAULT_ID_LIST_CAP,
        }
    }

    /// id 목록 상한을 바꾼다 — 시험이 상한 초과 경로(SQL 폴백)를 작은 데이터로 확인할 때 쓴다 (운영은 기본값)
    #[must_use]
    pub fn with_id_list_cap(mut self, cap: usize) -> Self {
        self.id_list_cap = cap;
        self
    }

    pub(crate) fn read<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, IngestError>,
    ) -> Result<T, IngestError> {
        self.pool.read(|c| Ok(f(c)))?
    }

    /// 쓰기 스레드에서 한 트랜잭션으로 실행한다 — `f` 가 오류를 돌려주면 롤백한다
    pub(crate) fn write<T, F>(&self, f: F) -> Result<T, IngestError>
    where
        T: Send + 'static,
        F: FnOnce(&rusqlite::Transaction<'_>, i64) -> Result<T, StructError> + Send + 'static,
    {
        let now = self.clock.now_ms();
        let result = self.pool.write(Priority::High, move |c| {
            let tx = c.transaction()?;
            let out = f(&tx, now);
            if out.is_ok() {
                tx.commit()?;
            }
            Ok(out)
        })?;
        result.map_err(map_struct_error)
    }

    /// 구성의 현재 지문 (캐시를 거치지 않는다 — 1ms 미만) — `search_index` 의 `generation` 으로 줄여 쓴다
    pub fn fingerprint(
        &self,
        plugin_id: &str,
        provider_id: &str,
        params: &StructParams,
    ) -> Result<u64, IngestError> {
        self.read(|c| {
            let (pr, vr) = refs(c, plugin_id, provider_id)?;
            Ok(cache::fingerprint(c, pr, vr, params)?)
        })
    }

    /// 구성의 집계 — 지문이 같으면 캐시를 쓴다. 플러그인·구성이 레지스트리에 없으면 `NotFound`.
    pub fn census(
        &self,
        plugin_id: &str,
        provider_id: &str,
        params: &StructParams,
    ) -> Result<Arc<Census>, IngestError> {
        self.read(|c| Ok(self.census_on(c, plugin_id, provider_id, params)?.0))
    }

    /// 주어진 연결에서 집계를 얻는다 (읽기 연결 하나로 집계·질의를 이어 쓸 때). `(집계, plugin_ref, provider_ref)`
    fn census_on(
        &self,
        conn: &Connection,
        plugin_id: &str,
        provider_id: &str,
        params: &StructParams,
    ) -> Result<(Arc<Census>, i64, i64), IngestError> {
        let (pr, vr) = refs(conn, plugin_id, provider_id)?;
        let fp = cache::fingerprint(conn, pr, vr, params)?;
        if let Some(hit) = self.lock().get((pr, vr), fp) {
            return Ok((hit, pr, vr));
        }
        let fresh = Arc::new(census::compute(conn, pr, vr, params, fp, self.id_list_cap)?);
        self.lock().put((pr, vr), Arc::clone(&fresh));
        Ok((fresh, pr, vr))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, cache::CensusCache> {
        self.cache.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// 자식 노드 목록 (표시 노드만, `parent = None` = 1단)
    pub fn children(
        &self,
        plugin_id: &str,
        provider_id: &str,
        params: &StructParams,
        parent: Option<i64>,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<ChildrenPage, IngestError> {
        let census = self.census(plugin_id, provider_id, params)?;
        nav::children_page(&census, parent, cursor, limit)
    }

    /// 표시 노드의 경로·건수
    pub fn node_path(
        &self,
        plugin_id: &str,
        provider_id: &str,
        params: &StructParams,
        node: i64,
    ) -> Result<NodePath, IngestError> {
        let census = self.census(plugin_id, provider_id, params)?;
        nav::node_path(&census, node)
    }

    /// 제목 부분 일치 노드 검색 (이동·합치기 Dialog) — 표시 노드만
    pub fn find_nodes(
        &self,
        plugin_id: &str,
        provider_id: &str,
        params: &StructParams,
        query: &str,
        limit: usize,
    ) -> Result<Vec<NodeMatch>, IngestError> {
        let census = self.census(plugin_id, provider_id, params)?;
        Ok(nav::find_nodes(&census, query, limit))
    }

    /// 갤러리 페이지 — 집계와 질의를 같은 읽기 연결에서 실행한다
    pub fn page(
        &self,
        plugin_id: &str,
        provider_id: &str,
        params: &StructParams,
        req: &PageRequest,
    ) -> Result<StructPage, IngestError> {
        self.read(|c| {
            let (census, pr, vr) = self.census_on(c, plugin_id, provider_id, params)?;
            let total = self.total_on(c, pr, vr, &census, params, req)?;
            gallery::page(c, pr, vr, &census, params, req, total)
        })
    }

    /// 필터(`media_types`·`include_missing`·`online_volumes`)를 반영한 선택 노드의 건수 — 페이지 `total` 과 같은 값.
    /// 기본 필터면 집계 값, 아니면 COUNT 질의(결과는 `(지문, 필터)` 키로 캐시). 표시 노드가 아니면 `NotFound`
    pub fn total(
        &self,
        plugin_id: &str,
        provider_id: &str,
        params: &StructParams,
        req: &PageRequest,
    ) -> Result<i64, IngestError> {
        self.read(|c| {
            let (census, pr, vr) = self.census_on(c, plugin_id, provider_id, params)?;
            self.total_on(c, pr, vr, &census, params, req)
        })
    }

    fn total_on(
        &self,
        conn: &Connection,
        pr: i64,
        vr: i64,
        census: &Census,
        params: &StructParams,
        req: &PageRequest,
    ) -> Result<i64, IngestError> {
        let base = count::census_total(census, req.sel)?;
        let Some(filter) = count::filter_key(params, req) else {
            return Ok(base);
        };
        let key = (pr, vr, census.fingerprint, filter);
        if let Some(hit) = self.counts().get(&key) {
            return Ok(*hit);
        }
        let n = count::count(conn, pr, vr, census, params, req)?;
        let mut counts = self.counts();
        if counts.len() >= COUNT_CACHE_MAX {
            counts.clear();
        }
        counts.insert(key, n);
        Ok(n)
    }

    fn counts(&self) -> std::sync::MutexGuard<'_, HashMap<CountKey, i64>> {
        self.counts.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// 카드 보조 표시용 자산별 구성 정보 (입력 순, 소속 없는 자산은 생략)
    pub fn asset_infos(
        &self,
        plugin_id: &str,
        provider_id: &str,
        params: &StructParams,
        asset_ids: &[i64],
    ) -> Result<Vec<AssetStructInfo>, IngestError> {
        self.read(|c| {
            let (census, pr, vr) = self.census_on(c, plugin_id, provider_id, params)?;
            info::asset_infos(c, pr, vr, &census, params, asset_ids)
        })
    }
}

/// 문자열 ID 를 정수 키로 — 행을 만들지 않는다 (없으면 `NotFound`)
pub(crate) fn refs(
    conn: &Connection,
    plugin_id: &str,
    provider_id: &str,
) -> Result<(i64, i64), IngestError> {
    let pr = plugin_registry::lookup(conn, plugin_id)?.ok_or(IngestError::NotFound)?;
    let vr =
        plugin_registry::lookup_provider(conn, pr, provider_id)?.ok_or(IngestError::NotFound)?;
    Ok((pr, vr))
}

pub(crate) fn map_struct_error(e: StructError) -> IngestError {
    match e {
        StructError::NotFound => IngestError::NotFound,
        StructError::Invalid(why) => IngestError::InvalidInput(why),
        StructError::QuotaExceeded => IngestError::InvalidInput("quota"),
        StructError::Db(e) => IngestError::Sql(e),
    }
}
