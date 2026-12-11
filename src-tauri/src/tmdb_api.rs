//! TMDB command 의 본문 (명세 §8.1·§17.3) — Tauri 상태·`spawn_blocking` 과 분리해 시험할 수 있게 한 서비스. 모든 입력은 악의적으로 본다:
//! 프론트는 URL·경로·키를 줄 수 없고(인자는 id·번호·검색어뿐), 검색어는 코어의 쿼리 가드가 다시 검사한다.
//!
//! 게이트 순서: id 문법(`invalid_input`) → manifest 가 `meta.tmdb` 를 선언했는가(`not_found`). 노드 command 는 id 문법 → 활성·구성 provider(`plugin_disabled`/`not_found`) →
//! 그 트리의 `enrichments` 에 tmdb 원천이 있는가(`not_found`).
//! `pluginId` 의 의미(명세 §6.2): 플러그인 단위 command(status·consent·key·search·clear·retry)는 **보강 플러그인 E 의 id**, 노드 command 는 **노드 소유자(구성 플러그인)** —
//! 노드 command 는 트리의 `enrichments` 에서 E 를 골라 `(노드 소유자, E)` 를 서비스에 넘긴다(레거시 자기 보강은 E == 노드 소유자).
//! 동의·키 상태(`meta_consent_required`/`meta_config`)는 코어 게이트가 정한다. 오류 변환은 [`tmdb_error`] 한 곳이다 — 메시지에 쿼리·키·URL·경로를 넣지 않는다.

use std::sync::Arc;

use mam_ai::external::cli::UrlOpener;
use mam_core::tmdb::{
    ConfigKind, ConsentChange, GateBlock, ServiceError, StatusEnv, TmdbError, TmdbService,
    UnavailableKind, WorkerCore,
};
use mam_db::tmdb::MediaType;
use mam_plugin_runtime::{
    Permission, PluginJobs, PluginRuntime, ProviderInvoker, ProviderKind, RunError,
};

use crate::error::{CommandError, ErrorCode};
use crate::struct_dto::{StructFail, check_id, check_node, struct_error};
use crate::struct_enrich::{enrichments_of, tmdb_enricher};
use crate::tmdb_dto::{
    NodeDetail, NodeMeta, TmdbClearResult, TmdbKeyCheck, TmdbLinkTarget, TmdbRetryResult,
    TmdbSearchResult, TmdbStatus,
};
use crate::tmdb_notify::TmdbNotifier;

/// `tmdb_node_meta` 한 번에 받는 노드 수 상한
pub const MAX_NODE_IDS: usize = 500;
/// 사용자 연결 해제 뒤 소속 자산을 다시 대기시키는 우선순위 (피드·형제 재처리보다 뒤)
pub const REQUEUE_PRIORITY: i64 = 90;

const MSG_CONFIG: &str = "metadata API key is missing or invalid";
const MSG_UNAVAILABLE: &str = "metadata service unavailable";

/// 코어 오류 → command 오류 (명세 §8.1 표)
pub(crate) fn tmdb_error(e: ServiceError) -> CommandError {
    match e {
        ServiceError::Gate(GateBlock::ConsentMissing) => CommandError::new(
            ErrorCode::MetaConsentRequired,
            "metadata lookup requires consent",
        ),
        ServiceError::Gate(
            GateBlock::KeyMissing | GateBlock::KeyInvalidFormat | GateBlock::KeyRejected,
        )
        | ServiceError::Tmdb(TmdbError::Config(_)) => {
            CommandError::new(ErrorCode::MetaConfig, MSG_CONFIG)
        }
        ServiceError::Gate(GateBlock::PluginInactive) => {
            CommandError::new(ErrorCode::PluginDisabled, "plugin is disabled")
        }
        ServiceError::Tmdb(TmdbError::NotFound) => {
            CommandError::new(ErrorCode::NotFound, "not found")
        }
        ServiceError::Tmdb(TmdbError::Unavailable(UnavailableKind::Offline)) => {
            CommandError::new(ErrorCode::Offline, "metadata service is offline")
        }
        ServiceError::Tmdb(TmdbError::Unavailable(_)) => {
            CommandError::new(ErrorCode::ProviderError, MSG_UNAVAILABLE)
        }
        ServiceError::InvalidQuery(_) => {
            CommandError::new(ErrorCode::InvalidInput, "invalid input: query")
        }
        ServiceError::InvalidInput => CommandError::new(ErrorCode::InvalidInput, "invalid input"),
        ServiceError::Db(cause) => {
            CommandError::logged(ErrorCode::Internal, "database is not available", &cause)
        }
    }
}

