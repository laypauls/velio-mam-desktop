//! TMDB 메타 코어 (Phase B) — 클라이언트·게이트·미스 버퍼·워커·이미지 원천 (명세 `architect-tmdb-gateway-spec` §5·§7·§17).
//!
//! 규칙: **동의·키가 없으면 TMDB 로 요청이 나가지 않는다**(`gate`). 모든 요청은 `TmdbHttp` 주입 trait 을 거치고
//! (시험은 스텁), 전송 범위는 그룹 표시 판정(`scope`)이 정한다. 응답 캐시·요청·이미지는 파생 데이터이며
//! 이 모듈은 AI·검색 색인 경로에서 쓰지 않는다(TMDB 약관). 키·토큰은 로그·오류·`Debug` 에 남기지 않는다.

pub mod auth;
pub mod client;
pub mod dto;
pub mod error;
pub mod gate;
pub mod http;
pub mod image_source;
pub mod language;
pub mod limiter;
pub mod miss;
pub mod query;
pub mod reqspec;
pub mod scope;
pub mod service;
pub mod service_edit;
pub mod service_view;
pub mod node_link;
pub mod store;
pub mod targets;
pub mod trim;
pub mod view;
pub mod worker;

use std::sync::Arc;

use mam_db::DbPool;

use crate::SharedClock;
use crate::plugin_files::images::PluginImageStore;

pub use auth::{ApiKey, Auth, KeyFormat};
pub use client::TmdbClient;
pub use error::{ConfigKind, TmdbError, UnavailableKind};
pub use gate::{GateBlock, GateState, KeyState, TmdbGate, TmdbKeySource};
pub use http::{TmdbHttp, TmdbRequest, TmdbResponse, TransportError};
pub use image_source::TmdbImageSource;
pub use limiter::Limiter;
pub use miss::{MissBuffer, MissOutcome};
pub use scope::{DbGroupScope, GroupScopeProbe, StructParamsSource};
pub use service::{CacheRead, ServiceError, TmdbService};
pub use service_edit::{ClearReport, ConsentChange, META_TMDB};
pub use targets::{MetaTargets, ResolvedTarget, SelfTargets, TargetTree};
pub use view::{
    CacheStatus, EpisodeInfo, MetaState, Network, NodeDetail, NodeMeta, SeasonInfo, Status,
    StatusCounts, StatusEnv,
};
pub use worker::{
    AssetRequeue, DbNodeRequeue, NoNodeRequeue, NodeRequeue, RequeueError, TmdbWorker,
    TmdbWorkerDeps, WorkerCore, WorkerTuning,
};

/// 설치됨·활성·`meta.tmdb` 허용 판정 (주입 — 게이트웨이의 권한 레지스트리가 제품 구현)
pub type GrantsFn = Arc<dyn Fn(&str) -> bool + Send + Sync>;

/// 서비스(IPC·게이트웨이)와 워커가 함께 쓰는 것 — 같은 게이트·미스 버퍼·속도 제한을 공유한다
#[derive(Clone)]
pub struct TmdbShared {
    pub pool: Arc<DbPool>,
    pub clock: SharedClock,
    pub http: Arc<dyn TmdbHttp>,
    pub images: Arc<PluginImageStore>,
    pub gate: Arc<TmdbGate>,
    pub miss: Arc<MissBuffer>,
    pub limiter: Arc<Limiter>,
    pub grants: GrantsFn,
    /// 앱 언어 설정값 (`ko`·`en` …) — `language::from_app` 이 TMDB 언어로 바꾼다
    pub app_language: Arc<dyn Fn() -> String + Send + Sync>,
}
