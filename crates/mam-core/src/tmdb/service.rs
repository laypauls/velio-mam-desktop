//! `TmdbService` — 게이트웨이(캐시 읽기)·IPC(직접 검색·키 확인·동의·연결)가 공유하는 진입점 (명세 §5.8).
//!
//! 사용자 IPC 요청(`direct_search`·`check_key`·`set_link` 뒤 상세)은 그룹 판정 없이 priority 0 이다. 게이트가 닫혀 있으면 어떤 경로도
//! TMDB 를 부르지 않는다. 노드 메타·상태 집계(`node_meta`·`node_detail`·`status`)는 IPC DTO 와 함께 B4 에서 붙인다.

use std::sync::{Arc, Mutex};

use mam_db::plugin_settings::{self, META_CONSENT};
use mam_db::{PoolError, Priority, plugin_registry};

use super::client::TmdbClient;
use super::error::{ConfigKind, TmdbError};
use super::gate::{GateBlock, GateState};
use super::query::{self, QueryReject};
use super::targets::{MetaTargets, SelfTargets, TargetTree};
use super::trim::{Candidate, SearchBody};
use super::{TmdbGate, TmdbShared, language, store};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CacheRead {
    Hit {
        /// `ok` | `not_found`
        status: String,
        body: Option<String>,
        stale: bool,
    },
    Miss,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceError {
    Gate(GateBlock),
    Tmdb(TmdbError),
    InvalidQuery(QueryReject),
    /// 언어·노드·깊이 등 입력이 규칙을 어김
    InvalidInput,
    Db(String),
}

impl From<PoolError> for ServiceError {
    fn from(e: PoolError) -> Self {
        Self::Db(e.to_string())
    }
}

impl From<rusqlite::Error> for ServiceError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Db(e.to_string())
    }
}
pub struct TmdbService {
    pub(super) s: TmdbShared,
    pub(super) client: TmdbClient,
    waker: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    targets: Mutex<Option<Arc<dyn MetaTargets>>>,
}

impl TmdbService {
    pub fn new(shared: TmdbShared) -> Self {
        let client = TmdbClient::new(Arc::clone(&shared.http), Arc::clone(&shared.clock));
        Self {
            s: shared,
            client,
            waker: Mutex::new(None),
            targets: Mutex::new(None),
        }
    }

    /// 메타 소유자 → 대상 구성 트리 연결 (상태 집계의 연결 수가 쓴다). 연결하지 않으면 [`SelfTargets`] — 레거시(자기 자신이 대상)
    pub fn set_meta_targets(&self, targets: Arc<dyn MetaTargets>) {
        *self.targets.lock().unwrap_or_else(|p| p.into_inner()) = Some(targets);
    }

    /// 메타 소유자 `meta_plugin_id` 의 대상 구성 트리
    pub(super) fn targets_of(&self, meta_plugin_id: &str) -> Vec<TargetTree> {
        let t = self
            .targets
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        match t {
            Some(t) => t.targets_of(meta_plugin_id),
            None => SelfTargets.targets_of(meta_plugin_id),
        }
    }

    /// 워커 깨우기 연결 (`TmdbWorker::wake`)
    pub fn set_waker(&self, f: Arc<dyn Fn() + Send + Sync>) {
        *self.waker.lock().unwrap_or_else(|p| p.into_inner()) = Some(f);
    }

    pub(super) fn wake(&self) {
        if let Some(f) = self
            .waker
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
        {
            f();
        }
    }

    pub fn gate(&self) -> &TmdbGate {
        &self.s.gate
    }

    pub fn miss(&self) -> &super::MissBuffer {
        &self.s.miss
    }

    fn gate_state(&self, plugin_id: &str) -> GateState {
        self.s.gate.state(plugin_id, &*self.s.grants)
    }

    fn open(&self, plugin_id: &str) -> Result<super::Auth, ServiceError> {
        match self.gate_state(plugin_id).into_block() {
            Err(auth) => Ok(auth),
            Ok(block) => Err(ServiceError::Gate(block)),
        }
    }

