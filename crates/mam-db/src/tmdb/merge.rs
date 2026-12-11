//! 은퇴한 플러그인의 TMDB 연결 이관 (스키마 변경 없음) — `tmdb_links` 를 (from, provider) → (to, provider) 로 **복사**한다.
//!
//! 규칙: 원본 행은 지우지 않는다(구 앱 롤백 대비). 충돌(같은 `key_path`)은 사용자 고정(`origin='user'`)이 자동(`auto`)보다 우선 —
//! 도착 쪽 자동 행만 사용자 행으로 바뀌고, 그 밖의 충돌은 도착 쪽을 그대로 둔다. 캐시·요청·대기·시즌/회차 번호·이미지는 복사하지
//! 않는다(파생 데이터 — 재처리·재조회로 다시 만든다). 정수 키는 이 함수 안에서만 쓰고 어디에도 남기지 않는다.
//! 표지 행(`plugin_merged:<from>`)은 같은 트랜잭션에 쓴다 — 호출자가 트랜잭션을 연다.

use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

use crate::plugin_registry::{ensure, ensure_provider, lookup, lookup_provider};
use crate::plugin_settings::{MERGED, PutError, get, put};

/// `plugin_merged:<from>` 의 값 — 이관 결과
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeMarker {
    /// 도착 플러그인 id
    pub into: String,
    /// 이관 시각 (ms)
    pub at: i64,
    /// 이관 뒤 도착 쪽에 있는 "연결됨(`linked`)" 행 수 (원본 키 기준) — 안내문의 건수
    pub links: i64,
    /// 설정 파일 값을 복사했는가 (파일 단계 결과 — 이관 직후에는 `false`, 성공하면 `true`)
    pub settings: bool,
}

/// 이관 한 번의 결과
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkMerge {
    /// 원본 플러그인·provider 가 레지스트리에 있었는가 (없으면 표지만 썼다)
    pub source_present: bool,
    /// 새로 쓰거나 사용자 행으로 바꾼 행 수
    pub copied: usize,
    pub marker: MergeMarker,
}

const COPY_SQL: &str = "INSERT INTO tmdb_links
        (plugin_ref, provider_ref, key_path, origin, state, media_type, tmdb_id, updated_at)
     SELECT ?1, ?2, key_path, origin, state, media_type, tmdb_id, updated_at
       FROM tmdb_links WHERE plugin_ref = ?3 AND provider_ref = ?4
     ON CONFLICT (plugin_ref, provider_ref, key_path) DO UPDATE SET
        origin = excluded.origin, state = excluded.state, media_type = excluded.media_type,
        tmdb_id = excluded.tmdb_id, updated_at = excluded.updated_at, enrich_plugin_ref = NULL
      WHERE tmdb_links.origin = 'auto' AND excluded.origin = 'user'";

const LINKED_SQL: &str = "SELECT COUNT(*) FROM tmdb_links d
      WHERE d.plugin_ref = ?1 AND d.provider_ref = ?2 AND d.state = 'linked'
        AND EXISTS (SELECT 1 FROM tmdb_links s
                     WHERE s.plugin_ref = ?3 AND s.provider_ref = ?4 AND s.key_path = d.key_path)";

/// 표지 값 — 없거나 값이 깨졌으면 `None` (깨진 표지로 "이관했는가" 를 판정하지 말고 [`is_merged`] 를 쓴다)
pub fn marker(conn: &Connection, from: &str) -> rusqlite::Result<Option<MergeMarker>> {
    Ok(get(conn, MERGED, from)?.and_then(|raw| serde_json::from_str(&raw).ok()))
}

/// 표지 행이 있는가 (값이 깨졌어도 있으면 이관한 것으로 본다 — 멱등 판정용)
pub fn is_merged(conn: &Connection, from: &str) -> rusqlite::Result<bool> {
    Ok(get(conn, MERGED, from)?.is_some())
}

/// 표지의 `settings` 를 갱신한다. 표지가 없거나 깨졌으면 아무것도 하지 않는다
pub fn mark_settings(conn: &Connection, from: &str, settings: bool) -> Result<(), PutError> {
    let Some(mut m) = marker(conn, from)? else {
        return Ok(());
    };
    m.settings = settings;
    write_marker(conn, from, &m)
}

fn write_marker(conn: &Connection, from: &str, m: &MergeMarker) -> Result<(), PutError> {
    let raw = serde_json::to_string(m).unwrap_or_default();
    put(conn, MERGED, from, &raw)
}

/// 연결을 복사하고 표지를 쓴다 — **트랜잭션 안에서** 부른다. 원본 플러그인/provider 가 레지스트리에 없으면(`lookup` — 행을 만들지
/// 않는다) 표지만 쓴다. 도착 쪽은 `ensure`(쓰기 경로)로 발급한다. 이미 표지가 있으면 호출하지 않는다(호출자 판정)
pub fn merge_links(
    conn: &Connection,
    from: &str,
    to: &str,
    provider: &str,
    now: i64,
) -> Result<LinkMerge, PutError> {
    let src = match lookup(conn, from)? {
        Some(p) => lookup_provider(conn, p, provider)?.map(|v| (p, v)),
        None => None,
    };
    let (copied, links) = match src {
        None => (0, 0),
        Some((sp, sv)) => {
            let dp = ensure(conn, to)?;
            let dv = ensure_provider(conn, dp, provider)?;
            let copied = conn.execute(COPY_SQL, params![dp, dv, sp, sv])?;
            let links: i64 = conn.query_row(LINKED_SQL, params![dp, dv, sp, sv], |r| r.get(0))?;
            (copied, links)
        }
    };
    let marker = MergeMarker {
        into: to.to_owned(),
        at: now,
        links,
        settings: false,
    };
    write_marker(conn, from, &marker)?;
    Ok(LinkMerge {
        source_present: src.is_some(),
        copied,
        marker,
    })
}