pub struct TmdbApiDeps {
    pub runtime: Arc<PluginRuntime>,
    pub service: Arc<TmdbService>,
    pub jobs: Arc<PluginJobs>,
    /// 워커가 없으면(시작 실패) `None` — 상태는 항상 `offline: false`
    pub worker: Option<Arc<WorkerCore>>,
    pub notifier: Arc<TmdbNotifier>,
    pub opener: Arc<dyn UrlOpener>,
    /// 작업 일시정지 (`JobQueue::is_paused(JobKind::Plugin)`)
    pub paused: Arc<dyn Fn() -> bool + Send + Sync>,
}

pub struct TmdbApi {
    d: TmdbApiDeps,
}

impl TmdbApi {
    pub fn new(deps: TmdbApiDeps) -> Self {
        Self { d: deps }
    }

    /// manifest 가 `meta.tmdb` 를 선언한 플러그인인가 — 꺼져 있어도 된다(동의·키 확인은 켜기 전에 한다)
    fn declared(&self, plugin: &str) -> Result<(), CommandError> {
        check_id(plugin).map_err(struct_error)?;
        if self
            .d
            .runtime
            .declares_permission(plugin, Permission::MetaTmdb)
        {
            Ok(())
        } else {
            Err(CommandError::new(ErrorCode::NotFound, "plugin not found"))
        }
    }

    /// 노드 command 의 게이트 — 활성·상태 Ok 인 구성 provider + 그 트리를 보강하는 TMDB 원천. 돌려주는 값은 메타 소유자(E)의 id.
    /// 보강이 없으면(동의 전·보강 꺼짐·원천 없음) `not_found` — 화면은 `enrichments` 가 비면 노드 command 를 부르지 않는다
    fn structure(&self, plugin: &str, provider: &str) -> Result<String, CommandError> {
        check_id(plugin).map_err(struct_error)?;
        check_id(provider).map_err(struct_error)?;
        let spec = self.d.runtime.provider(plugin, provider)?;
        if spec.kind != ProviderKind::Structure {
            return Err(RunError::UnknownTarget.into());
        }
        let enrichments = enrichments_of(&self.d.runtime, plugin, provider);
        tmdb_enricher(&enrichments)
            .map(str::to_owned)
            .ok_or_else(|| {
                CommandError::new(ErrorCode::NotFound, "no metadata enrichment for this tree")
            })
    }

    fn kick(&self) {
        if let Some(w) = &self.d.worker {
            w.kick_repair();
        }
    }

    pub fn status(&self, plugin: &str) -> Result<TmdbStatus, CommandError> {
        self.declared(plugin)?;
        let env = StatusEnv {
            offline: self.d.worker.as_ref().is_some_and(|w| w.offline()),
            paused: (self.d.paused)(),
        };
        Ok(self
            .d
            .service
            .status(plugin, env)
            .map_err(tmdb_error)?
            .into())
    }

    /// 동의 저장·철회 — 저장하면 보수 패스를 앞당기고, 철회는 캐시·포스터·자동 연결을 지운다(고정 연결은 유지)
    pub fn set_consent(&self, plugin: &str, given: bool) -> Result<TmdbStatus, CommandError> {
        self.declared(plugin)?;
        let change = self
            .d
            .service
            .set_consent(plugin, given)
            .map_err(tmdb_error)?;
        // 코어가 같은 트랜잭션으로 `meta.tmdb` 허용을 더하거나 뺐다 — 런타임 항목·권한 레지스트리(메모리)를 DB 에 맞춘다
        self.d.runtime.reload_granted(plugin)?;
        if change == ConsentChange::Granted {
            self.kick();
        }
        self.d.notifier.notify(plugin);
        self.status(plugin)
    }

