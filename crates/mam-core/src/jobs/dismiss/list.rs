//! 실패 목록 — `asset_id` 오름차순 keyset 페이지 + 페이지 id 에 대한 hydrate. 집계(`ingest::failures`)와 같은 실패 집합이다.
//!
//! 원인은 **코드로만** 내보낸다: 메타·썸네일은 저장 원문을 서버에서 분류(`classify_stored`)하고, 원문·경로는 직렬화에 없다.
//! 파일 이름은 활성 위치 `rel_path` 의 마지막 구성요소(경로 없음).

use std::collections::HashMap;

use mam_db::DbPool;
use rusqlite::{Connection, params};
use serde::Serialize;

use super::{DismissError, MAX_LIMIT, check_failure_kind, json_ids};
use crate::assets::sanitize_file_name;
use crate::ingest::{count_sql, not_dismissed};
use crate::jobs::JobKind;
use crate::processing::failure_code::classify_stored;

/// 계약 `FailedJobRow`
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FailedJobRow {
    pub asset_id: i64,
    /// 활성 위치 이름 (경로 아님). 위치가 없으면 `None`
    pub file_name: Option<String>,
    /// 원인 코드 — meta·thumb·hash 는 `ProcessingFailureCode`(snake_case), ai 는 `ai_task_state.error_code`, 모르면 `unknown`
    pub code: String,
    pub failed_at: i64,
    /// 볼륨이 온라인이 아니거나 파일이 없음(presence ≠ present)
    pub offline: bool,
}

/// 계약 `FailedListPage` — `total` 은 `summary.retryable[kind]` 와 같은 기준
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FailedListPage {
    pub items: Vec<FailedJobRow>,
    pub next_cursor: Option<i64>,
    pub total: u64,
}

/// 실패 id 를 고르는 범위
pub(super) enum Scope<'a> {
    /// `asset_id > after`, 최대 `limit` 개
    After(i64, i64),
    /// 주어진 id 중 실패인 것
    Ids(&'a [i64]),
}

/// 실패 자산 id 질의 (정리함 제외, 오름차순). 파생물·해시 실패 ∪ `jobs` 실패 — 집계 SQL 과 같은 집합.
/// `by_ids` = 주어진 id(`?1` = JSON 배열) 중 실패인 것 / 아니면 `asset_id > ?1` 를 `LIMIT ?2` 개 (`EXPLAIN QUERY PLAN` 시험도 이 문장을 쓴다).
pub fn failed_ids_sql(kind: JobKind, by_ids: bool) -> String {
    let k = kind.as_str();
    let cond = |a: &str| {
        if by_ids {
            format!("{a}.asset_id IN (SELECT value FROM json_each(?1))")
        } else {
            format!("{a}.asset_id > ?1")
        }
    };
    let (first, jobs_dis) = match kind {
        JobKind::Hash => (
            format!(
                "SELECT m.asset_id FROM media_assets m WHERE m.hash_state = 'failed' AND {} AND {}",
                cond("m"),
                not_dismissed("hash", "m")
            ),
            not_dismissed("hash", "j"),
        ),
        JobKind::Ai => (
            format!(
                "SELECT s.asset_id FROM ai_task_state s WHERE s.state = 'failed'
                   AND s.kind IN ('describe', 'keywords', 'ocr', 'summary', 'stt', 'embedding') AND {}",
                cond("s")
            ),
            "1".to_owned(),
        ),
        _ => (
            format!(
                "SELECT d.asset_id FROM asset_derivatives d WHERE d.kind = '{k}' AND d.state = 'failed' AND {} AND {}",
                cond("d"),
                not_dismissed(k, "d")
            ),
            not_dismissed(k, "j"),
        ),
    };
    let tail = if by_ids { "" } else { " LIMIT ?2" };
    format!(
        "{first}
         UNION SELECT j.asset_id FROM jobs j
           WHERE j.kind = '{k}' AND j.status = 'failed' AND j.asset_id IS NOT NULL AND {} AND {jobs_dis}
         ORDER BY 1{tail}",
        cond("j")
    )
}

