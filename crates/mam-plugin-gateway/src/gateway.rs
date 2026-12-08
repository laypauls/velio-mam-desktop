//! 게이트웨이 본체 — `HostApi` 구현: 메서드 이름 정확 일치 -> 권한 검사 -> 메서드 실행. 오류는 정적 메시지로만 나간다.
//!
//! 플러그인 id 는 `CallCx` 에서만 읽는다(params 를 신뢰하지 않음). 게이트웨이는 `PluginHost` 를 참조하지 않는다(재진입 없음).
//! 호출 1회가 쓰는 DB 접근은 문장 1개 또는 작은 트랜잭션 1개이며 대기는 호출 마감(`scope.deadline`)을 넘지 않는다.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use mam_core::SharedClock;
use mam_core::tmdb::TmdbService;
use mam_core::plugin_files::PluginDataLayout;
use mam_core::userdata::UserData;
use mam_db::DbPool;
use mam_plugin_host::{CallCx, HostApi, HostError, LogLevel};
use mam_plugin_manifest::Permission;
use serde_json::Value;

use crate::enrich_targets::EnrichTargets;
use crate::errors::{GwError, NOT_FOUND_ASSET};
use crate::grants::GrantRegistry;
use crate::logs::{Admit, LogLimiter, LogSink, TracingSink, sanitize};
use crate::quota::Meters;
use crate::settings_file::PluginSettingsStore;

/// 제안 기본값(미측정) — 시험은 작은 값으로 바꿔 쓴다
#[derive(Debug, Clone)]
pub struct GatewayConfig {
    /// 썸네일이 있는 MAM 캐시 루트 (`mam_media::thumbnail_path` 의 기준)
    pub cache_root: PathBuf,
    /// 플러그인 데이터 루트(`MAMData/plugin-data`) — 설정 파일·이미지. `new` 는 `cache_root` 의 형제 `plugin-data` 로 정한다
    pub plugin_data_root: PathBuf,
    /// 플러그인당 KV 총량(바이트, 행 비용 = 키 + 값 + 64)
    pub kv_quota_bytes: u64,
    /// 값 1개의 compact JSON 직렬화 최대 바이트
    pub kv_value_max_bytes: usize,
    /// 썸네일 1개 최대 바이트
    pub derived_max_bytes: u64,
    /// 호출 1회에서 돌려줄 수 있는 파생 데이터 누적 바이트
    pub derived_budget_bytes: u64,
    /// DB 읽기·쓰기 대기 상한 (호출 마감이 더 이르면 마감)
    pub read_wait: Duration,
    pub write_wait: Duration,
    /// 자산당 태그 수 상한, 호출당 새 태그 이름 수 상한
    pub max_asset_tags: i64,
    pub max_new_tags_per_call: u32,
    /// 로그 토큰 버킷 (초당, burst)
    pub log_per_sec: u32,
    pub log_burst: u32,
    /// debug 로그는 디버그 로깅일 때만 남긴다
    pub debug_logging: bool,
}

impl GatewayConfig {
    pub fn new(cache_root: PathBuf) -> Self {
        Self {
            plugin_data_root: cache_root.with_file_name("plugin-data"),
            cache_root,
            kv_quota_bytes: 256 << 20,
            kv_value_max_bytes: 65_536,
            derived_max_bytes: 1 << 20,
            derived_budget_bytes: 32 << 20,
            read_wait: Duration::from_secs(2),
            write_wait: Duration::from_secs(3),
            max_asset_tags: 100,
            max_new_tags_per_call: 200,
            log_per_sec: 20,
            log_burst: 100,
            debug_logging: false,
        }
    }
}

