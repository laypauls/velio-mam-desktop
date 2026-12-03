//! 패키지 변경 뒤 재처리 (`plugin_reprocess:<id>` 표지) — 플러그인의 끝난 작업(`done`·`failed`)을 `pending` 으로 되돌린다.
//!
//! 작업은 자산 revision 이 올라야만 다시 `pending` 이 되므로, 규칙·코드를 고친 패키지를 설치해도 기존 결과는 그대로다.
//! 설치 트랜잭션이 표지를 쓰고(`start_raw`), 피드 스레드가 [`step`] 으로 배치(기본 5,000행)마다 한 쓰기 트랜잭션씩 진행한다.
//!
//! - **이어하기**: 진행 위치(`(provider, asset_id)`)가 표지에 있고 [`step`] 이 위치 갱신과 행 변경을 한 트랜잭션에 한다 —
//!   앱이 어디서 멈춰도 다음 시작의 피드가 이어 간다. 위치는 `(provider_ref, asset_id)` 고유 인덱스의 키셋이라 100만 행에서도
//!   배치마다 이미 지난 행을 다시 훑지 않는다. 표지에는 DB 안에서만 의미 있는 정수 키 대신 provider **이름**을 둔다.
//! - **대상**: 표지를 쓴 시각(`since`) 이전에 갱신된 `done`·`failed` 행 — 그 뒤 새 코드로 끝난 행은 건드리지 않는다.
//!   `failed` 는 새 코드가 성공할 수 있으므로 시도 횟수·오류를 지우고 함께 되돌린다. 비활성 자산·적용 범위 밖 자산은 제외한다.
//! - 되돌린 행은 `target_revision == done_revision` 인 `pending` 이다(재처리 표시) — 실행기는 `status` 만 보고 처리한다.

use rusqlite::{Transaction, params};
use serde_json::{Value, json};

use crate::plugin_registry;
use crate::plugin_scope::asset_in_scope;
use crate::plugin_settings::{self as ps, PutError, REPROCESS};

/// 한 배치에서 훑는 행 수 (피드가 `JobsTuning` 으로 조절한다)
pub const REPROCESS_BATCH: i64 = 5_000;

/// 다음 배치의 행 키 — `(provider_ref, asset_id) > (?2, ?3)` 키셋, 고유 인덱스 `uq_plugin_tasks_key` 커버링
pub const PAGE_SQL: &str = "SELECT provider_ref, asset_id FROM plugin_tasks WHERE plugin_ref = ?1 AND (provider_ref, asset_id) > (?2, ?3) ORDER BY provider_ref, asset_id LIMIT ?4";

/// 배치 구간 `(?2, ?3) < 키 <= (?4, ?5)` 의 끝난 행을 되돌린다. `?6` = since, `?7` = now. 범위 조건은 `?1` = plugin_ref 를 쓴다
pub const MARK_SQL: &str = concat!(
    "UPDATE plugin_tasks AS t SET status = 'pending',
   attempts = CASE WHEN t.status = 'failed' THEN 0 ELSE t.attempts END,
   last_error = NULL, updated_at = ?7
 FROM media_assets a
 WHERE t.plugin_ref = ?1 AND (t.provider_ref, t.asset_id) > (?2, ?3) AND (t.provider_ref, t.asset_id) <= (?4, ?5)
   AND t.status IN ('done', 'failed') AND t.updated_at <= ?6
   AND a.asset_id = t.asset_id AND a.status = 'active'
   AND ",
    asset_in_scope!(),
    "
 RETURNING asset_id"
);

const PROVIDER_NAME_SQL: &str = "SELECT name FROM plugin_providers WHERE provider_ref = ?1";

/// 표지 내용
#[derive(Debug, Clone, PartialEq, Eq)]
struct Marker {
    since: i64,
    /// 마지막으로 훑은 행의 provider 이름 (`None` = 처음부터)
    provider: Option<String>,
    asset: i64,
}

impl Marker {
    fn raw(&self) -> String {
        json!({ "since": self.since, "p": self.provider, "a": self.asset }).to_string()
    }

    fn parse(raw: &str) -> Option<Self> {
        let v: Value = serde_json::from_str(raw).ok()?;
        Some(Self {
            since: v.get("since")?.as_i64()?,
            provider: v.get("p").and_then(Value::as_str).map(str::to_owned),
            asset: v.get("a").and_then(Value::as_i64).unwrap_or(0).max(0),
        })
    }
}

/// 새 재처리 표지 원문 — 처음부터, 이 시각 이전에 갱신된 행이 대상
pub fn start_raw(since: i64) -> String {
    Marker {
        since,
        provider: None,
        asset: 0,
    }
    .raw()
}

