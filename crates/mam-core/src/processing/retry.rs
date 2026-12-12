//! 실패한 처리의 수동 재시도 — 되돌린 자산의 작업만 같은 트랜잭션에서 다시 등록한다.
//!
//! 이전 구현은 끝에서 [`super::backfill_jobs`] 로 활성 자산 전체(100만)를 훑었다. 재시도는 실패 행에 비례하는 일만 한다.
//! 백필은 기존대로 시작·볼륨 복귀 때만 돈다.

use std::collections::HashSet;

use mam_db::{DbPool, Priority};
use rusqlite::{Connection, params};

use super::ProcError;
use super::marks::{clear_asset_mark, clear_marks, still_unprocessed};
use crate::jobs::JobKind;
use crate::jobs::reset::reset_failed;

/// `json_each` 로 한 문장에 넣는 자산 수 (SQL 변수 상한과 무관하게 문자열 하나로 전달)
pub(super) const CHUNK: usize = 10_000;

/// 종류별로 되돌린 자산 수 (중복 제거).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RetryReport {
    pub meta: usize,
    pub thumb: usize,
    pub hash: usize,
}

/// 자산 지정 재시도 대상 검증 — 없음·비활성·활성 위치 없음·파일 없음(`missing`) 은 `NotFound`, 볼륨 오프라인은 `Offline`.
/// 되돌려도 실행기가 `Source::Unavailable` 로 작업을 끝내 실패 표시만 사라지고 처리되지 않기 때문에 거부한다.
fn check_asset(conn: &Connection, asset_id: i64) -> Result<(), ProcError> {
    let row: Option<(String, Option<String>, Option<String>)> = conn
        .query_row(
            "SELECT a.status, l.presence, v.availability
             FROM media_assets a
             LEFT JOIN file_locations l ON l.asset_id = a.asset_id AND l.detached_at IS NULL
             LEFT JOIN volumes v ON v.volume_id = l.volume_id
             WHERE a.asset_id = ?1",
            [asset_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map(Some)
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            other => Err(other),
        })?;
    match row {
        Some((status, Some(presence), Some(availability))) if status == "active" => {
            if availability != "online" {
                Err(ProcError::Offline)
            } else if presence != "present" {
                Err(ProcError::NotFound)
            } else {
                Ok(())
            }
        }
        _ => Err(ProcError::NotFound),
    }
}

// 실패 행만 담은 부분 인덱스(`idx_asset_derivatives_failed`·`idx_media_assets_hash_failed`)로 탐색한다 — 자산 지정 판은 PK 탐색이다.
// `?2 IS NULL` 판은 모든 실패 자산 (자리표시자 번호를 맞추려는 항등 조건).
// 일괄 판은 "정리함(dismissed)" 자산을 건너뛴다 (D10 — `job_dismissals` PK 탐색). 자산 지정 판은 정리한 실패도 되돌린다.
pub(crate) const DELETE_DERIVS_SQL: &str = "DELETE FROM asset_derivatives WHERE kind = ?1 AND state = 'failed' AND ?2 IS NULL
       AND NOT EXISTS (SELECT 1 FROM job_dismissals x WHERE x.kind = ?1 AND x.asset_id = asset_derivatives.asset_id AND x.reason = 'dismissed')
     RETURNING asset_id";
pub(crate) const DELETE_DERIVS_ASSET_SQL: &str = "DELETE FROM asset_derivatives WHERE kind = ?1 AND state = 'failed' AND asset_id = ?2 RETURNING asset_id";
pub(crate) const RESET_HASH_SQL: &str =
    "UPDATE media_assets SET hash_state = 'pending', updated_at = ?1
     WHERE hash_state = 'failed' AND ?2 IS NULL
       AND NOT EXISTS (SELECT 1 FROM job_dismissals x WHERE x.kind = 'hash' AND x.asset_id = media_assets.asset_id AND x.reason = 'dismissed')
     RETURNING asset_id";
pub(crate) const RESET_HASH_ASSET_SQL: &str =
    "UPDATE media_assets SET hash_state = 'pending', updated_at = ?1
     WHERE hash_state = 'failed' AND asset_id = ?2 RETURNING asset_id";

