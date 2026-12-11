//! 같은 폴더의 직계 파일 (`asset.siblings`·형제 재처리, 명세 §4.2).
//!
//! 알고리즘: ① 폴더 키 `dir` = 활성 위치 `path_key` 의 마지막 `/` 까지(루트 직속은 `''`) ② `uq_file_locations_active_path` 범위 SEARCH
//! (`path_key >= dir AND path_key < dir[..len-1] + '0'`, 루트는 상한 없음) ③ `dir` 뒤에 `/` 가 더 없는 행만 직계로 받는다 —
//! 직계 [`MAX_DIRECT`] 개 또는 훑은 행 [`MAX_SCANNED`] 개에 닿으면 멈추고 `truncated` ④ 자산 정보는 한 번의 조회로 얻어 활성만 남긴다.

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, params, params_from_iter};

/// 직계 파일 상한 — 닿으면 `truncated`
pub const MAX_DIRECT: usize = 2_000;
/// 훑는 행 상한 (하위 트리가 큰 폴더의 비용 상한) — 닿으면 `truncated`
pub const MAX_SCANNED: usize = 50_000;

/// 직계 파일 한 개 (정렬: `path_key` 순)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    pub asset_id: i64,
    pub path_key: String,
    pub rel_path: String,
}

/// [`dir_members`] 결과 — 활성 위치·`presence = 'present'` 인 직계 파일 (자산 상태는 아직 거르지 않았다)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirMembers {
    pub entries: Vec<DirEntry>,
    pub truncated: bool,
}

/// 형제 한 개 — `asset.siblings` 항목
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sibling {
    pub asset_id: i64,
    /// `rel_path` 의 마지막 세그먼트
    pub file_name: String,
    pub size_bytes: i64,
    pub media_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Siblings {
    pub items: Vec<Sibling>,
    pub truncated: bool,
}

/// `path_key` 의 폴더 키 — 마지막 `/` 까지 (그 뒤는 파일 이름). 루트 직속 파일은 `''`.
pub fn dir_of(path_key: &str) -> &str {
    path_key.rfind('/').map_or("", |i| &path_key[..=i])
}

const RANGE_SQL: &str = "SELECT asset_id, path_key, rel_path, presence FROM file_locations
 WHERE volume_id = ?1 AND detached_at IS NULL AND path_key >= ?2 AND path_key < ?3 ORDER BY path_key";
const ROOT_SQL: &str = "SELECT asset_id, path_key, rel_path, presence FROM file_locations
 WHERE volume_id = ?1 AND detached_at IS NULL AND path_key >= ?2 ORDER BY path_key";

/// 폴더 `(volume_id, dir)` 의 직계 파일 — 상한은 [`MAX_DIRECT`]·[`MAX_SCANNED`]
pub fn dir_members(conn: &Connection, volume_id: i64, dir: &str) -> rusqlite::Result<DirMembers> {
    dir_members_with(conn, volume_id, dir, MAX_DIRECT, MAX_SCANNED)
}

/// [`dir_members`] 의 상한 지정판 (시험이 작은 값으로 경계를 확인한다)
pub fn dir_members_with(
    conn: &Connection,
    volume_id: i64,
    dir: &str,
    max_direct: usize,
    max_scanned: usize,
) -> rusqlite::Result<DirMembers> {
    let mut entries = Vec::new();
    let mut scanned = 0usize;
    let mut truncated = false;
    let upper = (!dir.is_empty()).then(|| format!("{}0", &dir[..dir.len() - 1]));
    let mut stmt = conn.prepare_cached(if upper.is_some() { RANGE_SQL } else { ROOT_SQL })?;
    let mut rows = match &upper {
        Some(hi) => stmt.query(params![volume_id, dir, hi])?,
        None => stmt.query(params![volume_id, dir])?,
    };
    while let Some(r) = rows.next()? {
        scanned += 1;
        let path_key: String = r.get(1)?;
        let direct = path_key.len() > dir.len() && !path_key[dir.len()..].contains('/');
        if direct && r.get::<_, String>(3)? == "present" {
            entries.push(DirEntry {
                asset_id: r.get(0)?,
                path_key,
                rel_path: r.get(2)?,
            });
            if entries.len() >= max_direct {
                truncated = true;
                break;
            }
        }
        if scanned >= max_scanned {
            truncated = true;
            break;
        }
    }
    Ok(DirMembers { entries, truncated })
}

/// 폴더의 형제(자기 자신 포함) — 직계 파일 중 활성 자산만. `fileName` 은 `rel_path` 의 마지막 세그먼트.
pub fn dir_siblings(conn: &Connection, volume_id: i64, dir: &str) -> rusqlite::Result<Siblings> {
    let members = dir_members(conn, volume_id, dir)?;
    let info = asset_info(conn, &members.entries)?;
    let items = members
        .entries
        .iter()
        .filter_map(|e| {
            let (size, media_type) = info.get(&e.asset_id)?;
            Some(Sibling {
                asset_id: e.asset_id,
                file_name: e
                    .rel_path
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or_default()
                    .to_owned(),
                size_bytes: *size,
                media_type: media_type.clone(),
            })
        })
        .collect();
    Ok(Siblings {
        items,
        truncated: members.truncated,
    })
}

/// 자산의 활성 위치와 같은 폴더의 형제 — 활성 위치가 없으면 `None`
pub fn asset_siblings(conn: &Connection, asset_id: i64) -> rusqlite::Result<Option<Siblings>> {
    let loc: Option<(i64, String)> = conn
        .prepare_cached(
            "SELECT volume_id, path_key FROM file_locations WHERE asset_id = ?1 AND detached_at IS NULL",
        )?
        .query_row([asset_id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    match loc {
        Some((volume_id, path_key)) => dir_siblings(conn, volume_id, dir_of(&path_key)).map(Some),
        None => Ok(None),
    }
}

/// 활성 자산의 `(file_size, media_type)` — 한 번의 조회 (직계 ≤ 2,000 이라 변수 한도 안에서 청크로 나눈다)
fn asset_info(
    conn: &Connection,
    entries: &[DirEntry],
) -> rusqlite::Result<HashMap<i64, (i64, String)>> {
    let mut out = HashMap::with_capacity(entries.len());
    for chunk in entries.chunks(500) {
        let marks = vec!["?"; chunk.len()].join(",");
        let mut stmt = conn.prepare(&format!(
            "SELECT asset_id, file_size, media_type FROM media_assets
             WHERE status = 'active' AND asset_id IN ({marks})"
        ))?;
        let rows = stmt.query_map(params_from_iter(chunk.iter().map(|e| e.asset_id)), |r| {
            Ok((
                r.get::<_, i64>(0)?,
                (r.get::<_, i64>(1)?, r.get::<_, String>(2)?),
            ))
        })?;
        for row in rows {
            let (id, info) = row?;
            out.insert(id, info);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    //! 분류: Happy / Boundary (루트 직속·UNC 접두)
    use super::dir_of;

    #[test]
    fn t_pstruct_19a_dir_of_keeps_everything_up_to_the_last_slash() {
        assert_eq!(dir_of("a/b/c.mkv"), "a/b/");
        assert_eq!(dir_of("c.mkv"), "");
        assert_eq!(dir_of("//server/share/x.mkv"), "//server/share/");
    }
}
