//! 그룹 소속 범위 — 그룹에 연결된 관리 폴더를 `(volume_id, path_key 범위)` 목록으로 푼다 (명세 §3.1).
//!
//! 자산의 폴더 소속은 저장하지 않고 **활성 위치**의 경로 키 범위로 계산한다 (`mam_db::plugin_scope` 와 같은 방식).
//! 숨김(`hidden = 1`)·제거 중(`enabled = 0`) 폴더는 소속에서 뺀다 — 연결 행은 남는다.

use rusqlite::Connection;

use crate::keyrange::key_range;
use crate::scan::IngestError;

/// 그룹 소속 폴더 목록 — `?1` = group_id. 숨김·제거 중 제외, `folder_id` 순 (지문·범위 순서가 결정적이다)
pub const RANGES_SQL: &str = "SELECT f.folder_id, f.volume_id, f.path_key
FROM library_group_folders gf
JOIN managed_folders f ON f.folder_id = gf.folder_id
WHERE gf.group_id = ?1 AND f.hidden = 0 AND f.enabled = 1
ORDER BY f.folder_id";

/// 그룹 존재 확인 — `?1` = group_id
pub const EXISTS_SQL: &str = "SELECT 1 FROM library_groups WHERE group_id = ?1";

/// 관리 폴더 하나의 소속 범위 — `path_key` 가 `[lo, hi)` 안이고 같은 볼륨인 활성 위치
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FolderRange {
    pub folder_id: i64,
    pub volume_id: i64,
    pub lo: String,
    pub hi: String,
}

/// 그룹의 소속 범위 — 그룹이 없으면 `None`, 연결 0개·모두 숨김이면 `Some(빈 목록)`.
/// 지문 계산(`plugin_struct::cache`)이 쓰도록 `rusqlite::Result` 를 돌려준다.
pub(crate) fn load(conn: &Connection, group_id: i64) -> rusqlite::Result<Option<Vec<FolderRange>>> {
    let exists = conn.prepare_cached(EXISTS_SQL)?.exists([group_id])?;
    if !exists {
        return Ok(None);
    }
    let mut stmt = conn.prepare_cached(RANGES_SQL)?;
    let rows = stmt.query_map([group_id], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, String>(2)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (folder_id, volume_id, path_key) = row?;
        let (lo, hi) = key_range(&path_key);
        out.push(FolderRange {
            folder_id,
            volume_id,
            lo,
            hi,
        });
    }
    Ok(Some(out))
}

/// 그룹의 소속 범위. `None` = 그룹 없음 (호출자가 `NotFound` 로 바꾼다), `Some(빈 목록)` = 빈 결과 (오류 아님)
pub fn ranges(conn: &Connection, group_id: i64) -> Result<Option<Vec<FolderRange>>, IngestError> {
    Ok(load(conn, group_id)?)
}

/// SQL 인자용 JSON — `[[volume_id, lo, hi], ...]`. 경로는 문자열에 끼우지 않고 번호 인자로 바인딩한다
pub fn to_json(ranges: &[FolderRange]) -> String {
    let rows: Vec<(i64, &str, &str)> = ranges
        .iter()
        .map(|r| (r.volume_id, r.lo.as_str(), r.hi.as_str()))
        .collect();
    serde_json::to_string(&rows).unwrap_or_else(|_| "[]".to_owned())
}
