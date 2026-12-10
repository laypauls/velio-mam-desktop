//! 보강 플러그인(E)이 노드의 연결을 만든 뒤 넣는 상세·시즌 요청 — 레거시 `record_ref` 경로(`apply_refs`)와 같은 규칙을
//! 노드 소유자(구성 플러그인)와 메타 소유자(E)가 다른 경우로 일반화한 것이다 (명세 §3.6 마지막 단계).
//!
//! 요청은 **메타 소유자 E** 의 `tmdb_requests` 에 `deferred(settle)` 로 들어가고, 요청의 `NodeRef.g` 가 노드 소유자를 가리킨다
//! (같은 플러그인이면 `g` 없음). 전송 여부는 승격 패스의 게이트(E)·그룹 판정(`node_eligible(g, p, k)`)이 정한다 — 여기서는 판정하지 않는다.

use mam_db::tmdb::MediaType;
use mam_db::tmdb::refs::season_refs_of_parent;
use mam_db::tmdb::requests::ReqState;
use rusqlite::Connection;

use super::reqspec::{self, NodeRef, SETTLE_MS};
use super::{query, store};

/// 한 노드에서 시즌 요청을 만들 2단 노드 수 상한
pub const MAX_SEASON_NODES: usize = 200;

/// 연결 하나에 딸린 요청의 입력
#[derive(Debug, Clone)]
pub struct NodeLinkRequests<'a> {
    /// 메타 소유자 — 요청·캐시의 주인
    pub meta_plugin_id: &'a str,
    pub meta_plugin_ref: i64,
    /// 노드 소유자 — 연결·시즌 번호의 주인 (`NodeRef.g`)
    pub node_plugin_id: &'a str,
    pub node_plugin_ref: i64,
    pub provider: &'a str,
    pub provider_ref: i64,
    /// 1단 노드 key
    pub key: &'a str,
    /// `linked` 연결의 대상 (review·unlinked 는 요청을 만들지 않으므로 호출자가 부르지 않는다)
    pub target: (MediaType, i64),
    /// 시즌 요청을 만들 것인가 (작업의 `seasons` — 0 이면 시즌 조회를 하지 않는다. 영화는 항상 없다)
    pub seasons: bool,
    pub lang: &'static str,
    pub now: i64,
}

/// 새로 들어간 요청 행 수
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct NodeLinkReport {
    pub detail: usize,
    pub season: usize,
}

/// 상세 요청(캐시에 없을 때)과 시즌 요청(`tv` 이고 `seasons` 일 때, 캐시에 없는 시즌마다)을 E 의 요청으로 넣는다. 같은 키가 이미 있으면 무시한다.
/// 호출자의 트랜잭션 안에서 부른다 (연결 쓰기와 같은 트랜잭션)
pub fn enqueue_link_requests(
    tx: &Connection,
    r: &NodeLinkRequests<'_>,
) -> rusqlite::Result<NodeLinkReport> {
    let (media, id) = r.target;
    let node = NodeRef::of_owner(r.provider, r.key, r.node_plugin_id, r.meta_plugin_id);
    let settle = r.now + SETTLE_MS;
    let mut report = NodeLinkReport::default();
    if store::read(
        tx,
        r.meta_plugin_ref,
        &query::detail_key(media, id, r.lang),
        r.now,
    )?
    .is_none()
        && let Some(spec) = reqspec::detail(media, id, r.lang, Some(&node), false)
    {
        report.detail = spec.insert(tx, r.meta_plugin_ref, ReqState::Deferred, settle, r.now)?;
    }
    if media == MediaType::Tv && r.seasons {
        for n in season_refs_of_parent(
            tx,
            r.node_plugin_ref,
            r.provider_ref,
            r.key,
            MAX_SEASON_NODES,
        )? {
            if store::read(
                tx,
                r.meta_plugin_ref,
                &query::season_key(id, n, r.lang),
                r.now,
            )?
            .is_none()
                && let Some(spec) = reqspec::season(id, n, r.lang, Some(&node), false)
            {
                report.season +=
                    spec.insert(tx, r.meta_plugin_ref, ReqState::Deferred, settle, r.now)?;
            }
        }
    }
    Ok(report)
}
