//! 그룹 표 질의 — SQL 상수와 트랜잭션 안에서 쓰는 보조 함수. 쓰기는 호출자(`LibraryGroups`)가 `Immediate` 트랜잭션으로 감싼다.

use rusqlite::{Connection, OptionalExtension, Transaction, params};

use super::MAX_FOLDERS;
use crate::scan::IngestError;

/// 그룹 목록 — 정렬 순서 (표가 작아 임시 정렬 허용)
pub const LIST_SQL: &str =
    "SELECT group_id, name, sort_order FROM library_groups ORDER BY sort_order, group_id";

/// 그룹 하나 — `?1` = group_id
pub const ONE_SQL: &str =
    "SELECT group_id, name, sort_order FROM library_groups WHERE group_id = ?1";

/// 모든 그룹의 연결 폴더 (제거 중 제외, 숨김 포함) — 목록 한 번에 읽는다 (그룹마다 조회하지 않는다)
pub const LINKS_SQL: &str = "SELECT gf.group_id, f.folder_id, f.volume_id, f.path_key, f.hidden
FROM library_group_folders gf
JOIN managed_folders f ON f.folder_id = gf.folder_id
WHERE f.enabled = 1
ORDER BY gf.group_id, f.folder_id";

/// 같은 이름 키의 다른 그룹 — `?1` = name_key, `?2` = 제외할 group_id (새 그룹은 -1)
pub const NAME_TAKEN_SQL: &str =
    "SELECT 1 FROM library_groups WHERE name_key = ?1 AND group_id <> ?2";

/// 폴더 하나의 자산 수 — "전체 미디어"(`scan::folders::TOTAL_COUNT_SQL`)와 같은 기준을 폴더 범위로 좁힌 것.
/// `?1` volume_id, `?2` lo, `?3` hi. 자산당 활성 위치가 1개이고 관리 폴더가 겹치지 않아 폴더별 합산이 정확하다
pub const FOLDER_COUNT_SQL: &str = "SELECT count(*) FROM file_locations l
JOIN media_assets a ON a.asset_id = l.asset_id AND a.status = 'active'
WHERE l.volume_id = ?1 AND l.detached_at IS NULL
  AND l.path_key >= ?2 AND l.path_key < ?3
  AND l.presence = 'present'";

/// 폴더 id 목록 정리 — 1 미만·500개 초과는 거부, 정렬·중복 제거
pub(super) fn clean_folder_ids(ids: &[i64]) -> Result<Vec<i64>, IngestError> {
    if ids.len() > MAX_FOLDERS || ids.iter().any(|id| *id < 1) {
        return Err(IngestError::InvalidInput("folderIds"));
    }
    let mut v = ids.to_vec();
    v.sort_unstable();
    v.dedup();
    Ok(v)
}

pub(super) fn name_taken(
    conn: &Connection,
    key: &str,
    except: Option<i64>,
) -> Result<bool, IngestError> {
    Ok(conn
        .prepare_cached(NAME_TAKEN_SQL)?
        .query_row(params![key, except.unwrap_or(-1)], |_| Ok(()))
        .optional()?
        .is_some())
}

pub(super) fn require_group(conn: &Connection, group_id: i64) -> Result<(), IngestError> {
    if super::ranges::load(conn, group_id)?.is_none() {
        return Err(IngestError::NotFound);
    }
    Ok(())
}

/// 모든 폴더가 있고 제거 중이 아닌가 (`enabled = 1`) — 아니면 `InvalidInput("folderIds")`. `ids` 는 정리된 목록
pub(super) fn verify_folders(tx: &Transaction<'_>, ids: &[i64]) -> Result<(), IngestError> {
    let json = serde_json::to_string(ids).map_err(|_| IngestError::InvalidInput("folderIds"))?;
    let n: i64 = tx.query_row(
        "SELECT count(*) FROM managed_folders
         WHERE enabled = 1 AND folder_id IN (SELECT value FROM json_each(?1))",
        [json],
        |r| r.get(0),
    )?;
    if usize::try_from(n).ok() != Some(ids.len()) {
        return Err(IngestError::InvalidInput("folderIds"));
    }
    Ok(())
}

/// 연결 전체 교체 — 같은 트랜잭션 안에서 지우고 다시 넣는다
pub(super) fn replace_links(
    tx: &Transaction<'_>,
    group_id: i64,
    ids: &[i64],
) -> Result<(), IngestError> {
    tx.execute(
        "DELETE FROM library_group_folders WHERE group_id = ?1",
        [group_id],
    )?;
    let mut stmt = tx.prepare_cached(
        "INSERT INTO library_group_folders (group_id, folder_id) VALUES (?1, ?2)",
    )?;
    for id in ids {
        stmt.execute(params![group_id, id])?;
    }
    Ok(())
}

/// UNIQUE 위반(`name_key`)은 중복 이름이다 — 앱 검사를 지나친 경우의 마지막 방어선
pub(super) fn map_unique(e: rusqlite::Error) -> IngestError {
    match &e {
        rusqlite::Error::SqliteFailure(f, _)
            if f.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE =>
        {
            IngestError::AlreadyRegistered
        }
        _ => IngestError::Sql(e),
    }
}