    /// 앱 언어에서 정한 TMDB 언어 — 게이트웨이가 `language` 생략 시 쓴다
    pub fn app_language(&self) -> &'static str {
        language::from_app(&(self.s.app_language)())
    }

    /// 게이트가 열려 있는가 (동의·키·형식·거부 표지·플러그인 상태) — 미스 응답 문구를 고르는 데 쓴다. 요청은 만들지 않는다
    pub fn gate_open(&self, plugin_id: &str) -> bool {
        self.gate_state(plugin_id).is_open()
    }

    fn read_in(
        conn: &rusqlite::Connection,
        id: &str,
        key: &str,
        now: i64,
    ) -> rusqlite::Result<CacheRead> {
        let Some(pr) = plugin_registry::lookup(conn, id)? else {
            return Ok(CacheRead::Miss);
        };
        Ok(match store::read(conn, pr, key, now)? {
            Some(h) => CacheRead::Hit {
                status: h.row.status,
                body: h.row.body,
                stale: h.stale,
            },
            None => CacheRead::Miss,
        })
    }

    /// 캐시 읽기 (게이트웨이 히트 경로) — 만료 전 히트만. `stale` 이면 호출자가 새로 받기 요청을 낸다
    pub fn read_cache(&self, plugin_id: &str, key: &str, now: i64) -> Result<CacheRead, PoolError> {
        let (id, key) = (plugin_id.to_owned(), key.to_owned());
        self.s
            .pool
            .read(|conn| Ok(Self::read_in(conn, &id, &key, now)?))
    }

    /// [`read_cache`](Self::read_cache) 와 같되 호출 마감까지만 기다린다 (게이트웨이용 — 마감을 넘기면 `DeadlineExceeded`)
    pub fn read_cache_until(
        &self,
        plugin_id: &str,
        key: &str,
        now: i64,
        deadline: std::time::Instant,
    ) -> Result<CacheRead, PoolError> {
        let (id, key) = (plugin_id.to_owned(), key.to_owned());
        self.s
            .pool
            .read_until(deadline, |conn| Ok(Self::read_in(conn, &id, &key, now)?))
    }

    /// 검색 캐시 읽기 — [`read_cache`](Self::read_cache) 와 같다
    pub fn read_search(
        &self,
        plugin_id: &str,
        key: &str,
        now: i64,
    ) -> Result<CacheRead, PoolError> {
        self.read_cache(plugin_id, key, now)
    }

    /// 연결 변경 Dialog 검색 (priority 0, 그룹 판정 없음) — 신선한 캐시가 있으면 그대로, 없으면 `/3/search/multi` 1회 후 캐시에도 쓴다
    pub fn direct_search(
        &self,
        plugin_id: &str,
        query_text: &str,
        lang: &str,
    ) -> Result<Vec<Candidate>, ServiceError> {
        let lang = language::validate(lang).ok_or(ServiceError::InvalidInput)?;
        let clean = query::validate_query(query_text).map_err(ServiceError::InvalidQuery)?;
        let norm = query::normalize(&clean);
        let auth = self.open(plugin_id)?;
        let key = query::search_key(lang, &norm);
        let now = self.s.clock.now_ms();
        if let Ok(CacheRead::Hit {
            body: Some(body),
            stale: false,
            ..
        }) = self.read_cache(plugin_id, &key, now)
            && let Ok(b) = serde_json::from_str::<SearchBody>(&body)
        {
            return Ok(b.results);
        }
        self.s.limiter.try_acquire().map_err(|retry_after| {
            ServiceError::Tmdb(TmdbError::Unavailable(
                super::UnavailableKind::RateLimited { retry_after },
            ))
        })?;
        let found = self.client.search(&auth, &norm, lang).map_err(|e| {
            if e == TmdbError::Config(ConfigKind::Rejected) {
                self.s.gate.mark_rejected(plugin_id, &auth);
            }
            ServiceError::Tmdb(e)
        })?;
        let body = serde_json::to_string(&SearchBody {
            results: found.clone(),
        })
        .map_err(|e| ServiceError::Db(e.to_string()))?;
        let (id, now2) = (plugin_id.to_owned(), self.s.clock.now_ms());
        self.s.pool.write(Priority::High, move |conn| {
            let tx = conn.transaction()?;
            // 철회가 먼저 커밋됐다면 쓰지 않는다 (같은 쓰기 스레드라 철회와 직렬)
            if plugin_settings::get(&tx, META_CONSENT, &id)?.is_some()
                && let Ok(pr) = plugin_registry::ensure(&tx, &id)
            {
                store::write_ok(&tx, pr, &key, store::KIND_SEARCH, &body, now2)?;
            }
            tx.commit()?;
            Ok(())
        })?;
        Ok(found)
    }

    /// 키 확인 — `/3/configuration` 1건 (게이트가 열려 있어야 한다). 401 이면 거부 표지를 남긴다
    pub fn check_key(&self, plugin_id: &str) -> Result<(), ServiceError> {
        let auth = self.open(plugin_id)?;
        self.s.limiter.try_acquire().map_err(|retry_after| {
            ServiceError::Tmdb(TmdbError::Unavailable(
                super::UnavailableKind::RateLimited { retry_after },
            ))
        })?;
        self.client.configuration(&auth).map_err(|e| {
            if e == TmdbError::Config(ConfigKind::Rejected) {
                self.s.gate.mark_rejected(plugin_id, &auth);
            }
            ServiceError::Tmdb(e)
        })
    }
}
