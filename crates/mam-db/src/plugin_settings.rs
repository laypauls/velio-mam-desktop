//! 플러그인 설정 키 (`settings` 테이블의 `plugin_*:<id>` 행) — 설치 정보·활성·허용 권한·변경 피드 커서.
//!
//! [`crate::settings`] 의 `DEFS` 밖에 둔다: `settings::load` 가 모르는 키로 무시하고, 프론트 `settings_update` 패치로
//! 권한을 줄 수 없다 (`password_hash`·`ai_key_*` 선례). 이 모듈의 함수로만 읽고 쓴다.
//!
//! 복원 규칙(Q7)은 복원 후처리(`src-tauri/src/restore/plugins.rs`)가 적용한다. 값의 의미 검증(권한 문자열이 아는 값인지)은
//! 권한 어휘를 가진 쪽(manifest crate)의 몫이다 — 여기서는 문자열 집합으로만 다룬다.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{Connection, OptionalExtension, params};

/// `{"version":"1.2.0","installedAt":<ms>}` — 현재 설치된 패키지 정보
pub const INSTALLED: &str = "plugin_installed";
/// `true` / `false` — 키 없음 = false
pub const ENABLED: &str = "plugin_enabled";
/// 정렬된 권한 문자열 JSON 배열
pub const GRANTED: &str = "plugin_granted";
/// 정수 `event_id` — 변경 피드가 마지막으로 읽은 `search_outbox` 위치
pub const FEED_CURSOR: &str = "plugin_feed_cursor";

/// `"bundled"` | `"user"` — 설치 출처. 키 없음 = `user`(출처를 기록하기 전에 설치된 패키지). 제거 시 함께 지운다
pub const ORIGIN: &str = "plugin_origin";
/// `"true"` — 사용자가 동봉(기본 제공) 플러그인을 제거했다. 제거 **뒤에도 남아야** 하므로 [`ALL_PREFIXES`] 에 넣지 않는다
/// (다음 시작의 동봉 reconcile 이 다시 설치하지 않게 하는 기록).
pub const BUNDLED_REMOVED: &str = "plugin_bundled_removed";
/// `{"into":"<plugin id>","at":<ms>,"links":<n>,"settings":<bool>}` — 은퇴한 동봉 플러그인(키의 id)의 데이터를 다른 플러그인으로 한 번 이관했다는 표지.
/// 이관 단계의 멱등성 근거라 플러그인 제거 **뒤에도 남아야** 하므로 [`ALL_PREFIXES`] 에 넣지 않는다 (`BUNDLED_REMOVED` 와 같은 이유).
pub const MERGED: &str = "plugin_merged";
/// `{"v":1,"into":"<plugin id>","consent":<bool>,"settings":<bool>,"cache":<n>,"adopted":<n>,"enabled":<bool>,"at":<ms>}` — 동봉 플러그인(키의 id)에서 분리된 보강 플러그인으로
/// 동의·설정 키·캐시·자동 연결을 한 번 옮겼다는 표지 (`split_enrichment`). [`MERGED`] 와 같은 이유로 [`ALL_PREFIXES`] 에 넣지 않는다 — 플러그인을 제거해도 남는다.
pub const SPLIT_MARKER: &str = "plugin_split";
/// `"true"` — 사용자가 이관 안내를 닫았다. 키의 id 는 [`MERGED`] 와 같은 은퇴한 플러그인 id. [`ALL_PREFIXES`] 밖 (다시 뜨지 않게)
pub const MERGE_NOTICE_DISMISSED: &str = "plugin_merge_notice_dismissed";

/// 설치된 패키지 파일(manifest·main·l10n) 내용 해시 hex — 같은 버전이라도 내용이 바뀐 재설치를 알아보는 데 쓴다
pub const PKG_HASH: &str = "plugin_pkg_hash";
/// `{"since":<ms>,"p":"<provider>"|null,"a":<asset_id>}` — 패키지 변경 뒤 재처리 진행 표지(키 있음 = 진행 중). 값 해석은
/// [`crate::plugin_reprocess`]. 완료하면 지운다
pub const REPROCESS: &str = "plugin_reprocess";

/// 플러그인 설정 파일의 유효 설정(비밀 제외) 해시 — 마지막 전체 실행·설치 시점에 적용한 값. "마지막 실행 이후 설정 변경" 판정에 쓴다
/// (`changed = declared && 현재 해시 != 이 값(없으면 템플릿 기본값 해시)`). 제거 시 함께 지운다
pub const SETTINGS_APPLIED: &str = "plugin_settings_applied";

/// `{"v":1,"source":"tmdb","at":<ms>}` — 외부 메타 원천(TMDB) 전송 동의 (플러그인별, AI 동의와 별개). 제거·철회 시 함께 지운다
pub const META_CONSENT: &str = "plugin_meta_consent";

/// 모든 접두어 (복원·철회가 한 번에 훑는다). [`BUNDLED_REMOVED`] 는 제외 — 제거 뒤에도 남아야 한다.
pub const ALL_PREFIXES: [&str; 9] = [
    INSTALLED,
    ENABLED,
    GRANTED,
    FEED_CURSOR,
    ORIGIN,
    PKG_HASH,
    REPROCESS,
    SETTINGS_APPLIED,
    META_CONSENT,
];

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid plugin id")]
pub struct InvalidPluginId;

/// 플러그인 ID 는 비어 있지 않고 `:` 를 포함하지 않는다 (`<prefix>:<id>` 키의 구분자 보호)
pub fn valid_id(plugin_id: &str) -> bool {
    !plugin_id.is_empty() && !plugin_id.contains(':')
}

