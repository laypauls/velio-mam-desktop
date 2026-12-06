//! TMDB IPC 응답·인자 DTO (명세 §8.2·§17.3) — camelCase, 시각은 UTC Unix ms. 정본 TS: `src/lib/ipc-contract-tmdb.ts`,
//! 공유 픽스처 `plugin_ipc_fixture.json`(`tmdb*` 키). **키·URL·쿼리·경로는 어느 필드에도 실리지 않는다** — 포스터는 이미지 id 만이다.
//!
//! 노드 메타·상세(`NodeMeta`·`NodeDetail`)는 mam-core 가 이 모양으로 직렬화한다.

use mam_core::tmdb::trim::Candidate;
use mam_core::tmdb::{KeyState, Network, Status};
use serde::{Deserialize, Serialize};

pub use mam_core::tmdb::{NodeDetail, NodeMeta};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TmdbConsentInfo {
    pub given: bool,
    pub at: Option<i64>,
}

/// `none` 은 없다 — 연결 행이 없는 노드는 세지 않는다. `deferred` 에는 `out_of_scope`(그룹 밖 보류)가 들어 있지 않다
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TmdbCounts {
    pub linked: i64,
    pub review: i64,
    pub unlinked: i64,
    pub queued: i64,
    pub deferred: i64,
    pub out_of_scope: i64,
    pub failed: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TmdbCacheInfo {
    pub entries: i64,
    pub images: i64,
    pub image_bytes: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TmdbStatus {
    pub consent: TmdbConsentInfo,
    /// `set` | `empty` | `invalidFormat` | `rejected`
    pub key: &'static str,
    /// `ok` | `offline` | `rateLimited` | `paused`
    pub network: &'static str,
    pub rate_limited_until: Option<i64>,
    pub counts: TmdbCounts,
    pub budget_exceeded: bool,
    pub cache: TmdbCacheInfo,
}

impl From<Status> for TmdbStatus {
    fn from(s: Status) -> Self {
        Self {
            consent: TmdbConsentInfo {
                given: s.consent_at.is_some(),
                at: s.consent_at,
            },
            key: match s.key {
                KeyState::Set => "set",
                KeyState::Empty => "empty",
                KeyState::InvalidFormat => "invalidFormat",
                KeyState::Rejected => "rejected",
            },
            network: match s.network {
                Network::Ok => "ok",
                Network::Offline => "offline",
                Network::RateLimited => "rateLimited",
                Network::Paused => "paused",
            },
            rate_limited_until: s.rate_limited_until,
            counts: TmdbCounts {
                linked: s.counts.linked,
                review: s.counts.review,
                unlinked: s.counts.unlinked,
                queued: s.counts.queued,
                deferred: s.counts.deferred,
                out_of_scope: s.counts.out_of_scope,
                failed: s.counts.failed,
            },
            budget_exceeded: s.budget_exceeded,
            cache: TmdbCacheInfo {
                entries: s.cache.entries,
                images: s.cache.images,
                image_bytes: s.cache.image_bytes,
            },
        }
    }
}

/// 키 확인 결과 — `ok` | `rejected` | `missing` | `invalidFormat` | `offline` | `unavailable`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct TmdbKeyCheck {
    pub result: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TmdbSearchItem {
    pub tmdb_id: i64,
    /// `tv` | `movie`
    pub media_type: &'static str,
    pub title: String,
    pub original_title: String,
    pub year: Option<i32>,
    pub origin_country: Vec<String>,
}

/// 최대 20건
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TmdbSearchResult {
    pub items: Vec<TmdbSearchItem>,
}

impl From<Vec<Candidate>> for TmdbSearchResult {
    fn from(found: Vec<Candidate>) -> Self {
        Self {
            items: found
                .into_iter()
                .take(20)
                .map(|c| TmdbSearchItem {
                    tmdb_id: c.id,
                    media_type: c.media_type.as_str(),
                    title: c.title,
                    original_title: c.original_title,
                    year: c.year,
                    origin_country: c.origin_country,
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TmdbClearResult {
    pub deleted_entries: usize,
    pub deleted_images: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct TmdbRetryResult {
    pub requeued: usize,
}

/// `tmdb_set_link` 의 `target` — `media_type` 은 `tv`·`movie` 문자열(검증은 command 본문)
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TmdbLinkTarget {
    pub media_type: String,
    pub tmdb_id: i64,
}
