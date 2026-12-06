//! `tmdb_links` — 1단 노드 ↔ TMDB 작품 (원천 데이터). `key_path` 로 붙인다(노드 행은 비면 지워지므로 `node_id` FK 없음).
//! `origin='user'` 는 사용자 고정 — 자동 갱신(`link_upsert_auto`·`link_clear_auto`)이 덮지도 지우지도 않는다.

use rusqlite::{Connection, OptionalExtension, params};

use super::{MediaType, bad, enum_col, str_enum};

str_enum!(
    /// 연결 기원 — `user` = 사용자 고정
    LinkOrigin { Auto = "auto", User = "user" }
);
str_enum!(
    /// 연결 상태 — `unlinked` + `tmdb_id` NULL = "연결 없음"
    LinkState { Linked = "linked", Review = "review", Unlinked = "unlinked" }
);

pub const GET_SQL: &str = "SELECT origin, state, media_type, tmdb_id, updated_at FROM tmdb_links
       WHERE plugin_ref = ?1 AND provider_ref = ?2 AND key_path = ?3";
/// 값이 같으면 다시 쓰지 않는다 (회차 16개가 같은 값을 써도 실제 쓰기는 1회)
pub const UPSERT_AUTO_SQL: &str = "INSERT INTO tmdb_links
       (plugin_ref, provider_ref, key_path, origin, state, media_type, tmdb_id, updated_at)
       VALUES (?1, ?2, ?3, 'auto', ?4, ?5, ?6, ?7)
     ON CONFLICT (plugin_ref, provider_ref, key_path) DO UPDATE SET
       state = excluded.state, media_type = excluded.media_type, tmdb_id = excluded.tmdb_id, updated_at = excluded.updated_at
       WHERE tmdb_links.origin = 'auto'
         AND (tmdb_links.state, tmdb_links.media_type, tmdb_links.tmdb_id) IS NOT (excluded.state, excluded.media_type, excluded.tmdb_id)";
/// 사용자 고정 — 자동 연결·이전 고정을 모두 덮는다
pub const SET_USER_SQL: &str = "INSERT INTO tmdb_links
       (plugin_ref, provider_ref, key_path, origin, state, media_type, tmdb_id, updated_at)
       VALUES (?1, ?2, ?3, 'user', ?4, ?5, ?6, ?7)
     ON CONFLICT (plugin_ref, provider_ref, key_path) DO UPDATE SET
       origin = 'user', state = excluded.state, media_type = excluded.media_type, tmdb_id = excluded.tmdb_id, updated_at = excluded.updated_at";
pub const CLEAR_AUTO_SQL: &str = "DELETE FROM tmdb_links
       WHERE plugin_ref = ?1 AND provider_ref = ?2 AND key_path = ?3 AND origin = 'auto'";
pub const RESET_USER_SQL: &str = "DELETE FROM tmdb_links
       WHERE plugin_ref = ?1 AND provider_ref = ?2 AND key_path = ?3 AND origin = 'user'";
/// 노드 목록(`?1` = node_id JSON 배열)의 연결 — 연결 행이 없으면 `origin` 등이 NULL (LEFT JOIN)
pub const NODE_LINKS_SQL: &str = "SELECT n.node_id, l.origin, l.state, l.media_type, l.tmdb_id
       FROM plugin_struct_nodes n
       LEFT JOIN tmdb_links l ON l.plugin_ref = n.plugin_ref AND l.provider_ref = n.provider_ref AND l.key_path = n.key_path
       WHERE n.node_id IN (SELECT value FROM json_each(?1))";
/// 구성의 1단 노드 전부와 연결 (상태 집계) — 깊이 거름은 행마다 한다
pub const DEPTH1_LINKS_SQL: &str = "SELECT n.node_id, n.key_path, l.origin, l.state, l.media_type, l.tmdb_id
       FROM plugin_struct_nodes n
       LEFT JOIN tmdb_links l ON l.plugin_ref = n.plugin_ref AND l.provider_ref = n.provider_ref AND l.key_path = n.key_path
       WHERE n.plugin_ref = ?1 AND n.provider_ref = ?2 AND n.depth = 1";