/// `<prefix>:<plugin_id>` 키. 빈 ID·`:` 포함 ID 는 거부한다.
pub fn key(prefix: &str, plugin_id: &str) -> Result<String, InvalidPluginId> {
    if valid_id(plugin_id) {
        Ok(format!("{prefix}:{plugin_id}"))
    } else {
        Err(InvalidPluginId)
    }
}

/// 한 접두어의 모든 행 (플러그인 ID -> 원문). 키 범위 `[prefix:, prefix;)` 로 설정 PK 인덱스를 쓴다 (LIKE 이스케이프 불필요).
pub fn load_prefixed(
    conn: &Connection,
    prefix: &str,
) -> rusqlite::Result<BTreeMap<String, String>> {
    let (lo, hi) = (format!("{prefix}:"), format!("{prefix};"));
    let mut stmt =
        conn.prepare("SELECT key, value FROM settings WHERE key >= ?1 AND key < ?2 ORDER BY key")?;
    let rows = stmt.query_map(params![lo, hi], |r| Ok((r.get::<_, String>(0)?, r.get(1)?)))?;
    let mut out = BTreeMap::new();
    for row in rows {
        let (k, v) = row?;
        if let Some(id) = k.strip_prefix(&lo).filter(|id| valid_id(id)) {
            out.insert(id.to_owned(), v);
        }
    }
    Ok(out)
}

/// 한 플러그인의 한 행 원문 (없으면 `None`). 잘못된 ID 는 `None` — 읽기는 닫힘 쪽으로 실패한다.
pub fn get(conn: &Connection, prefix: &str, plugin_id: &str) -> rusqlite::Result<Option<String>> {
    let Ok(key) = key(prefix, plugin_id) else {
        return Ok(None);
    };
    conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
        r.get(0)
    })
    .optional()
}

/// 한 행을 쓴다 (없으면 추가, 있으면 덮어쓴다). 잘못된 ID 는 거부한다.
pub fn put(conn: &Connection, prefix: &str, plugin_id: &str, raw: &str) -> Result<(), PutError> {
    let key = key(prefix, plugin_id)?;
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, raw],
    )?;
    Ok(())
}

#[derive(Debug, thiserror::Error)]
pub enum PutError {
    #[error(transparent)]
    Id(#[from] InvalidPluginId),
    #[error("sqlite error: {0}")]
    Db(#[from] rusqlite::Error),
}

/// 한 플러그인의 한 행만 지운다 (없으면 아무 일도 없다). 잘못된 ID 는 거부한다.
pub fn delete(conn: &Connection, prefix: &str, plugin_id: &str) -> Result<(), PutError> {
    conn.execute(
        "DELETE FROM settings WHERE key = ?1",
        [key(prefix, plugin_id)?],
    )?;
    Ok(())
}

/// 한 접두어의 모든 행을 지운다. 지운 행 수를 돌려준다.
pub fn delete_prefixed(conn: &Connection, prefix: &str) -> rusqlite::Result<usize> {
    conn.execute(
        "DELETE FROM settings WHERE key >= ?1 AND key < ?2",
        params![format!("{prefix}:"), format!("{prefix};")],
    )
}

/// 모든 접두어의 한 플러그인 행을 지운다 (제거·복원 정리용).
pub fn delete_plugin(conn: &Connection, plugin_id: &str) -> Result<(), PutError> {
    for prefix in ALL_PREFIXES {
        conn.execute(
            "DELETE FROM settings WHERE key = ?1",
            [key(prefix, plugin_id)?],
        )?;
    }
    Ok(())
}

/// `plugin_enabled` 원문 -> 활성 여부. `true` 가 아니면(손상 포함) 비활성.
pub fn parse_enabled(raw: &str) -> bool {
    serde_json::from_str::<bool>(raw).unwrap_or(false)
}

/// `plugin_granted` 원문 -> 권한 문자열 집합. 문자열이 아닌 항목·손상 문서는 버린다 (거부 쪽).
pub fn parse_granted(raw: &str) -> BTreeSet<String> {
    serde_json::from_str::<Vec<serde_json::Value>>(raw)
        .map(|items| {
            items
                .into_iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// 권한 집합 -> 저장 원문 (정렬된 JSON 배열 — `BTreeSet` 이 정렬을 보장한다)
pub fn granted_to_raw(granted: &BTreeSet<String>) -> String {
    serde_json::Value::from_iter(granted.iter().cloned()).to_string()
}

/// 변경 피드 커서 전체(활성·비활성 플러그인 모두)의 하한 — `search_outbox` 정리가 지워도 되는 상한 판단에 쓴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedFloor {
    /// 커서 행이 하나도 없다 — 읽을 플러그인이 없다
    NoCursor,
    /// 가장 뒤처진 커서의 `event_id`
    At(i64),
    /// 숫자가 아니거나 음수인 커서가 있다 — 피드가 어디서 다시 읽을지 알 수 없으니 정리하지 않는다
    Corrupt,
}

/// 모든 `plugin_feed_cursor:<id>` 행의 최솟값 (키 범위 탐색 — `settings` PK).
pub fn min_feed_cursor(conn: &Connection) -> rusqlite::Result<FeedFloor> {
    let rows = load_prefixed(conn, FEED_CURSOR)?;
    let mut floor: Option<i64> = None;
    for raw in rows.values() {
        match raw.trim().parse::<i64>() {
            Ok(c) if c >= 0 => floor = Some(floor.map_or(c, |f| f.min(c))),
            _ => return Ok(FeedFloor::Corrupt),
        }
    }
    Ok(floor.map_or(FeedFloor::NoCursor, FeedFloor::At))
}
