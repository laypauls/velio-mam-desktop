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

use rusqlite::{Connection, Transaction, params};
use serde_json::{Value, json};

use crate::plugin_registry;
use crate::plugin_scope::asset_in_scope;
use crate::plugin_settings::{self as ps, PutError, REPROCESS};
use crate::plugin_tasks::run_all_batch_with;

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

/// 새로 선언된 provider — 이름과 대상 미디어 종류(`media_assets.media_type` 값, 비면 전체)
pub type Enroll = (String, Vec<String>);

/// 표지 내용
#[derive(Debug, Clone, PartialEq, Eq)]
struct Marker {
    since: i64,
    /// 마지막으로 훑은 행의 provider 이름 (`None` = 처음부터)
    provider: Option<String>,
    asset: i64,
    /// 작업이 한 번도 없던 새 선언 provider — 재설정(되돌리기)보다 먼저 범위 내 대상 자산 전체에 작업을 만든다 (`enroll_after` 까지 진행)
    enroll: Vec<Enroll>,
    enroll_after: i64,
}

impl Marker {
    fn raw(&self) -> String {
        let mut v = json!({ "since": self.since, "p": self.provider, "a": self.asset });
        if !self.enroll.is_empty() {
            v["n"] = self
                .enroll
                .iter()
                .map(|(p, t)| json!({ "p": p, "t": t }))
                .collect();
            v["ea"] = json!(self.enroll_after);
        }
        v.to_string()
    }

    fn parse(raw: &str) -> Option<Self> {
        let v: Value = serde_json::from_str(raw).ok()?;
        let enroll = v
            .get("n")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(|e| {
                        let name = e.get("p")?.as_str()?.to_owned();
                        let kinds = e
                            .get("t")
                            .and_then(Value::as_array)
                            .map(|k| {
                                k.iter()
                                    .filter_map(|x| x.as_str().map(str::to_owned))
                                    .collect()
                            })
                            .unwrap_or_default();
                        Some((name, kinds))
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(Self {
            since: v.get("since")?.as_i64()?,
            provider: v.get("p").and_then(Value::as_str).map(str::to_owned),
            asset: v.get("a").and_then(Value::as_i64).unwrap_or(0).max(0),
            enroll,
            enroll_after: v.get("ea").and_then(Value::as_i64).unwrap_or(0).max(0),
        })
    }
}

/// 새 재처리 표지 원문 — 처음부터, 이 시각 이전에 갱신된 행이 대상
pub fn start_raw(since: i64) -> String {
    start_raw_with(since, &[])
}

/// [`start_raw`] + 새로 선언된 provider(`enroll`) 등록 — 이 provider 들은 작업 행이 없어 되돌릴 것이 없으므로,
/// 재처리 배치가 범위 내 활성 대상 자산 전체에 작업을 먼저 만든다 (전체 실행과 같은 `run_all_batch_with`)
pub fn start_raw_with(since: i64, enroll: &[Enroll]) -> String {
    Marker {
        since,
        provider: None,
        asset: 0,
        enroll: enroll.to_vec(),
        enroll_after: 0,
    }
    .raw()
}

/// `provider` 중 이 플러그인의 작업 행이 하나도 없는(레지스트리에 없거나 작업이 없는) 것의 이름 — 새 선언 provider 판정
pub fn providers_without_tasks(
    conn: &Connection,
    plugin: &str,
    providers: &[Enroll],
) -> rusqlite::Result<Vec<Enroll>> {
    let plugin_ref = plugin_registry::lookup(conn, plugin)?;
    let mut out = Vec::new();
    for (name, kinds) in providers {
        let has = match plugin_ref {
            Some(pr) => match plugin_registry::lookup_provider(conn, pr, name)? {
                Some(vr) => conn
                    .prepare_cached("SELECT 1 FROM plugin_tasks WHERE plugin_ref = ?1 AND provider_ref = ?2 LIMIT 1")?
                    .exists(params![pr, vr])?,
                None => false,
            },
            None => false,
        };
        if !has {
            out.push((name.clone(), kinds.clone()));
        }
    }
    Ok(out)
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

/// 새 선언 provider 의 등록 한 배치 — 범위 내 활성 대상 자산에 `pending` 작업을 만들고(이미 끝난 행은 건드리지 않는다) 위치를 표지에 쓴다.
/// 끝나면 `enroll` 을 비운 표지로 이어 가 (되돌리기 단계) 같은 표지가 두 단계를 모두 끝낸다.
fn enroll_batch(
    tx: &Transaction<'_>,
    plugin: &str,
    m: &Marker,
    limit: i64,
    now: i64,
) -> rusqlite::Result<Step> {
    let kinds: Vec<Vec<&str>> = m
        .enroll
        .iter()
        .map(|(_, k)| k.iter().map(String::as_str).collect())
        .collect();
    let providers: Vec<(&str, &[&str])> = m
        .enroll
        .iter()
        .zip(&kinds)
        .map(|((n, _), k)| (n.as_str(), k.as_slice()))
        .collect();
    let page = run_all_batch_with(tx, plugin, &providers, m.enroll_after, limit, now, false)?;
    let finished = !page
        .last
        .is_some_and(|_| i64::try_from(page.scanned).is_ok_and(|n| n >= limit));
    let next = Marker {
        enroll: if finished {
            Vec::new()
        } else {
            m.enroll.clone()
        },
        enroll_after: if finished {
            0
        } else {
            page.last.unwrap_or(m.enroll_after)
        },
        ..m.clone()
    };
    ps::put(tx, REPROCESS, plugin, &next.raw()).map_err(put_err)?;
    let mut assets = page.pending;
    assets.sort_unstable();
    assets.dedup();
    Ok(Step {
        marked: assets.len(),
        scanned: page.scanned,
        assets,
        done: false,
    })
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
    // 새 선언 provider 먼저 — 작업 행이 없어 레지스트리에도 없을 수 있다(전체 실행 SQL 이 `ensure`)
    if let Some(m) = marker.as_ref().filter(|m| !m.enroll.is_empty()) {
        return enroll_batch(tx, plugin, m, limit, now).map(Some);
    }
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
            enroll: Vec::new(),
            enroll_after: 0,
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
            enroll: vec![("series".to_owned(), vec!["video".to_owned()])],
            enroll_after: 3,
        };
        assert_eq!(Marker::parse(&m.raw()), Some(m));
        assert_eq!(
            Marker::parse(&start_raw(5)),
            Some(Marker {
                since: 5,
                provider: None,
                asset: 0,
                enroll: vec![],
                enroll_after: 0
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
