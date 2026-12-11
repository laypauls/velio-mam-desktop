//! 요청 행의 형태 — 요청 키·종류·`params` JSON 조립과 해석. 키는 캐시 키(`query`)와 같다(포스터는 `p1:`).
//!
//! `params` 에는 자산 id·경로·파일 이름을 넣지 않는다(전송 범위 §6.4). 출처 구분:
//! 노드 기원 = `n`(구성 provider 이름 + 1단 key_path), 사용자 IPC 기원 = `o:"u"`(판정 없음), 새로 받기 = `o:"r"`(자산 기원과 같이 대기 자산이 판정, 재처리 안 함), 그 밖 = 자산 기원(대기 자산이 판정).

use mam_db::tmdb::MediaType;
use mam_db::tmdb::requests::{DeferReason, NewRequest, ReqKind, ReqState, request_insert};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use super::query;

/// 사용자 IPC(priority 0) — 그룹 판정 없음
pub const PRIO_USER: i64 = 0;
pub const PRIO_SEARCH: i64 = 30;
pub const PRIO_DETAIL: i64 = 40;
pub const PRIO_SEASON: i64 = 45;
pub const PRIO_POSTER: i64 = 50;
/// 보수 패스가 만드는 요청
pub const PRIO_REPAIR: i64 = 60;
/// 새로 받기(stale 갱신)
pub const PRIO_REFRESH: i64 = 90;
/// 새 요청의 정착 지연 — 같은 키의 미스가 모이도록 기다린다
pub const SETTLE_MS: i64 = 20_000;

/// 노드 기원 — 구성 provider 이름과 1단 노드 key_path.
/// `g` = 노드 소유자(구성 플러그인) id — 요청을 가진 플러그인(메타 소유자 = 보강 플러그인)과 다를 때만 쓴다.
/// 없으면(기존 행·레거시) 요청 소유자가 곧 노드 소유자다
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeRef {
    pub p: String,
    pub k: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub g: Option<String>,
}

impl NodeRef {
    /// 요청 소유자 = 노드 소유자 (레거시)
    pub fn owned(provider: &str, key: &str) -> Self {
        Self {
            p: provider.to_owned(),
            k: key.to_owned(),
            g: None,
        }
    }

    /// 노드 소유자 `node_plugin` 의 노드를 메타 소유자 `meta_plugin` 이 요청한다 — 둘이 다를 때만 `g` 를 기록한다
    pub fn of_owner(provider: &str, key: &str, node_plugin: &str, meta_plugin: &str) -> Self {
        Self {
            g: (node_plugin != meta_plugin).then(|| node_plugin.to_owned()),
            ..Self::owned(provider, key)
        }
    }