/// 배치 하나의 결과
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Step {
    /// 이 배치가 `pending` 으로 되돌린 자산 id (정렬·중복 제거) — 호출자가 `enqueue_jobs_tx` 에 넘긴다
    pub assets: Vec<i64>,
    /// 되돌린 행 수
    pub marked: usize,
    /// 훑은 행 수
    pub scanned: usize,
    /// 마지막 배치였다(표지를 지웠다)
    pub done: bool,
}

fn put_err(e: PutError) -> rusqlite::Error {
    match e {
        PutError::Db(e) => e,
        PutError::Id(e) => rusqlite::Error::InvalidParameterName(e.to_string()),
    }
}

/// 재처리 표지가 있는 플러그인 id (정렬)
pub fn pending_plugins(conn: &rusqlite::Connection) -> rusqlite::Result<Vec<String>> {
    Ok(ps::load_prefixed(conn, REPROCESS)?.into_keys().collect())
}

/// 표지가 있으면 한 배치를 진행한다 (호출자의 쓰기 트랜잭션 안에서 — 커밋·롤백은 호출자 몫). 표지가 없거나 손상됐거나
/// 플러그인 레지스트리 행이 없으면(처리할 작업 없음) 표지를 지우고 `None`.
pub fn step(
    tx: &Transaction<'_>,
    plugin: &str,
    limit: i64,
    now: i64,
) -> rusqlite::Result<Option<Step>> {
    let Some(raw) = ps::get(tx, REPROCESS, plugin)? else {
        return Ok(None);
    };
    let marker = Marker::parse(&raw);
    let plugin_ref = plugin_registry::lookup(tx, plugin)?;
    let (Some(marker), Some(plugin_ref)) = (marker, plugin_ref) else {
        ps::delete(tx, REPROCESS, plugin).map_err(put_err)?;
        return Ok(None);
    };
    // 이어 갈 위치 — 이름을 못 찾으면(있을 수 없는 일) 처음부터. `since` 보호 덕에 다시 훑어도 새 결과를 건드리지 않는다
    let (pref, aid) = match &marker.provider {
        Some(name) => plugin_registry::lookup_provider(tx, plugin_ref, name)?
            .map_or((0, 0), |r| (r, marker.asset)),
        None => (0, 0),
    };
    let mut last: Option<(i64, i64)> = None;
    let mut scanned = 0usize;
    {
        let mut stmt = tx.prepare_cached(PAGE_SQL)?;
        for row in stmt.query_map(params![plugin_ref, pref, aid, limit], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
        })? {
            last = Some(row?);
            scanned += 1;
        }
    }
    let Some((last_pref, last_asset)) = last else {
        ps::delete(tx, REPROCESS, plugin).map_err(put_err)?;
        return Ok(Some(Step {
            done: true,
            ..Step::default()
        }));
    };
    let mut assets: Vec<i64> = {
        let mut stmt = tx.prepare_cached(MARK_SQL)?;
        stmt.query_map(
            params![
                plugin_ref,
                pref,
                aid,
                last_pref,
                last_asset,
                marker.since,
                now
            ],
            |r| r.get(0),
        )?
        .collect::<Result<_, _>>()?
    };
    let marked = assets.len();
    assets.sort_unstable();
    assets.dedup();
    let done = i64::try_from(scanned).is_ok_and(|n| n < limit);
    if done {
        ps::delete(tx, REPROCESS, plugin).map_err(put_err)?;
    } else {
        let name: Option<String> = {
            use rusqlite::OptionalExtension;
            tx.prepare_cached(PROVIDER_NAME_SQL)?
                .query_row([last_pref], |r| r.get(0))
                .optional()?
        };
        let next = Marker {
            since: marker.since,
            provider: name,
            asset: last_asset,
        };
        ps::put(tx, REPROCESS, plugin, &next.raw()).map_err(put_err)?;
    }
    Ok(Some(Step {
        assets,
        marked,
        scanned,
        done,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    // 분류: Happy(왕복) / Validation(손상 표지)

    #[test]
    fn t_preproc_db_01_marker_roundtrips_and_rejects_corrupt_documents() {
        let m = Marker {
            since: 42,
            provider: Some("tv".to_owned()),
            asset: 7,
        };
        assert_eq!(Marker::parse(&m.raw()), Some(m));
        assert_eq!(
            Marker::parse(&start_raw(5)),
            Some(Marker {
                since: 5,
                provider: None,
                asset: 0
            })
        );
        assert_eq!(Marker::parse("not json"), None);
        assert_eq!(Marker::parse(r#"{"p":"tv"}"#), None, "since is required");
        assert_eq!(
            Marker::parse(r#"{"since":1,"a":-9}"#).map(|m| m.asset),
            Some(0)
        );
    }
}