pub struct Gateway {
    pub(crate) pool: Arc<DbPool>,
    pub(crate) clock: SharedClock,
    pub(crate) userdata: UserData,
    pub(crate) cfg: GatewayConfig,
    pub(crate) grants: Arc<GrantRegistry>,
    /// 보강자 ↔ 대상 구성 레지스트리 — 런타임이 채우고, 구성 기록(touch)·TMDB 대상 목록·보강 디스패처가 읽는다
    pub(crate) enrich: Arc<EnrichTargets>,
    pub(crate) meters: Meters,
    pub(crate) settings: Arc<PluginSettingsStore>,
    /// TMDB 메타 서비스 — 없으면(시험·구성 안 됨) `meta.*` 는 `unavailable`
    pub(crate) meta: OnceLock<Arc<TmdbService>>,
    limiter: LogLimiter,
    sink: Arc<dyn LogSink>,
}

impl Gateway {
    pub fn new(pool: Arc<DbPool>, clock: SharedClock, cfg: GatewayConfig) -> Self {
        let userdata = UserData::new(Arc::clone(&pool), Arc::clone(&clock));
        let limiter = LogLimiter::new(cfg.log_per_sec, cfg.log_burst);
        let settings = Arc::new(PluginSettingsStore::new(PluginDataLayout::new(
            cfg.plugin_data_root.clone(),
        )));
        Self {
            pool,
            clock,
            userdata,
            cfg,
            grants: Arc::new(GrantRegistry::default()),
            enrich: Arc::new(EnrichTargets::default()),
            meters: Meters::default(),
            settings,
            meta: OnceLock::new(),
            limiter,
            sink: Arc::new(TracingSink),
        }
    }

    /// 로그 출력 대상을 바꾼다 (시험·진단)
    #[must_use]
    pub fn with_log_sink(mut self, sink: Arc<dyn LogSink>) -> Self {
        self.sink = sink;
        self
    }

    /// TMDB 메타 서비스를 연결한다 (`meta.search`·`meta.details` 가 캐시 읽기·미스 기록에 쓴다)
    #[must_use]
    pub fn with_meta(self, svc: Arc<TmdbService>) -> Self {
        let _ = self.meta.set(svc);
        self
    }

    /// [`with_meta`](Self::with_meta) 의 `&self` 판 — 런타임이 게이트웨이를 만든 뒤(`Arc<Gateway>`)에 연결한다. 처음 한 번만 받아들이고, 이미 연결돼 있으면 `false`
    pub fn set_meta(&self, svc: Arc<TmdbService>) -> bool {
        self.meta.set(svc).is_ok()
    }

    /// TMDB 동의 캐시를 DB 에서 다시 읽는다 — 호스트 단계(`split_enrichment`)가 DB 의 동의 행을 직접 옮긴 뒤 부른다
    /// (게이트는 부팅 때 한 번만 읽는다). 서비스가 연결돼 있지 않으면 `false`, 읽기에 실패하면 경고만 남기고 `false`
    pub fn reload_meta_consent(&self) -> bool {
        let Some(svc) = self.meta.get() else {
            return false;
        };
        match svc.gate().load(&self.pool) {
            Ok(_) => true,
            Err(e) => {
                tracing::warn!(error = %e, "cannot reload tmdb consent; it applies after the next start");
                false
            }
        }
    }

    /// 권한 레지스트리 핸들 — TMDB 서비스의 게이트 판정(활성 ∧ `meta.tmdb` 허용)이 같은 레지스트리를 읽게 한다 (`with_meta` 전에 얻는다)
    pub fn grants_handle(&self) -> Arc<GrantRegistry> {
        Arc::clone(&self.grants)
    }

    /// 보강 대상 레지스트리 핸들 — 런타임이 `replace` 로 채우고, `MetaTargets` 로 TMDB 서비스에 주입한다
    pub fn enrich_targets(&self) -> Arc<EnrichTargets> {
        Arc::clone(&self.enrich)
    }

    pub fn grants(&self) -> &GrantRegistry {
        &self.grants
    }

    /// 플러그인 설정 저장소 — `settings.get`·상태 조회·설정 파일 생성·비밀 접근자
    pub fn settings(&self) -> &Arc<PluginSettingsStore> {
        &self.settings
    }

