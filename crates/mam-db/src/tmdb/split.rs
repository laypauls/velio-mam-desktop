//! 구성 플러그인에서 분리된 보강 플러그인으로의 1회 이관 (스키마 변경 없음, 명세 §5.1 의 DB 트랜잭션 단계).
//!
//! 호출자가 **IMMEDIATE 트랜잭션**을 열고 [`split_data`] 를 부른다. 한 트랜잭션에서 (1) 동의 복사(동봉 출처면 원본 동의·허용 해제)
//! (2) 보강 플러그인 켜기 (3) 자동 연결 채택(`enrich_plugin_ref`) (4) 캐시 복사(`poster_image_id = NULL`, 만료 시각 유지)
//! (5) 원본의 요청·대기자 삭제 (6) 표지 쓰기. 정수 키(`plugin_ref`)는 이 함수 안에서만 쓰고 표지·로그에 남기지 않는다.
//! 사용자 설치본(`from_is_bundled = false`)은 **동의만 복사**한다 — 그 사본은 계속 자기 동의·연결·캐시를 쓴다.

use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

use crate::plugin_registry::{ensure, lookup};
use crate::plugin_settings::{
    ENABLED, GRANTED, INSTALLED, META_CONSENT, PutError, SPLIT_MARKER, delete, get, granted_to_raw,
    parse_enabled, parse_granted, put,
};

/// `Permission::MetaTmdb.as_str()` — mam-db 는 manifest crate 를 의존하지 않아 문자열로 둔다 (`mam-core` 의 같은 상수와 같은 값)
const META_TMDB: &str = "meta.tmdb";

/// `plugin_split:<from>` 의 값
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SplitMarker {
    pub v: i64,
    /// 도착(보강) 플러그인 id
    pub into: String,
    /// 원본에 TMDB 동의가 있어 도착 쪽으로 복사했는가
    pub consent: bool,
    /// 설정 파일 키를 복사했는가 (호출자가 파일 단계 결과를 넘긴다)
    pub settings: bool,
    /// 복사한 캐시 행 수
    pub cache: i64,
    /// 채택한 자동 연결 수
    pub adopted: i64,
    /// 이 이관이 도착 플러그인을 켰는가
    pub enabled: bool,
    pub at: i64,
}

/// 이관 입력 — 표지·권한 판단에 필요한 값. 호출자가 락 안에서 정한다
#[derive(Debug, Clone)]
pub struct SplitPlan<'a> {
    pub from: &'a str,
    pub to: &'a str,
    pub now: i64,
    /// 설정 파일 단계가 끝났는가 (표지의 `settings`)
    pub settings_done: bool,
    /// 원본이 동봉 출처인가 — 아니면 동의 복사만 한다 (§5.2)
    pub from_is_bundled: bool,
    /// 다른 켜진 플러그인이 같은 `(shape, source)` 보강을 이미 맡고 있지 않은가 (켜기 허용 조건 — 호출자가 런타임 상태로 판정)
    pub may_enable: bool,
}

const ADOPT_SQL: &str = "UPDATE tmdb_links SET enrich_plugin_ref = ?1
      WHERE plugin_ref = ?2 AND origin = 'auto' AND enrich_plugin_ref IS NULL";

const COPY_CACHE_SQL: &str = "INSERT OR IGNORE INTO tmdb_cache
        (plugin_ref, cache_key, kind, status, body, poster_image_id, fetched_at, refresh_after, expires_at)
     SELECT ?1, cache_key, kind, status, body, NULL, fetched_at, refresh_after, expires_at
       FROM tmdb_cache WHERE plugin_ref = ?2";

/// 표지 값 — 없거나 깨졌으면 `None`
pub fn marker(conn: &Connection, from: &str) -> rusqlite::Result<Option<SplitMarker>> {
    Ok(get(conn, SPLIT_MARKER, from)?.and_then(|raw| serde_json::from_str(&raw).ok()))
}

/// 표지 행이 있는가 (깨졌어도 있으면 이관한 것으로 본다 — 멱등 판정용)
pub fn is_split(conn: &Connection, from: &str) -> rusqlite::Result<bool> {
    Ok(get(conn, SPLIT_MARKER, from)?.is_some())
}