/// 실패 자산 id (정리함 제외, 오름차순) — [`failed_ids_sql`] 실행.
pub(super) fn failed_ids(
    conn: &Connection,
    kind: JobKind,
    scope: Scope<'_>,
) -> Result<Vec<i64>, DismissError> {
    let sql = failed_ids_sql(kind, matches!(scope, Scope::Ids(_)));
    let mut stmt = conn.prepare_cached(&sql)?;
    let ids = match scope {
        Scope::After(after, limit) => stmt
            .query_map(params![after, limit], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?,
        Scope::Ids(ids) => stmt
            .query_map([json_ids(ids)], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?,
    };
    Ok(ids)
}

/// 실패 목록 한 페이지. kind 는 meta·thumb·hash·ai, `limit` 1~[`MAX_LIMIT`], `cursor`(마지막 assetId)는 양수여야 한다.
pub fn failed_list(
    pool: &DbPool,
    kind: JobKind,
    cursor: Option<i64>,
    limit: u32,
) -> Result<FailedListPage, DismissError> {
    check_failure_kind(kind)?;
    if !(1..=MAX_LIMIT).contains(&limit) || cursor.is_some_and(|c| c <= 0) {
        return Err(DismissError::InvalidInput("page"));
    }
    pool.read(|c| Ok(page(c, kind, cursor.unwrap_or(0), i64::from(limit))))?
}

fn page(
    c: &Connection,
    kind: JobKind,
    after: i64,
    limit: i64,
) -> Result<FailedListPage, DismissError> {
    let mut ids = failed_ids(c, kind, Scope::After(after, limit + 1))?;
    let more = i64::try_from(ids.len()).is_ok_and(|n| n > limit);
    ids.truncate(usize::try_from(limit).unwrap_or(0));
    let total: i64 = match count_sql(kind) {
        Some(sql) => c.query_row(&sql, [], |r| r.get(0))?,
        None => 0,
    };
    let causes = causes(c, kind, &ids)?;
    let places = places(c, &ids)?;
    let items = ids
        .iter()
        .map(|id| {
            let (code, failed_at) = causes
                .get(id)
                .cloned()
                .unwrap_or_else(|| ("unknown".to_owned(), 0));
            let (name, offline) = places.get(id).cloned().unwrap_or((None, true));
            FailedJobRow {
                asset_id: *id,
                file_name: name,
                code,
                failed_at,
                offline,
            }
        })
        .collect::<Vec<_>>();
    Ok(FailedListPage {
        next_cursor: if more { ids.last().copied() } else { None },
        items,
        total: u64::try_from(total).unwrap_or(0),
    })
}

/// 페이지 자산의 (파일 이름, 오프라인 여부) — 활성 위치 하나(`location_id` 최소)
fn places(c: &Connection, ids: &[i64]) -> rusqlite::Result<HashMap<i64, (Option<String>, bool)>> {
    let mut stmt = c.prepare_cached(
        "SELECT e.value, l.rel_path, l.presence, v.availability
         FROM json_each(?1) e
         LEFT JOIN file_locations l ON l.location_id =
             (SELECT location_id FROM file_locations WHERE asset_id = e.value AND detached_at IS NULL
              ORDER BY location_id LIMIT 1)
         LEFT JOIN volumes v ON v.volume_id = l.volume_id",
    )?;
    let rows = stmt.query_map([json_ids(ids)], |r| {
        let rel: Option<String> = r.get(1)?;
        let presence: Option<String> = r.get(2)?;
        let avail: Option<String> = r.get(3)?;
        Ok((
            r.get::<_, i64>(0)?,
            (
                rel.as_deref().and_then(sanitize_file_name),
                avail.as_deref() != Some("online") || presence.as_deref() != Some("present"),
            ),
        ))
    })?;
    rows.collect()
}

/// 원인 코드 문자열은 고정 코드(소문자·숫자·밑줄)만 통과시킨다 — 경로·메시지가 섞여 나가지 않게
fn safe_code(raw: Option<&str>) -> String {
    match raw {
        Some(c)
            if !c.is_empty()
                && c.len() <= 64
                && c.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') =>
        {
            c.to_owned()
        }
        _ => "unknown".to_owned(),
    }
}

/// 페이지 자산의 (원인 코드, 실패 시각). 파생물·해시·AI 단계 실패가 우선이고, `jobs` 실패만 있으면 그 행으로 채운다.
fn causes(
    c: &Connection,
    kind: JobKind,
    ids: &[i64],
) -> rusqlite::Result<HashMap<i64, (String, i64)>> {
    let json = json_ids(ids);
    let mut out: HashMap<i64, (String, i64)> = HashMap::new();
    match kind {
        JobKind::Hash => {
            let mut stmt = c.prepare_cached(
                "SELECT asset_id, updated_at FROM media_assets
                 WHERE hash_state = 'failed' AND asset_id IN (SELECT value FROM json_each(?1))",
            )?;
            for row in
                stmt.query_map([&json], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?
            {
                let (id, at) = row?;
                out.insert(id, ("unreadable".to_owned(), at));
            }
        }
        JobKind::Ai => {
            let mut stmt = c.prepare_cached(
                "SELECT asset_id, error_code, updated_at FROM ai_task_state
                 WHERE state = 'failed' AND asset_id IN (SELECT value FROM json_each(?1))
                   AND kind IN ('describe', 'keywords', 'ocr', 'summary', 'stt', 'embedding')",
            )?;
            let rows = stmt.query_map([&json], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })?;
            for row in rows {
                let (id, code, at) = row?;
                // 여러 단계가 실패했으면 가장 최근 것
                if out.get(&id).is_none_or(|(_, prev)| at >= *prev) {
                    out.insert(id, (safe_code(code.as_deref()), at));
                }
            }
        }
        _ => {
            let mut stmt = c.prepare_cached(
                "SELECT asset_id, error, updated_at FROM asset_derivatives
                 WHERE kind = ?2 AND state = 'failed' AND asset_id IN (SELECT value FROM json_each(?1))",
            )?;
            let rows = stmt.query_map(params![&json, kind.as_str()], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })?;
            for row in rows {
                let (id, err, at) = row?;
                out.insert(
                    id,
                    (classify_stored(err.as_deref()).as_str().to_owned(), at),
                );
            }
        }
    }
    // `jobs` 실패 행만 있는 자산 (재시도 한도 소진 등)
    let mut stmt = c.prepare_cached(
        "SELECT asset_id, last_error, updated_at FROM jobs
         WHERE kind = ?2 AND status = 'failed' AND asset_id IN (SELECT value FROM json_each(?1))",
    )?;
    let rows = stmt.query_map(params![&json, kind.as_str()], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, i64>(2)?,
        ))
    })?;
    for row in rows {
        let (id, err, at) = row?;
        let code = match kind {
            JobKind::Hash => "unreadable".to_owned(),
            JobKind::Ai => "unknown".to_owned(),
            _ => classify_stored(err.as_deref()).as_str().to_owned(),
        };
        out.entry(id).or_insert((code, at));
    }
    Ok(out)
}