    /// 키 확인 — 동의 전에는 `meta_consent_required`, 그 밖의 결과는 값으로 돌려준다
    pub fn check_key(&self, plugin: &str) -> Result<TmdbKeyCheck, CommandError> {
        self.declared(plugin)?;
        if !self.d.service.gate().has_consent(plugin) {
            return Err(tmdb_error(ServiceError::Gate(GateBlock::ConsentMissing)));
        }
        let result = match self.d.service.check_key(plugin) {
            Ok(()) => {
                self.kick();
                "ok"
            }
            Err(ServiceError::Gate(GateBlock::KeyMissing))
            | Err(ServiceError::Tmdb(TmdbError::Config(ConfigKind::Missing))) => "missing",
            Err(ServiceError::Gate(GateBlock::KeyInvalidFormat))
            | Err(ServiceError::Tmdb(TmdbError::Config(ConfigKind::InvalidFormat))) => {
                "invalidFormat"
            }
            Err(ServiceError::Gate(GateBlock::KeyRejected))
            | Err(ServiceError::Tmdb(TmdbError::Config(ConfigKind::Rejected))) => "rejected",
            Err(ServiceError::Tmdb(TmdbError::Unavailable(UnavailableKind::Offline))) => "offline",
            Err(ServiceError::Tmdb(_)) => "unavailable",
            Err(other) => return Err(tmdb_error(other)),
        };
        Ok(TmdbKeyCheck { result })
    }