    /// 플러그인 제거 뒤 KV 계량기를 비운다 (재설치 시 낡은 사용량이 남지 않게 — 다음 `kv.set` 이 DB 합계로 다시 센다)
    pub fn forget_plugin(&self, plugin: &str) {
        self.meters.forget(plugin);
    }

    /// 시험 전용(`test-util` feature) — 계량기가 초기화됐으면 현재 사용량(바이트)
    #[cfg(any(test, feature = "test-util"))]
    #[doc(hidden)]
    pub fn kv_meter_used(&self, plugin: &str) -> Option<u64> {
        let m = self.meters.of(plugin);
        m.ready().then(|| m.used())
    }

    pub(crate) fn read_deadline(&self, cx: &CallCx<'_>) -> Instant {
        (Instant::now() + self.cfg.read_wait).min(cx.scope.deadline)
    }

    pub(crate) fn write_deadline(&self, cx: &CallCx<'_>) -> Instant {
        (Instant::now() + self.cfg.write_wait).min(cx.scope.deadline)
    }

    /// 호출 범위 안의 자산인가 — DB 접근 전에 한다. 범위 밖과 없는 자산은 같은 `not_found`
    pub(crate) fn in_scope(cx: &CallCx<'_>, asset_id: i64) -> Result<(), GwError> {
        if cx.scope.contains(asset_id) {
            Ok(())
        } else {
            Err(GwError::NotFound(NOT_FOUND_ASSET))
        }
    }

    fn dispatch(&self, cx: &CallCx<'_>, method: &str, params: Value) -> Result<Value, GwError> {
        // 권한 표 이전 분기 — 권한은 필요 없고 활성 플러그인만 허용한다
        if method == "settings.get" {
            return self.settings_get(cx, params);
        }
        if method == "meta.status" {
            return self.meta_status(cx, &params);
        }
        let perm = match method {
            "asset.get" => Permission::AssetReadMetadata,
            "asset.getDerived" => Permission::AssetReadDerived,
            "asset.siblings" => Permission::AssetReadLocation,
            "kv.get" | "kv.list" => Permission::KvRead,
            "kv.set" | "kv.delete" => Permission::KvWrite,
            "tag.add" => Permission::TagWrite,
            "meta.search" | "meta.details" => Permission::MetaTmdb,
            _ => return Err(GwError::UnknownMethod),
        };
        if !self.grants.allows(cx.plugin.as_str(), perm) {
            return Err(GwError::PermissionDenied(perm));
        }
        match method {
            "asset.get" => self.asset_get(cx, params),
            "asset.getDerived" => self.asset_get_derived(cx, params),
            "asset.siblings" => self.asset_siblings(cx, params),
            "kv.get" => self.kv_get(cx, params),
            "kv.list" => self.kv_list(cx, params),
            "kv.set" => self.kv_set(cx, params),
            "kv.delete" => self.kv_delete(cx, params),
            "meta.search" => self.meta_search(cx, params),
            "meta.details" => self.meta_details(cx, params),
            _ => self.tag_add(cx, params),
        }
    }
}

impl HostApi for Gateway {
    fn call(&self, cx: &CallCx<'_>, method: &str, params: Value) -> Result<Value, HostError> {
        self.dispatch(cx, method, params)
            .map_err(|e| e.into_host(cx.plugin.as_str(), method))
    }

    fn log(&self, cx: &CallCx<'_>, level: LogLevel, message: &str) {
        let level = match level {
            LogLevel::Debug if !self.cfg.debug_logging => return,
            LogLevel::Error => LogLevel::Warn, // 레벨 상한 warn
            other => other,
        };
        let id = cx.plugin.as_str();
        match self.limiter.admit(id, Instant::now()) {
            Admit::Drop => return,
            Admit::Pass(Some(n)) => {
                self.sink
                    .emit(id, LogLevel::Warn, &format!("{n} messages dropped"))
            }
            Admit::Pass(None) => {}
        }
        self.sink.emit(id, level, &sanitize(message));
    }
}
