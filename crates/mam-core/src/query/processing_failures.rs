//! 자산 상세의 처리 실패 (`AssetDetail.processing_failures`) — 코드만 내보낸다.
//! `asset_derivatives.error` 원문에는 경로·stderr 가 섞일 수 있어 노출하지 않는다 (V3 결정).

use rusqlite::Connection;
use serde::Serialize;

use crate::processing::failure_code::{ProcessingFailureCode, classify_stored};
use crate::scan::IngestError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ProcessingKind {
    Meta,
    Thumb,
    Hash,
}

/// 계약 `ProcessingFailure`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessingFailure {
    pub kind: ProcessingKind,
    pub code: ProcessingFailureCode,
}

/// 한 자산에서 사용자가 대기를 지워 둔(`job_dismissals.reason = 'cancelled'`) 처리 종류 (메타 -> 썸네일 -> 해시 순).
/// 그 뒤 새 사건으로 처리가 끝났거나(완료·미지원) 실패로 끝난(= `processing_failures` 에 있다) 종류는 뺀다.
/// 표시 인덱스는 `idx_job_dismissals_asset` — 표시가 없는 자산은 그 한 번의 탐색으로 끝난다.
pub fn processing_cancelled(
    conn: &Connection,
    asset_id: i64,
    hash_state: &str,
) -> Result<Vec<ProcessingKind>, IngestError> {
    let kinds: Vec<String> = {
        let mut stmt = conn.prepare_cached(
            "SELECT kind FROM job_dismissals
             WHERE asset_id = ?1 AND reason = 'cancelled' AND kind IN ('meta', 'thumb', 'hash')",
        )?;
        stmt.query_map([asset_id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?
    };
    if kinds.is_empty() {
        return Ok(Vec::new());
    }
    let mut derived = std::collections::HashSet::new();
    let mut stmt = conn.prepare_cached(
        "SELECT kind FROM asset_derivatives
         WHERE asset_id = ?1 AND kind IN ('meta', 'thumb') AND state <> 'pending'",
    )?;
    for k in stmt.query_map([asset_id], |r| r.get::<_, String>(0))? {
        derived.insert(k?);
    }
    let has = |k: &str| kinds.iter().any(|x| x == k);
    let mut out = Vec::new();
    if has("meta") && !derived.contains("meta") {
        out.push(ProcessingKind::Meta);
    }
    if has("thumb") && !derived.contains("thumb") {
        out.push(ProcessingKind::Thumb);
    }
    if has("hash") && hash_state == "pending" {
        out.push(ProcessingKind::Hash);
    }
    Ok(out)
}

/// 한 자산의 처리 실패 (메타 -> 썸네일 -> 해시 순). 파생물은 PK 접두 탐색 1회, 해시는 이미 읽은 `hash_state` 로 판단한다
/// (해시는 파생물이 아니라 `media_assets.hash_state` 이고 원인 문구를 기록하지 않아 코드는 `unreadable` 고정).
pub fn processing_failures(
    conn: &Connection,
    asset_id: i64,
    hash_state: &str,
) -> Result<Vec<ProcessingFailure>, IngestError> {
    let mut stmt = conn.prepare_cached(
        "SELECT kind, error FROM asset_derivatives
         WHERE asset_id = ?1 AND state = 'failed' AND kind IN ('meta', 'thumb') ORDER BY kind",
    )?;
    let rows = stmt.query_map([asset_id], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (kind, error) = row?;
        let kind = match kind.as_str() {
            "meta" => ProcessingKind::Meta,
            "thumb" => ProcessingKind::Thumb,
            _ => continue,
        };
        out.push(ProcessingFailure {
            kind,
            code: classify_stored(error.as_deref()),
        });
    }
    if hash_state == "failed" {
        out.push(ProcessingFailure {
            kind: ProcessingKind::Hash,
            code: ProcessingFailureCode::Unreadable,
        });
    }
    Ok(out)
}