/// linked 연결 한 페이지 (보수 패스) — `(provider_ref, key_path)` 커서, PK 접두 범위
pub const LINKED_PAGE_SQL: &str =
    "SELECT provider_ref, key_path, media_type, tmdb_id FROM tmdb_links
       WHERE plugin_ref = ?1 AND (provider_ref, key_path) > (?2, ?3) AND state = 'linked'
       ORDER BY provider_ref, key_path LIMIT ?4";

/// 연결 한 행
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkRow {
    pub origin: LinkOrigin,
    pub state: LinkState,
    pub target: Option<(MediaType, i64)>,
    pub updated_at: i64,
}

/// 노드 하나의 연결 (`None` = 행 없음, 아직 판단 없음)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodeLink {
    pub node_id: i64,
    pub origin: Option<LinkOrigin>,
    pub state: Option<LinkState>,
    pub target: Option<(MediaType, i64)>,
}

/// 1단 노드 + 연결 (집계용)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Depth1Link {
    pub key_path: String,
    pub link: NodeLink,
}

/// linked 연결의 대상 (보수 패스)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedTarget {
    pub provider_ref: i64,
    pub key_path: String,
    pub media_type: MediaType,
    pub tmdb_id: i64,
}

fn target_of(
    media_type: Option<String>,
    tmdb_id: Option<i64>,
    col: usize,
) -> rusqlite::Result<Option<(MediaType, i64)>> {
    match (media_type, tmdb_id) {
        (Some(m), Some(id)) => Ok(Some((MediaType::parse(&m).ok_or_else(|| bad(col, m))?, id))),
        _ => Ok(None),
    }
}

fn req_enum<T>(s: String, col: usize, parse: fn(&str) -> Option<T>) -> rusqlite::Result<T> {
    parse(&s).ok_or_else(|| bad(col, s))
}

/// `NODE_LINKS_SQL`·`DEPTH1_LINKS_SQL` 의 연결 열 (`base` = origin 열 위치)
fn node_link(r: &rusqlite::Row<'_>, node_id: i64, base: usize) -> rusqlite::Result<NodeLink> {
    Ok(NodeLink {
        node_id,
        origin: enum_col(r.get(base)?, base, LinkOrigin::parse)?,
        state: enum_col(r.get(base + 1)?, base + 1, LinkState::parse)?,
        target: target_of(r.get(base + 2)?, r.get(base + 3)?, base + 2)?,
    })
}

pub fn link_get(
    conn: &Connection,
    plugin_ref: i64,
    provider_ref: i64,
    key_path: &str,
) -> rusqlite::Result<Option<LinkRow>> {
    conn.prepare_cached(GET_SQL)?
        .query_row(params![plugin_ref, provider_ref, key_path], |r| {
            Ok(LinkRow {
                origin: req_enum(r.get(0)?, 0, LinkOrigin::parse)?,
                state: req_enum(r.get(1)?, 1, LinkState::parse)?,
                target: target_of(r.get(2)?, r.get(3)?, 2)?,
                updated_at: r.get(4)?,
            })
        })
        .optional()
}

fn write(
    conn: &Connection,
    sql: &str,
    ids: (i64, i64, &str),
    state: LinkState,
    target: Option<(MediaType, i64)>,
    now: i64,
) -> rusqlite::Result<usize> {
    conn.prepare_cached(sql)?.execute(params![
        ids.0,
        ids.1,
        ids.2,
        state.as_str(),
        target.map(|t| t.0.as_str()),
        target.map(|t| t.1),
        now
    ])
}

/// 자동 연결을 쓴다. 사용자 고정 행은 덮지 않고, 값이 같으면 다시 쓰지 않는다 — **바뀐 행 수**(0 또는 1)를 돌려준다.
/// `state=unlinked` ⇔ `target=None` (어긋나면 CHECK 오류)
pub fn link_upsert_auto(
    conn: &Connection,
    plugin_ref: i64,
    provider_ref: i64,
    key_path: &str,
    state: LinkState,
    target: Option<(MediaType, i64)>,
    now: i64,
) -> rusqlite::Result<usize> {
    write(
        conn,
        UPSERT_AUTO_SQL,
        (plugin_ref, provider_ref, key_path),
        state,
        target,
        now,
    )
}