    /// 노드 id 목록 검사 — 1..=500, 각 id ≥ 1. 중복은 첫 등장 순서를 지키며 뺀다
    fn node_ids(ids: Vec<i64>) -> Result<Vec<i64>, CommandError> {
        if ids.is_empty() || ids.len() > MAX_NODE_IDS {
            return Err(struct_error(StructFail::Invalid("nodeIds")));
        }
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            let id = check_node(id).map_err(|_| struct_error(StructFail::Invalid("nodeIds")))?;
            if seen.insert(id) {
                out.push(id);
            }
        }
        Ok(out)
    }

    pub fn node_meta(
        &self,
        plugin: &str,
        provider: &str,
        node_ids: Vec<i64>,
    ) -> Result<Vec<NodeMeta>, CommandError> {
        let meta = self.structure(plugin, provider)?;
        let ids = Self::node_ids(node_ids)?;
        self.d
            .service
            .node_meta(plugin, provider, &meta, &ids)
            .map_err(tmdb_error)
    }

    pub fn node_detail(
        &self,
        plugin: &str,
        provider: &str,
        node_id: i64,
    ) -> Result<NodeDetail, CommandError> {
        let meta = self.structure(plugin, provider)?;
        let id = check_node(node_id).map_err(struct_error)?;
        self.d
            .service
            .node_detail(plugin, provider, &meta, id)
            .map_err(tmdb_error)
    }

    /// 연결 변경 Dialog 검색 — `/3/search/multi` 1회(또는 캐시), 결과 항목마다 `mediaType`
    pub fn search(&self, plugin: &str, query: &str) -> Result<TmdbSearchResult, CommandError> {
        self.declared(plugin)?;
        let lang = self.d.service.app_language();
        let found = self
            .d
            .service
            .direct_search(plugin, query, lang)
            .map_err(tmdb_error)?;
        Ok(found.into())
    }

    fn one_meta(
        &self,
        plugin: &str,
        provider: &str,
        meta: &str,
        node: i64,
    ) -> Result<NodeMeta, CommandError> {
        self.d
            .service
            .node_meta(plugin, provider, meta, &[node])
            .map_err(tmdb_error)?
            .into_iter()
            .next()
            .ok_or_else(CommandError::internal)
    }

    /// 사용자 고정 연결(`target`) 또는 "연결 없음"(`None`) — 1단 노드만, 대상은 판정 없이 바로 상세·포스터를 받는다
    pub fn set_link(
        &self,
        plugin: &str,
        provider: &str,
        node_id: i64,
        target: Option<TmdbLinkTarget>,
    ) -> Result<NodeMeta, CommandError> {
        let meta = self.structure(plugin, provider)?;
        let node = check_node(node_id).map_err(struct_error)?;
        let target = match target {
            None => None,
            Some(t) => {
                let media = MediaType::parse(&t.media_type)
                    .ok_or_else(|| struct_error(StructFail::Invalid("target")))?;
                Some((media, t.tmdb_id))
            }
        };
        self.d
            .service
            .set_link(plugin, provider, &meta, node, target)
            .map_err(tmdb_error)?;
        // E 알림이 대상 구성 플러그인(노드 소유자)에도 나간다 — 레거시(E == 노드 소유자)는 한 번
        self.d.notifier.notify(&meta);
        self.one_meta(plugin, provider, &meta, node)
    }

    /// 고정을 지우고 다시 판단하게 한다 — 그 노드를 맡는 보강 provider 가 있으면 그 노드 작업을 `RESET_LINK` 로 touch 한다(자산 재대기 없음).
    /// 보강자가 없으면(레거시: 구성이 `meta.tmdb` 를 직접 가짐) 소속 자산을 다시 대기시킨다 — 대기 작업이 많아 거부되면 해제는 유지하고 경고만 남긴다(다음 "전체 다시 실행"이 되돌린다)
    pub fn reset_link(
        &self,
        plugin: &str,
        provider: &str,
        node_id: i64,
    ) -> Result<NodeMeta, CommandError> {
        let meta = self.structure(plugin, provider)?;
        let node = check_node(node_id).map_err(struct_error)?;
        let assets = self
            .d
            .service
            .reset_link(plugin, provider, node)
            .map_err(tmdb_error)?;
        let touched = self
            .d
            .jobs
            .touch_enrichment_node(plugin, provider, node)
            .unwrap_or_else(|e| {
                tracing::warn!(plugin, error = %e, "cannot touch the enrichment task after a link reset");
                0
            });
        if touched == 0
            && let Err(e) = self
                .d
                .jobs
                .requeue_assets(plugin, &assets, REQUEUE_PRIORITY)
        {
            tracing::warn!(plugin, error = %e, "cannot requeue assets after a link reset");
        }
        self.d.notifier.notify(&meta);
        self.one_meta(plugin, provider, &meta, node)
    }

    pub fn clear_cache(&self, plugin: &str) -> Result<TmdbClearResult, CommandError> {
        self.declared(plugin)?;
        let report = self.d.service.clear_cache(plugin).map_err(tmdb_error)?;
        self.d.notifier.notify(plugin);
        Ok(TmdbClearResult {
            deleted_entries: report.entries,
            deleted_images: report.images,
        })
    }

    pub fn retry_failed(&self, plugin: &str) -> Result<TmdbRetryResult, CommandError> {
        self.declared(plugin)?;
        let requeued = self.d.service.retry_failed(plugin).map_err(tmdb_error)?;
        Ok(TmdbRetryResult { requeued })
    }

    /// TMDB 페이지를 기본 브라우저로 연다 — URL 은 호스트가 `https://www.themoviedb.org/{tv|movie}/{id}` 로 조립한다
    pub fn open_page(
        &self,
        plugin: &str,
        provider: &str,
        node_id: i64,
    ) -> Result<(), CommandError> {
        let meta = self.structure(plugin, provider)?;
        let node = check_node(node_id).map_err(struct_error)?;
        let (media, id) = self
            .d
            .service
            .node_target(plugin, provider, &meta, node)
            .map_err(tmdb_error)?
            .ok_or_else(|| CommandError::new(ErrorCode::NotFound, "no linked work"))?;
        let url = format!("https://www.themoviedb.org/{}/{id}", media.as_str());
        self.d
            .opener
            .open(&url)
            .map_err(|e| CommandError::logged(ErrorCode::OpenFailed, "cannot open the page", &e))
    }
}