    /// 그룹 범위 판정에 쓸 노드 소유자 id — `g` 가 없으면 요청 소유자
    pub fn owner_or<'a>(&'a self, request_owner: &'a str) -> &'a str {
        self.g.as_deref().unwrap_or(request_owner)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Params {
    /// 검색어(정규형)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub q: Option<String>,
    /// TMDB 언어
    #[serde(skip_serializing_if = "Option::is_none")]
    pub l: Option<String>,
    /// 작품 종류 `tv`·`movie`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub t: Option<String>,
    /// TMDB id
    #[serde(skip_serializing_if = "Option::is_none")]
    pub i: Option<i64>,
    /// 시즌 번호
    #[serde(skip_serializing_if = "Option::is_none")]
    pub s: Option<i64>,
    /// 포스터 파일명
    #[serde(skip_serializing_if = "Option::is_none")]
    pub f: Option<String>,
    /// 포스터를 기록할 캐시 키
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ck: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub n: Option<NodeRef>,
    /// `"u"` = 사용자 IPC 기원
    #[serde(skip_serializing_if = "Option::is_none")]
    pub o: Option<String>,
}

impl Params {
    pub fn is_user(&self) -> bool {
        self.o.as_deref() == Some("u")
    }

    /// 새로 받기(stale 갱신) — 결과가 와도 대기 자산을 재처리하지 않는다 (이미 캐시 값으로 처리된 자산이다)
    pub fn is_refresh(&self) -> bool {
        self.o.as_deref() == Some("r")
    }

    pub fn media(&self) -> Option<MediaType> {
        self.t.as_deref().and_then(MediaType::parse)
    }

    pub fn json(&self) -> Option<String> {
        let s = serde_json::to_string(self).ok()?;
        (s.len() <= 2000).then_some(s)
    }
}

pub fn parse(params: &str) -> Option<Params> {
    serde_json::from_str(params).ok()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReqSpec {
    pub key: String,
    pub kind: ReqKind,
    pub params: String,
    pub priority: i64,
}

fn origin(node: Option<&NodeRef>, user: bool) -> (Option<NodeRef>, Option<String>) {
    (node.cloned(), user.then(|| "u".to_owned()))
}

/// 검색 요청 (`s1:multi:{lang}:{norm}`) — `norm` 은 [`query::normalize`] 결과
pub fn search(lang: &str, norm: &str) -> Option<ReqSpec> {
    let p = Params {
        q: Some(norm.to_owned()),
        l: Some(lang.to_owned()),
        ..Params::default()
    };
    Some(ReqSpec {
        key: query::search_key(lang, norm),
        kind: ReqKind::Search,
        params: p.json()?,
        priority: PRIO_SEARCH,
    })
}

pub fn detail(
    media: MediaType,
    id: i64,
    lang: &str,
    node: Option<&NodeRef>,
    user: bool,
) -> Option<ReqSpec> {
    let (n, o) = origin(node, user);
    let p = Params {
        l: Some(lang.to_owned()),
        t: Some(media.as_str().to_owned()),
        i: Some(id),
        n,
        o,
        ..Params::default()
    };
    Some(ReqSpec {
        key: query::detail_key(media, id, lang),
        kind: match media {
            MediaType::Tv => ReqKind::Tv,
            MediaType::Movie => ReqKind::Movie,
        },
        params: p.json()?,
        priority: if user { PRIO_USER } else { PRIO_DETAIL },
    })
}

pub fn season(
    tv_id: i64,
    season: i64,
    lang: &str,
    node: Option<&NodeRef>,
    user: bool,
) -> Option<ReqSpec> {
    let (n, o) = origin(node, user);
    let p = Params {
        l: Some(lang.to_owned()),
        i: Some(tv_id),
        s: Some(season),
        n,
        o,
        ..Params::default()
    };
    Some(ReqSpec {
        key: query::season_key(tv_id, season, lang),
        kind: ReqKind::Season,
        params: p.json()?,
        priority: if user { PRIO_USER } else { PRIO_SEASON },
    })
}

/// 포스터 요청 — `file` 은 정규식을 통과한 파일명, `cache_key` 는 `poster_image_id` 를 기록할 상세 캐시 키
pub fn poster(file: &str, cache_key: &str, node: Option<&NodeRef>, user: bool) -> Option<ReqSpec> {
    let (n, o) = origin(node, user);
    let p = Params {
        f: Some(file.to_owned()),
        ck: Some(cache_key.to_owned()),
        n,
        o,
        ..Params::default()
    };
    Some(ReqSpec {
        key: query::poster_key(&super::image_source::poster_ref(file)),
        kind: ReqKind::Poster,
        params: p.json()?,
        priority: if user { PRIO_USER } else { PRIO_POSTER },
    })
}

impl ReqSpec {
    /// 요청 행을 넣는다 (같은 키가 있으면 무시). 새로 들어간 행 수
    pub fn insert(
        &self,
        conn: &Connection,
        plugin_ref: i64,
        state: ReqState,
        next_at: i64,
        now: i64,
    ) -> rusqlite::Result<usize> {
        request_insert(
            conn,
            plugin_ref,
            &NewRequest {
                request_key: &self.key,
                kind: self.kind,
                params: &self.params,
                state,
                reason: (state == ReqState::Deferred).then_some(DeferReason::Settle),
                priority: self.priority,
                next_at,
            },
            now,
        )
    }
}

impl ReqSpec {
    /// 새로 받기(stale 갱신) 요청으로 바꾼다 — `o:"r"`, priority 90. 자산 기원 요청(노드 없음)에만 쓴다
    pub fn refreshed(mut self) -> Self {
        if let Some(mut p) = parse(&self.params) {
            p.o = Some("r".to_owned());
            if let Some(json) = p.json() {
                self.params = json;
            }
        }
        self.priority = PRIO_REFRESH;
        self
    }
}