/// 파생물 한 종류의 `failed` 행을 지우고(= pending) 그 자산 id 를 돌려준다.
fn delete_failed_derivs(
    tx: &Connection,
    kind: &str,
    asset: Option<i64>,
) -> Result<Vec<i64>, ProcError> {
    let sql = if asset.is_some() {
        DELETE_DERIVS_ASSET_SQL
    } else {
        DELETE_DERIVS_SQL
    };
    let mut stmt = tx.prepare_cached(sql)?;
    let rows = stmt.query_map(params![kind, asset], |r| r.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn reset_failed_hashes(
    tx: &Connection,
    now: i64,
    asset: Option<i64>,
) -> Result<Vec<i64>, ProcError> {
    let sql = if asset.is_some() {
        RESET_HASH_ASSET_SQL
    } else {
        RESET_HASH_SQL
    };
    let mut stmt = tx.prepare_cached(sql)?;
    let rows = stmt.query_map(params![now, asset], |r| r.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(super) fn json_ids(ids: &[i64]) -> String {
    let mut s = String::with_capacity(ids.len() * 8 + 2);
    s.push('[');
    for (i, id) in ids.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&id.to_string());
    }
    s.push(']');
    s
}

/// 활성 자산에만 작업을 등록한다 (비활성 자산은 상태만 되돌린다). 음성은 썸네일이 없으므로 `thumb` 에서 제외한다
/// (행이 없으면 백필이 `unsupported` 로 처리하는 기존 규칙). 같은 대상의 대기 작업이 있으면 건너뛴다.
fn enqueue(tx: &Connection, now: i64, kind: JobKind, ids: &[i64]) -> Result<(), ProcError> {
    let audio_ok = kind != JobKind::Thumb;
    for chunk in ids.chunks(CHUNK) {
        tx.execute(
            "INSERT OR IGNORE INTO jobs (kind, asset_id, priority, created_at, updated_at)
             SELECT ?1, a.asset_id, ?2, ?3, ?3 FROM media_assets a
             WHERE a.asset_id IN (SELECT value FROM json_each(?4))
               AND a.status = 'active' AND (?5 OR a.media_type <> 'audio')",
            params![
                kind.as_str(),
                kind.default_priority(),
                now,
                json_ids(chunk),
                audio_ok
            ],
        )?;
    }
    Ok(())
}

fn distinct(reset: &[i64], jobs: &[Option<i64>]) -> usize {
    let mut all: HashSet<i64> = reset.iter().copied().collect();
    all.extend(jobs.iter().flatten().copied());
    all.len()
}

/// 실패한 처리를 대기로 되돌리고 되돌린 자산의 작업만 다시 등록한다 (수동 재시도). `kind = None` 은 meta·thumb·hash 전부.
/// `asset` 이 있으면 그 자산만 (없음·비활성·파일 없음 `NotFound`, 오프라인 `Offline`). 한 트랜잭션이다.
/// 프레임 스트립 실패는 부가 기능이라 대상이 아니다 (썸네일을 다시 만들 때 함께 다시 시도된다).
/// 호출자가 커밋 뒤 `JobQueue::notify()` 로 실행기를 깨운다.
pub fn retry_failed(
    pool: &DbPool,
    now_ms: impl Fn() -> i64,
    kind: Option<JobKind>,
    asset: Option<i64>,
) -> Result<RetryReport, ProcError> {
    let (meta, thumb, hash) = match kind {
        None => (true, true, true),
        Some(JobKind::Meta) => (true, false, false),
        Some(JobKind::Thumb) => (false, true, false),
        Some(JobKind::Hash) => (false, false, true),
        Some(_) => return Ok(RetryReport::default()),
    };
    let now = now_ms();
    pool.write(Priority::Low, move |c| {
        Ok((|| -> Result<RetryReport, ProcError> {
            if let Some(id) = asset {
                check_asset(c, id)?;
            }
            let tx = c.transaction()?;
            let mut report = RetryReport::default();
            for (on, deriv, job) in [
                (meta, "meta", JobKind::Meta),
                (thumb, "thumb", JobKind::Thumb),
                (hash, "hash", JobKind::Hash),
            ] {
                if !on {
                    continue;
                }
                // 자산 지정: 이 자산의 표시를 풀고, 대기를 지웠던(`cancelled`) 자산은 아직 처리 전이면 다시 등록한다 (D9b)
                let mark = match asset {
                    Some(id) => clear_asset_mark(&tx, deriv, id)?,
                    None => None,
                };
                let mut reset: Vec<i64> = match job {
                    JobKind::Hash => reset_failed_hashes(&tx, now, asset)?,
                    _ => delete_failed_derivs(&tx, deriv, asset)?,
                };
                let jobs = reset_failed(&tx, now, job, asset)?;
                if let (Some(id), Some("cancelled")) = (asset, mark.as_deref())
                    && !reset.contains(&id)
                    && still_unprocessed(&tx, deriv, id)?
                {
                    reset.push(id);
                }
                if asset.is_none() {
                    let mut done = reset.clone();
                    done.extend(jobs.iter().flatten().copied());
                    clear_marks(&tx, deriv, &done)?;
                }
                enqueue(&tx, now, job, &reset)?;
                let n = distinct(&reset, &jobs);
                match job {
                    JobKind::Meta => report.meta = n,
                    JobKind::Thumb => report.thumb = n,
                    _ => report.hash = n,
                }
            }
            tx.commit()?;
            Ok(report)
        })())
    })?
}

#[cfg(test)]
mod tests {
    //! 분류: Business rule (재시도 문장이 실패 행 부분 인덱스만 탐색한다 — 100만 행 전수 스캔 금지)
    use super::*;
    use crate::jobs::reset::{DELETE_TWINS_SQL, RESET_SQL};

    struct Fixed;
    impl mam_db::Clock for Fixed {
        fn now_ms(&self) -> i64 {
            1_700_000_000_000
        }
    }

    /// 자리표시자를 리터럴로 바꿔 `EXPLAIN QUERY PLAN` 의 detail 줄을 읽는다
    fn plan(conn: &Connection, sql: &str, asset: &str) -> Vec<String> {
        let sql = sql
            .replace("?1", "'meta'")
            .replace("?2", asset)
            .replace("?3", "1");
        let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        let rows = stmt.query_map([], |r| r.get::<_, String>(3)).unwrap();
        rows.collect::<Result<_, _>>().unwrap()
    }

    #[test]
    fn t_jobretry_15b_retry_statements_use_the_failed_row_indexes() {
        // Arrange
        let dir = tempfile::tempdir().unwrap();
        let mut conn = mam_db::open(&dir.path().join("t.db")).unwrap();
        mam_db::migrate(&mut conn, &dir.path().join("backups"), &Fixed).unwrap();

        // Act / Assert: (문장, 자산 인자, 기대 탐색)
        for (sql, asset, index) in [
            (DELETE_DERIVS_SQL, "NULL", "idx_asset_derivatives_failed"),
            (DELETE_DERIVS_ASSET_SQL, "7", "PRIMARY KEY"),
            (RESET_HASH_SQL, "NULL", "idx_media_assets_hash_failed"),
            (RESET_HASH_ASSET_SQL, "7", "INTEGER PRIMARY KEY"),
            (RESET_SQL, "NULL", "idx_jobs_kind_status"),
            (DELETE_TWINS_SQL, "NULL", "idx_jobs_kind_status"),
        ] {
            let lines = plan(&conn, sql, asset);
            let joined = lines.join("\n");
            assert!(joined.contains(index), "{sql}\n{joined}");
            // 일괄 판의 정리함(dismissed) 제외 확인은 `job_dismissals` PK 탐색이어야 한다 (V41)
            if asset == "NULL" {
                assert!(
                    lines.iter().any(|l| l.starts_with("SEARCH x USING")),
                    "dismissal probe must be a PK SEARCH\n{joined}"
                );
                assert!(lines.iter().all(|l| !l.starts_with("SCAN x")), "{joined}");
            }
            // 쌍둥이 확인 서브쿼리(별칭 p)는 실패 행마다 대기 행 전체를 훑으면 안 된다 — (kind, asset_id|folder_id) 부분 UNIQUE 탐색
            if sql == DELETE_TWINS_SQL {
                assert!(
                    lines.iter().any(|l| l.starts_with("SEARCH p USING")),
                    "twin probe must be an index SEARCH\n{joined}"
                );
                assert!(
                    lines.iter().all(|l| !l.starts_with("SCAN p")),
                    "twin probe scans pending rows\n{joined}"
                );
            }
            for line in &lines {
                for table in ["media_assets", "asset_derivatives", "jobs"] {
                    assert_ne!(
                        line.as_str(),
                        format!("SCAN {table}"),
                        "full scan of {table}: {sql}\n{joined}"
                    );
                }
            }
        }
    }
}
