//! 폴더 집합 필터 (`Filters::folder_any`, 라이브러리 그룹) — 임시 디렉터리의 실제 Tantivy 인덱스 (T-libgrp-50 ~ 52).
//! 분류: Happy (50 두 폴더만·정렬·키셋) / Boundary (51 `Some(빈)` = 결과 없음, `None` = 무제한) /
//! Business rule (52 숨김·텍스트 질의·폴더 범위와 결합, 후보 집합, 허용 집합 캐시 키)

use crate::common;

use common::{doc, indexed};
use mam_search::coordinator::{CoordRequest, Direction, SearchHandle, SortField, SortSpec};
use mam_search::search::FolderFilter;
use mam_search::{AssetDoc, FilenameStrategy, Filters};
use tempfile::tempdir;

fn creq(text: &str, filters: Filters, limit: usize) -> CoordRequest {
    CoordRequest {
        text: text.to_string(),
        strategy: FilenameStrategy::B,
        filters,
        sort: SortSpec {
            field: SortField::Name,
            descending: false,
        },
        limit,
        cursor: None,
        direction: Direction::Forward,
        at: None,
        collection_order: None,
    }
}

fn in_folder(id: u64, name: &str, folder: Option<u64>, dir_key: &str) -> AssetDoc {
    let mut d = doc(id, name);
    d.folder_id = folder;
    d.dir_key = dir_key.into();
    d
}

fn any(ids: &[u64]) -> Filters {
    Filters {
        folder_any: Some(ids.to_vec()),
        ..Default::default()
    }
}

/// 폴더 7 (루트 + a/b), 폴더 8, 폴더 9, 폴더 밖(None) 에 모두 "common" 이 들어 있다. 이름순 = id 순
fn docs() -> Vec<AssetDoc> {
    vec![
        in_folder(1, "common a1.jpg", Some(7), ""),
        in_folder(2, "common b2.jpg", Some(7), "a/b"),
        in_folder(3, "common c3.jpg", Some(8), ""),
        in_folder(4, "common d4.jpg", Some(9), ""),
        in_folder(5, "common e5.jpg", None, ""),
        in_folder(6, "common f6.jpg", Some(8), "x/y/z"),
    ]
}

/// 끝까지 정방향으로 읽은 id (순서 그대로)
fn read_all(h: &SearchHandle, mut r: CoordRequest) -> (Vec<u64>, u64) {
    let mut ids = Vec::new();
    loop {
        let page = h.search(&r).unwrap();
        let total = page.total;
        ids.extend(page.ids.iter().copied());
        match page.next_cursor {
            Some(c) => r.cursor = Some(c),
            None => return (ids, total),
        }
    }
}

#[test]
fn t_libgrp_50_folder_any_keeps_only_the_listed_folders_including_nested_dirs_in_sort_and_keyset_order()
 {
    // Arrange
    let dir = tempdir().unwrap();
    let idx = indexed(&dir, &docs());
    let h = SearchHandle::for_index(&idx);

    // Act: 탐색(텍스트 없음) — 키셋 페이지 크기 2 로 끝까지, 텍스트 질의도 같은 집합
    let (browse, total) = read_all(&h, creq("", any(&[7, 8]), 2));
    let (text, text_total) = read_all(&h, creq("common", any(&[7, 8]), 2));

    // Assert: 두 폴더(하위 디렉터리 포함)만 — 9·폴더 밖은 없다, 이름순
    assert_eq!(browse, [1, 2, 3, 6]);
    assert_eq!(total, 4);
    assert_eq!((text, text_total), (browse.clone(), 4));
    // 한 폴더만
    assert_eq!(read_all(&h, creq("", any(&[9]), 2)).0, [4]);
    // 없는 폴더 id 는 무시 — 있는 폴더만 남는다
    assert_eq!(read_all(&h, creq("", any(&[8, 999]), 2)).0, [3, 6]);
    // 역방향 커서로 읽어도 같은 순서
    let first = h.search(&creq("", any(&[7, 8]), 3)).unwrap();
    let mut back = creq("", any(&[7, 8]), 3);
    back.cursor = first.next_cursor.clone();
    let second = h.search(&back).unwrap();
    back.direction = Direction::Backward;
    back.cursor = second.prev_cursor.clone();
    assert_eq!(h.search(&back).unwrap().ids, first.ids);
    // 위치 이동
    let mut at = creq("", any(&[7, 8]), 2);
    at.at = Some(2);
    assert_eq!(h.search(&at).unwrap().ids, [3, 6]);
}

