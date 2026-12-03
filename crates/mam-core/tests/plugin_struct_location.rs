//! 플러그인에 알려 주는 위치 정보 (T-pstruct-19 형제 직계 파일·상한, T-pstruct-20 관리 폴더 기준 상대 경로).
//!
//! 분류: Happy / Boundary (루트 폴더·폴더 이름 접두어·직계 2,000·훑기 50,000 경계) / Business rule (볼륨·드라이브 문자 미포함, 활성·present·active 만) /
//! Validation (폴더 밖·분리된 위치는 `None`). 실제 SQLite + 마이그레이션. 원본 파일은 만들지도 읽지도 않는다(DB 행만).

use crate::struct_env::SEnv;

use mam_core::plugin_struct::location::folder_rel_path;
use mam_core::plugin_struct::siblings::{
    MAX_DIRECT, MAX_SCANNED, asset_siblings, dir_members, dir_of, dir_siblings,
};

fn rel(e: &SEnv, asset: i64) -> Option<String> {
    e.pool
        .read(|c| Ok(folder_rel_path(c, asset)))
        .unwrap()
        .unwrap()
}

#[test]
fn t_pstruct_20_rel_path_is_relative_to_the_managed_folder_and_never_leaks_the_volume() {
    // Arrange: 관리 폴더 `Shows` (대소문자 보존 rel_root) / 중첩 폴더 `A/B` / 같은 접두어의 다른 폴더 이름
    let e = SEnv::new();
    e.folder("Shows", false, true);
    e.folder("A/B", true, false); // 숨김·등록 해제 중이어도 상대 경로는 계산한다 (enabled 무관)
    let ep = e.asset("Shows/Breaking Bad/Season 01/Breaking.Bad.S01E03.mkv");
    let win = e.asset("Shows\\Better Call Saul\\S01E01.mkv"); // 백슬래시 rel_path
    let nested = e.asset("A/B/C/d.mkv");
    let boundary = e.asset("A/BC/e.mkv"); // `A/B` 의 접두어가 같을 뿐 폴더 밖
    let outside = e.asset("Other/x.mkv");
    let detached = e.asset("Shows/gone.mkv");
    e.exec(&format!(
        "UPDATE file_locations SET detached_at = 5 WHERE asset_id = {detached}"
    ));

    // Act / Assert
    assert_eq!(
        rel(&e, ep).as_deref(),
        Some("Breaking Bad/Season 01/Breaking.Bad.S01E03.mkv")
    );
    assert_eq!(rel(&e, win).as_deref(), Some("Better Call Saul/S01E01.mkv"));
    assert_eq!(rel(&e, nested).as_deref(), Some("C/d.mkv"));
    assert_eq!(
        rel(&e, boundary),
        None,
        "폴더 이름 접두어만 같은 경로는 폴더 밖"
    );
    assert_eq!(rel(&e, outside), None, "관리 폴더 밖");
    assert_eq!(rel(&e, detached), None, "활성 위치가 없다");
    assert_eq!(rel(&e, 9_999_999), None, "없는 자산");
    for path in [rel(&e, ep), rel(&e, win), rel(&e, nested)]
        .into_iter()
        .flatten()
    {
        assert!(
            !path.contains('\\') && !path.contains(':') && !path.starts_with('/'),
            "{path}"
        );
    }
}

#[test]
fn t_pstruct_20b_a_root_managed_folder_returns_the_volume_relative_path_as_is() {
    // Arrange: 볼륨 전체를 관리 폴더로 (rel_root = '')
    let e = SEnv::new();
    e.folder("", false, true);
    let a = e.asset("Movies/x/y.mkv");
    let top = e.asset("top.mkv");

    // Act / Assert
    assert_eq!(rel(&e, a).as_deref(), Some("Movies/x/y.mkv"));
    assert_eq!(rel(&e, top).as_deref(), Some("top.mkv"));
}

/// `dir` 아래 `n` 개 파일을 한 번에 심는다 (재귀 CTE) — 파일 이름은 `<dir><prefix><asset_id>.jpg`
fn bulk(e: &SEnv, dir: &str, prefix: &str, n: usize) {
    e.exec(&format!(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {n})
         INSERT INTO media_assets (media_type, file_size, modified_at, created_at, updated_at)
         SELECT 'image', 10, 1, 1, 1 FROM n;
         INSERT INTO file_locations (asset_id, volume_id, rel_path, path_key, last_seen_at)
         SELECT asset_id, {vol}, '{dir}{prefix}' || asset_id || '.jpg', '{dir}{prefix}' || asset_id || '.jpg', 1
         FROM media_assets WHERE asset_id NOT IN (SELECT asset_id FROM file_locations);",
        vol = e.vol
    ));
}