/// 사용자 고정 연결을 쓴다 (`target=None` = 사용자가 "연결 없음" 으로 고정). `state` 는 `Linked`/`Unlinked` 만 의미가 있다
/// (`Review` 는 CHECK 가 거부한다).
pub fn link_set_user(
    conn: &Connection,
    plugin_ref: i64,
    provider_ref: i64,
    key_path: &str,
    target: Option<(MediaType, i64)>,
    now: i64,
) -> rusqlite::Result<usize> {
    let state = if target.is_some() {
        LinkState::Linked
    } else {
        LinkState::Unlinked
    };
    write(
        conn,
        SET_USER_SQL,
        (plugin_ref, provider_ref, key_path),
        state,
        target,
        now,
    )
}

/// 자동 연결만 지운다 (`ref: null` — 사용자 고정은 그대로). 지운 행 수
pub fn link_clear_auto(
    conn: &Connection,
    plugin_ref: i64,
    provider_ref: i64,
    key_path: &str,
) -> rusqlite::Result<usize> {
    conn.prepare_cached(CLEAR_AUTO_SQL)?
        .execute(params![plugin_ref, provider_ref, key_path])
}

/// 사용자 고정을 푼다 (다음 재처리가 자동 연결을 다시 만든다). 지운 행 수 — 자동 행은 건드리지 않는다
pub fn link_reset_user(
    conn: &Connection,
    plugin_ref: i64,
    provider_ref: i64,
    key_path: &str,
) -> rusqlite::Result<usize> {
    conn.prepare_cached(RESET_USER_SQL)?
        .execute(params![plugin_ref, provider_ref, key_path])
}

/// 노드 id 목록의 연결 (행 없는 노드는 `origin`·`state`·`target` 모두 `None`). 존재하지 않는 node_id 는 결과에 없다
pub fn node_links_for(conn: &Connection, node_ids: &[i64]) -> rusqlite::Result<Vec<NodeLink>> {
    let json = serde_json::to_string(node_ids).expect("ints serialize");
    let mut stmt = conn.prepare_cached(NODE_LINKS_SQL)?;
    stmt.query_map([json], |r| node_link(r, r.get(0)?, 1))?
        .collect()
}

/// 구성의 1단 노드와 연결 전부 (집계용 — 상태별 개수는 호출자가 센다)
pub fn depth1_links(
    conn: &Connection,
    plugin_ref: i64,
    provider_ref: i64,
) -> rusqlite::Result<Vec<Depth1Link>> {
    let mut stmt = conn.prepare_cached(DEPTH1_LINKS_SQL)?;
    stmt.query_map(params![plugin_ref, provider_ref], |r| {
        Ok(Depth1Link {
            key_path: r.get(1)?,
            link: node_link(r, r.get(0)?, 2)?,
        })
    })?
    .collect()
}

/// linked 연결 한 페이지 — `after` = 직전 페이지 마지막 `(provider_ref, key_path)` (처음은 `None`)
pub fn linked_page(
    conn: &Connection,
    plugin_ref: i64,
    after: Option<(i64, &str)>,
    limit: usize,
) -> rusqlite::Result<Vec<LinkedTarget>> {
    let (p, k) = after.unwrap_or((0, ""));
    let mut stmt = conn.prepare_cached(LINKED_PAGE_SQL)?;
    stmt.query_map(params![plugin_ref, p, k, super::to_limit(limit)], |r| {
        let m: String = r.get(2)?;
        Ok(LinkedTarget {
            provider_ref: r.get(0)?,
            key_path: r.get(1)?,
            media_type: MediaType::parse(&m).ok_or_else(|| bad(2, m))?,
            tmdb_id: r.get(3)?,
        })
    })?
    .collect()
}