#[test]
fn t_libgrp_51_some_empty_means_no_results_and_none_means_no_limit() {
    // Arrange
    let dir = tempdir().unwrap();
    let idx = indexed(&dir, &docs());
    let h = SearchHandle::for_index(&idx);

    // Act
    let empty = h.search(&creq("", any(&[]), 10)).unwrap();
    let empty_text = h.search(&creq("common", any(&[]), 10)).unwrap();
    let unlimited = h.search(&creq("", Filters::default(), 10)).unwrap();

    // Assert
    assert!(empty.ids.is_empty() && empty.total == 0);
    assert!(empty_text.ids.is_empty() && empty_text.total == 0);
    assert_eq!(
        unlimited.ids,
        [1, 2, 3, 4, 5, 6],
        "None = 무제한 (폴더 밖 문서 포함)"
    );
    assert!(
        h.filtered_asset_ids(&any(&[])).unwrap().is_empty(),
        "후보 집합도 비어 있다"
    );
}

#[test]
fn t_libgrp_52_folder_any_combines_with_hidden_folders_text_queries_and_a_folder_scope() {
    // Arrange
    let dir = tempdir().unwrap();
    let idx = indexed(&dir, &docs());
    let h = SearchHandle::for_index(&idx);
    let ids = |f: Filters, text: &str| {
        let mut v = h.search(&creq(text, f, 50)).unwrap().ids;
        v.sort_unstable();
        v
    };

    // Act / Assert: 숨김 폴더 제외가 함께 적용된다 (이중 안전)
    let hidden_8 = Filters {
        hidden_folder_ids: vec![8],
        ..any(&[7, 8])
    };
    assert_eq!(ids(hidden_8, "common"), [1, 2]);
    // 텍스트 질의는 그룹 안에서만 찾는다
    assert_eq!(ids(any(&[7, 8]), "b2"), [2]);
    assert!(
        ids(any(&[7, 8]), "d4").is_empty(),
        "폴더 9 의 문서는 그룹 밖"
    );
    // 폴더 범위(`folder`)와는 AND — 7 의 하위 a/b 안에서 그룹 {7, 8}
    let scoped = Filters {
        folder: Some(FolderFilter {
            folder_id: 7,
            dir_key: "a/b".into(),
            recursive: true,
        }),
        ..any(&[7, 8])
    };
    assert_eq!(ids(scoped, ""), [2]);
    let disjoint = Filters {
        folder: Some(FolderFilter {
            folder_id: 9,
            dir_key: String::new(),
            recursive: true,
        }),
        ..any(&[7, 8])
    };
    assert!(
        ids(disjoint, "").is_empty(),
        "그룹 밖 폴더 범위 = 교집합 없음"
    );
    // 후보 집합(벡터 경로)도 같은 집합
    let mut cand = h.filtered_asset_ids(&any(&[7, 8])).unwrap();
    cand.sort_unstable();
    assert_eq!(cand, [1, 2, 3, 6]);
}

#[test]
fn t_libgrp_52b_folder_any_is_part_of_the_filter_fingerprints_and_the_allowed_set_cache_key() {
    // Arrange: 하이브리드 허용 집합 캐시(`src-tauri/src/allowed_cache.rs`)의 키는 `format!("{filters:?}")` 이고
    // 커서 지문(`coordinator::key::fingerprint`)도 필터 Debug 를 해시한다 — 새 필드가 Debug 에 들어가야 키가 갈린다
    let base = format!("{:?}", Filters::default());

    // Act
    let g78 = format!("{:?}", any(&[7, 8]));
    let g7 = format!("{:?}", any(&[7]));
    let empty = format!("{:?}", any(&[]));

    // Assert
    assert_ne!(base, g78);
    assert_ne!(g78, g7);
    assert_ne!(base, empty, "None 과 Some(빈) 은 다른 키");
    assert!(g78.contains("folder_any"));

    // 같은 질의라도 폴더 집합이 다르면 이전 커서는 stale 이다
    let dir = tempdir().unwrap();
    let idx = indexed(&dir, &docs());
    let h = SearchHandle::for_index(&idx);
    let page = h.search(&creq("", any(&[7, 8]), 2)).unwrap();
    let mut other = creq("", any(&[7]), 2);
    other.cursor = page.next_cursor;
    assert!(h.search(&other).is_err(), "다른 필터의 커서는 거부된다");
}