/// 동의 행의 `at` — 형식이 맞지 않으면 `None`(동의 없음으로 본다. 닫힘 쪽)
fn consent_at(raw: &str) -> Option<i64> {
    let v: serde_json::Value = serde_json::from_str(raw).ok()?;
    (v.get("v")?.as_i64()? == 1 && v.get("source")?.as_str()? == "tmdb")
        .then(|| v.get("at")?.as_i64())
        .flatten()
}

/// 이관을 수행한다. 이미 표지가 있으면 `None` (아무것도 바꾸지 않는다). 트랜잭션 안에서 부른다
pub fn split_data(
    conn: &Connection,
    plan: &SplitPlan<'_>,
) -> Result<Option<SplitMarker>, PutError> {
    let (from, to) = (plan.from, plan.to);
    if is_split(conn, from)? {
        return Ok(None);
    }
    // (1) 동의 — 같은 `at` 으로 복사. 도착에 이미 동의가 있으면 덮지 않는다
    let consent_raw = get(conn, META_CONSENT, from)?;
    let consent = consent_raw
        .as_deref()
        .is_some_and(|r| consent_at(r).is_some());
    if let (true, Some(raw)) = (consent, consent_raw.as_deref()) {
        if get(conn, META_CONSENT, to)?.is_none() {
            put(conn, META_CONSENT, to, raw)?;
        }
        let mut granted = get(conn, GRANTED, to)?
            .as_deref()
            .map(parse_granted)
            .unwrap_or_default();
        if granted.insert(META_TMDB.to_owned()) {
            put(conn, GRANTED, to, &granted_to_raw(&granted))?;
        }
    }
    let from_enabled = get(conn, ENABLED, from)?
        .as_deref()
        .is_some_and(parse_enabled);
    if plan.from_is_bundled {
        // 동봉 출처 — 동의·허용을 도착으로 옮긴다 (이미 B4 가 허용을 뺐어도 멱등)
        delete(conn, META_CONSENT, from)?;
        if let Some(raw) = get(conn, GRANTED, from)? {
            let mut granted = parse_granted(&raw);
            if granted.remove(META_TMDB) {
                put(conn, GRANTED, from, &granted_to_raw(&granted))?;
            }
        }
    }
    // (2) 켜기 — 동의가 있었고 동봉 구성이 켜져 있었고 다른 보강자가 없을 때만 (도착은 설치돼 있어야 한다 — 호출자 선행 조건)
    let enable = consent
        && plan.from_is_bundled
        && from_enabled
        && plan.may_enable
        && get(conn, INSTALLED, to)?.is_some();
    if enable {
        put(conn, ENABLED, to, "true")?;
    }
    // (3)(4)(5) 연결 채택·캐시 복사·요청/대기자 삭제 — 동봉 출처만. 원본이 레지스트리에 없으면 옮길 데이터가 없다
    let (mut adopted, mut cache) = (0, 0);
    if plan.from_is_bundled
        && let Some(sp) = lookup(conn, from)?
    {
        let dp = ensure(conn, to)?;
        adopted = conn.execute(ADOPT_SQL, params![dp, sp])?;
        cache = conn.execute(COPY_CACHE_SQL, params![dp, sp])?;
        conn.execute("DELETE FROM tmdb_requests WHERE plugin_ref = ?1", [sp])?;
        conn.execute("DELETE FROM tmdb_waiters WHERE plugin_ref = ?1", [sp])?;
    }
    let m = SplitMarker {
        v: 1,
        into: to.to_owned(),
        consent,
        settings: plan.settings_done,
        cache: i64::try_from(cache).unwrap_or(i64::MAX),
        adopted: i64::try_from(adopted).unwrap_or(i64::MAX),
        enabled: enable,
        at: plan.now,
    };
    put(
        conn,
        SPLIT_MARKER,
        from,
        &serde_json::to_string(&m).unwrap_or_default(),
    )?;
    Ok(Some(m))
}