#[test]
fn t_pstruct_19_siblings_are_the_direct_present_active_files_of_the_same_folder_in_path_order() {
    // Arrange
    let e = SEnv::new();
    let (b, a, c) = (
        e.asset("lib/s1/b.mkv"),
        e.asset("lib/s1/A.MKV"),
        e.asset("lib/s1/c.mkv"),
    );
    let _sub = e.asset("lib/s1/sub/x.mkv"); //     하위 폴더 — 직계 아님
    let _near = e.asset("lib/s10/y.mkv"); //       이름 접두어만 같은 폴더
    let missing = e.asset("lib/s1/missing.mkv");
    e.exec(&format!(
        "UPDATE file_locations SET presence = 'missing' WHERE asset_id = {missing}"
    ));
    let detached = e.asset("lib/s1/detached.mkv");
    e.exec(&format!(
        "UPDATE file_locations SET detached_at = 5 WHERE asset_id = {detached}"
    ));
    let deleted = e.asset("lib/s1/deleted.mkv");
    e.exec(&format!(
        "UPDATE media_assets SET status = 'deleted' WHERE asset_id = {deleted}"
    ));
    e.exec(&format!(
        "UPDATE media_assets SET file_size = 734003200 WHERE asset_id = {a}"
    ));
    e.exec("INSERT INTO volumes (kind, volume_key, last_seen_at) VALUES ('fixed', 'vol-b', 1)");
    e.exec(
        "INSERT INTO media_assets (media_type, file_size, modified_at, created_at, updated_at) VALUES ('video', 1, 1, 1, 1);
         INSERT INTO file_locations (asset_id, volume_id, rel_path, path_key, last_seen_at)
         VALUES (last_insert_rowid(), (SELECT volume_id FROM volumes WHERE volume_key = 'vol-b'), 'lib/s1/other.mkv', 'lib/s1/other.mkv', 1);"
    );

    // Act
    let from_b = e
        .pool
        .read(|c| Ok(asset_siblings(c, b)))
        .unwrap()
        .unwrap()
        .unwrap();

    // Assert: 자기 자신 포함, path_key 순 (`a.mkv` < `b.mkv` < `c.mkv`), 같은 볼륨·직계·present·active 만
    let names: Vec<&str> = from_b.items.iter().map(|s| s.file_name.as_str()).collect();
    assert_eq!(
        names,
        vec!["A.MKV", "b.mkv", "c.mkv"],
        "fileName 은 rel_path 의 마지막 세그먼트(대소문자 보존)"
    );
    assert_eq!(
        from_b.items.iter().map(|s| s.asset_id).collect::<Vec<_>>(),
        vec![a, b, c]
    );
    assert_eq!(from_b.items[0].size_bytes, 734_003_200);
    assert_eq!(from_b.items[0].media_type, "image");
    assert!(!from_b.truncated);
    // 활성 위치가 없으면 None
    assert!(
        e.pool
            .read(|c| Ok(asset_siblings(c, detached)))
            .unwrap()
            .unwrap()
            .is_none()
    );
    assert_eq!(dir_of("lib/s1/b.mkv"), "lib/s1/");
}

#[test]
fn t_pstruct_19b_root_folder_siblings_are_only_the_files_without_a_slash() {
    // Arrange
    let e = SEnv::new();
    let (r1, r2) = (e.asset("r1.mkv"), e.asset("r2.mkv"));
    e.asset("dir/inner.mkv");

    // Act
    let root = e
        .pool
        .read(|c| Ok(dir_siblings(c, e.vol, "")))
        .unwrap()
        .unwrap();

    // Assert
    assert_eq!(
        root.items.iter().map(|s| s.asset_id).collect::<Vec<_>>(),
        vec![r1, r2]
    );
    assert!(!root.truncated);
}

#[test]
fn t_pstruct_19c_direct_cap_2000_marks_the_folder_truncated() {
    // Arrange: 직계 1,999 개 — 상한 미만
    let e = SEnv::new();
    bulk(&e, "big/", "f", MAX_DIRECT - 1);

    // Act / Assert: 상한 미만은 잘리지 않는다
    let below = e
        .pool
        .read(|c| Ok(dir_members(c, e.vol, "big/")))
        .unwrap()
        .unwrap();
    assert_eq!(
        (below.entries.len(), below.truncated),
        (MAX_DIRECT - 1, false)
    );

    // Act: 2,000 개에 닿으면 멈추고 truncated
    bulk(&e, "big/", "g", 1);
    let at = e
        .pool
        .read(|c| Ok(dir_members(c, e.vol, "big/")))
        .unwrap()
        .unwrap();
    assert_eq!((at.entries.len(), at.truncated), (MAX_DIRECT, true));
    let info = e
        .pool
        .read(|c| Ok(dir_siblings(c, e.vol, "big/")))
        .unwrap()
        .unwrap();
    assert!(info.truncated && info.items.len() == MAX_DIRECT);
}

#[test]
fn t_pstruct_19d_scan_cap_50000_stops_a_folder_whose_subtree_is_huge() {
    // Arrange: `deep/` 직계 1개 + 하위 폴더 `deep/sub/` 에 50,001 개
    let e = SEnv::new();
    let direct = e.asset("deep/a.jpg");
    bulk(&e, "deep/sub/", "x", MAX_SCANNED + 1);

    // Act
    let got = e
        .pool
        .read(|c| Ok(dir_members(c, e.vol, "deep/")))
        .unwrap()
        .unwrap();

    // Assert: 훑기 상한에 닿아 멈췄다 — 그때까지 모은 직계는 돌려준다
    assert!(got.truncated);
    assert_eq!(
        got.entries.iter().map(|x| x.asset_id).collect::<Vec<_>>(),
        vec![direct]
    );
    // 하위 폴더 자체는 직계 5만 개 상한에 닿지 않아도 훑기 상한으로 잘린다 (정상 크기 폴더는 영향 없음)
    let small = e
        .pool
        .read(|c| Ok(dir_members(c, e.vol, "deep/sub/")))
        .unwrap()
        .unwrap();
    assert!(small.truncated, "5만 1개 직계 폴더도 상한(2,000)에 닿는다");
    assert_eq!(small.entries.len(), MAX_DIRECT);
}
