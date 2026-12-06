//! 화면에 내보내는 TMDB 값 — 노드 연결 메타·상세·상태 집계 (명세 §8.2·§8.3·§17.3). 계산은 `service_view.rs`.
//!
//! `NodeMeta`·`NodeDetail` 은 IPC 응답 모양(camelCase)으로 직렬화된다. 응답에는 키·URL·쿼리·경로가 없다 —
//! 포스터는 `plugin_images` 의 `image_id` 만 싣는다(화면이 `mamplugin` URL 을 만든다).

use serde::Serialize;

use super::gate::KeyState;

/// 연결 상태 — `none` = 연결 행 없음(아직 판단 없음)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MetaState {
    Linked,
    Review,
    Unlinked,
    None,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeMeta {
    pub node_id: i64,
    pub state: MetaState,
    /// `auto` | `user`
    pub origin: Option<&'static str>,
    /// `tv` | `movie`
    pub media_type: Option<&'static str>,
    pub tmdb_id: Option<i64>,
    pub title: Option<String>,
    pub original_title: Option<String>,
    pub year: Option<i32>,
    /// linked 이고 포스터 이미지 행이 있을 때만
    pub poster_image_id: Option<String>,
    /// 상세·포스터를 받는 중이거나 대기 (실패한 요청은 대기가 아니다)
    pub pending: bool,
    /// 2단 노드이고 유효 연결이 `linked tv` 일 때만
    pub season: Option<i64>,
}

impl NodeMeta {
    pub fn none(node_id: i64) -> Self {
        Self {
            node_id,
            state: MetaState::None,
            origin: None,
            media_type: None,
            tmdb_id: None,
            title: None,
            original_title: None,
            year: None,
            poster_image_id: None,
            pending: false,
            season: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SeasonInfo {
    pub season: i64,
    pub name: String,
    pub episode_count: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EpisodeInfo {
    pub episode: i64,
    pub name: String,
    pub air_date: Option<String>,
    /// 이 노드 소속 자산 중 이 회차 번호가 있는가
    pub local: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeDetail {
    #[serde(flatten)]
    pub meta: NodeMeta,
    pub overview: Option<String>,
    pub genres: Vec<String>,
    pub rating: Option<f64>,
    pub vote_count: Option<i64>,
    /// ≤ 10
    pub cast: Vec<String>,
    pub seasons: Vec<SeasonInfo>,
    /// 2단 노드 또는 시즌 1개짜리 작품 (≤ 400), 시즌 캐시가 없으면 `None`
    pub episodes: Option<Vec<EpisodeInfo>>,
    pub stale: bool,
}

/// 상태 집계 입력 — 워커·작업 대기열 쪽 값(서비스가 모른다)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StatusEnv {
    pub offline: bool,
    pub paused: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Network {
    Ok,
    Offline,
    RateLimited,
    Paused,
}

/// 상태 집계 — `linked/review/unlinked` 는 1단 노드의 연결 행 기준(그룹 표시 여부 미반영),
/// 나머지는 `tmdb_requests` 의 kind `search` 요청 수. `deferred` 에는 `out_of_scope` 가 들어 있지 않다
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StatusCounts {
    pub linked: i64,
    pub review: i64,
    pub unlinked: i64,
    pub queued: i64,
    pub deferred: i64,
    pub out_of_scope: i64,
    pub failed: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CacheStatus {
    pub entries: i64,
    pub images: i64,
    pub image_bytes: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    pub consent_at: Option<i64>,
    pub key: KeyState,
    pub network: Network,
    pub rate_limited_until: Option<i64>,
    pub counts: StatusCounts,
    pub budget_exceeded: bool,
    pub cache: CacheStatus,
}
