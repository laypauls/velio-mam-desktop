//! 플러그인에 알려 주는 "관리 폴더 기준 상대 경로" (`asset.get` 의 `relPath`, 명세 §4.1).
//!
//! 드라이브 문자·UNC·볼륨 레이블·`MAMData` 경로는 **절대** 포함하지 않는다. 활성 위치가 없거나 어느 관리 폴더에도 속하지 않으면
//! `None` 이다(폴더 제거 뒤 남은 고아 위치 등 — 플러그인이 null 을 처리해야 한다).

use rusqlite::{Connection, OptionalExtension};

/// 활성 위치를 포함하는 관리 폴더의 `rel_root` — 같은 볼륨 + `path_key` 범위(숨김 폴더 판정과 같은 식, `enabled` 무관).
/// 관리 폴더는 서로 겹치지 않으므로 하나뿐이지만, 방어적으로 가장 깊은 폴더를 고른다.
const LOCATION_SQL: &str = "SELECT l.rel_path, f.rel_root
 FROM file_locations l
 JOIN managed_folders f ON f.volume_id = l.volume_id
  AND (f.path_key = '' OR (l.path_key >= f.path_key || '/' AND l.path_key < f.path_key || '0'))
 WHERE l.asset_id = ?1 AND l.detached_at IS NULL
 ORDER BY length(f.path_key) DESC LIMIT 1";

/// 순수 함수 — 볼륨 기준 `rel_path` 에서 폴더 `rel_root` 의 세그먼트 수만큼 앞을 떼고 `/` 로 잇는다 (파일 이름 포함).
/// `\`·`/` 를 모두 구분자로 보며 빈 세그먼트는 무시한다. 폴더 뒤에 남는 세그먼트가 없으면 `None`.
pub fn rel_under_root(rel_path: &str, rel_root: &str) -> Option<String> {
    let segments = |s: &'_ str| -> Vec<String> {
        s.split(['/', '\\'])
            .filter(|p| !p.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let (path, root) = (segments(rel_path), segments(rel_root));
    if path.len() <= root.len() {
        return None;
    }
    Some(path[root.len()..].join("/"))
}

/// 자산의 활성 위치를 관리 폴더 기준 상대 경로로 — 활성 위치가 없거나 관리 폴더 밖이면 `None`.
pub fn folder_rel_path(conn: &Connection, asset_id: i64) -> rusqlite::Result<Option<String>> {
    let row: Option<(String, String)> = conn
        .prepare_cached(LOCATION_SQL)?
        .query_row([asset_id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    Ok(row.and_then(|(rel_path, rel_root)| rel_under_root(&rel_path, &rel_root)))
}

#[cfg(test)]
mod tests {
    //! 분류: Happy / Boundary (루트 폴더·세그먼트 부족) — 순수 함수. DB 경로는 `tests/plugin_struct_location.rs`.
    use super::*;

    #[test]
    fn t_pstruct_20a_rel_under_root_strips_the_folder_segments_and_normalizes_separators() {
        assert_eq!(
            rel_under_root("Shows\\Breaking Bad\\S01\\E03.mkv", "Shows").as_deref(),
            Some("Breaking Bad/S01/E03.mkv")
        );
        assert_eq!(rel_under_root("a/b/c.mkv", "a/b").as_deref(), Some("c.mkv"));
        assert_eq!(
            rel_under_root("x/y.mkv", "").as_deref(),
            Some("x/y.mkv"),
            "루트 폴더는 볼륨 기준 그대로"
        );
        assert_eq!(
            rel_under_root("a/b", "a/b"),
            None,
            "폴더 자신은 파일이 아니다"
        );
        assert_eq!(rel_under_root("", ""), None);
        assert_eq!(
            rel_under_root("//a//b.mkv", "a").as_deref(),
            Some("b.mkv"),
            "빈 세그먼트 무시"
        );
    }
}
