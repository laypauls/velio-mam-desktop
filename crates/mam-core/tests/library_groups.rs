//! 라이브러리 그룹 서비스 (V37) — CRUD·검증·폴더별 자산 수·소속 범위 (T-libgrp-10 ~ 24, 05b).
//!
//! 분류: Happy (생성·목록·수정) / Validation (이름·폴더·순열) / Boundary (빈 폴더 목록·64자·500개·볼륨 루트) /
//! Business rule (present 만 센다, 숨김·제거 중 제외, 한 폴더 두 그룹) / Concurrency (같은 이름 동시 생성) / Time (건수 캐시).
//! 실제 SQLite + 마이그레이션. 원본 파일을 열지 않는다 (위치 행만 SQL 로 심는다).

use crate::struct_env::SEnv;

use mam_core::library_groups::{LibraryGroupView, MAX_FOLDERS, store};
use mam_core::scan::IngestError;
use rusqlite::Connection;

fn names(list: &[LibraryGroupView]) -> Vec<&str> {
    list.iter().map(|g| g.name.as_str()).collect()
}

fn group_count(e: &SEnv) -> i64 {
    e.count("SELECT count(*) FROM library_groups")
}

#[test]
fn t_libgrp_10_create_then_list_keeps_order_folder_ids_asset_count_and_sort_order_is_max_plus_one()
{
    // Arrange
    let e = SEnv::new();
    let (tv, movie) = (e.folder("tv", false, true), e.folder("movie", false, true));
    e.asset_of("tv/a.mp4", "video");
    e.asset_of("tv/b.mp4", "video");
    e.asset_of("movie/x.mp4", "video");

    // Act
    let g1 = e.groups.create("TV", &[tv]).unwrap();
    let g2 = e.groups.create("영화", &[movie, tv]).unwrap();
    let list = e.groups.list().unwrap();

    // Assert: 순서·folderIds(오름차순)·assetCount
    assert_eq!(names(&list), ["TV", "영화"]);
    assert_eq!((g1.sort_order, g2.sort_order), (0, 1));
    assert_eq!(list[0].folder_ids, vec![tv]);
    assert_eq!(list[1].folder_ids, vec![tv, movie]);
    assert_eq!((list[0].asset_count, list[1].asset_count), (2, 3));
    assert_eq!(list[0], g1);

    // Act: 앞 그룹을 지워도 새 그룹은 max+1 (빈 번호를 메우지 않는다)
    e.groups.delete(g1.group_id).unwrap();
    let g3 = e.groups.create("키즈", &[]).unwrap();

    // Assert
    assert_eq!(g3.sort_order, 2);
    assert_eq!(names(&e.groups.list().unwrap()), ["영화", "키즈"]);
}

#[test]
fn t_libgrp_11_name_validation_rejects_blank_long_and_control_and_stores_trimmed() {
    // Arrange
    let e = SEnv::new();
    let bad = |r: Result<LibraryGroupView, IngestError>| {
        matches!(r, Err(IngestError::InvalidInput("name")))
    };

    // Act / Assert: 공백만·65자·제어 문자·빈 문자열
    assert!(bad(e.groups.create("   ", &[])));
    assert!(bad(e.groups.create("", &[])));
    assert!(bad(e.groups.create(&"가".repeat(65), &[])));
    assert!(bad(e.groups.create("a\tb", &[])));
    assert!(bad(e.groups.create("a\u{0}b", &[])));
    assert_eq!(group_count(&e), 0, "거부된 요청은 아무 것도 남기지 않는다");
    // 64자 허용 (경계), trim 저장
    assert!(e.groups.create(&"가".repeat(64), &[]).is_ok());
    assert_eq!(e.groups.create("  TV \n", &[]).unwrap().name, "TV");
    // 수정 경로도 같은 규칙
    let g = e.groups.create("x", &[]).unwrap().group_id;
    assert!(matches!(
        e.groups.update(g, Some("  "), None),
        Err(IngestError::InvalidInput("name"))
    ));
}

#[test]
fn t_libgrp_12_duplicate_names_by_case_or_normalization_are_rejected_but_own_case_change_is_allowed()
 {
    // Arrange
    let e = SEnv::new();
    let tv = e.groups.create("TV", &[]).unwrap().group_id;
    e.groups.create("Éclair", &[]).unwrap();
    let dup =
        |r: Result<LibraryGroupView, IngestError>| matches!(r, Err(IngestError::AlreadyRegistered));

    // Act / Assert: 대소문자 (ASCII·비 ASCII)
    assert!(dup(e.groups.create("tv", &[])));
    assert!(dup(e.groups.create("éCLAIR", &[])));
    // NFC / NFD (한글 "가")
    e.groups.create("\u{AC00}", &[]).unwrap();
    assert!(dup(e.groups.create("\u{1100}\u{1161}", &[])));
    assert_eq!(group_count(&e), 3);
    // 다른 그룹 이름으로 바꾸기는 거부, 자기 이름의 대소문자만 바꾸기는 허용
    let other = e.groups.create("Other", &[]).unwrap().group_id;
    assert!(dup(e.groups.update(other, Some("TV"), None)));
    let renamed = e.groups.update(tv, Some("Tv"), None).unwrap();
    assert_eq!(renamed.name, "Tv");
    assert!(dup(e.groups.create("TV", &[])), "바뀐 키로도 여전히 중복");
}

#[test]
fn t_libgrp_13_folder_ids_must_exist_and_be_enabled_and_within_limits_duplicates_collapse() {
    // Arrange
    let e = SEnv::new();
    let f = e.folder("tv", false, true);
    let removing = e.folder("old", true, false); // 제거 중
    let bad = |ids: &[i64]| {
        matches!(
            e.groups.create("G", ids),
            Err(IngestError::InvalidInput("folderIds"))
        )
    };

    // Act / Assert: 없는 id·제거 중·0·음수·501개
    assert!(bad(&[f, 9_999]));
    assert!(bad(&[removing]));
    assert!(bad(&[0]));
    assert!(bad(&[-1, f]));
    let many: Vec<i64> = (1..=(MAX_FOLDERS as i64 + 1)).collect();
    assert!(bad(&many));
    assert_eq!(group_count(&e), 0, "거부된 요청은 아무 것도 남기지 않는다");
    // 수정 경로도 같은 규칙 (그룹·연결은 그대로)
    let g = e.groups.create("G", &[f]).unwrap();
    assert!(matches!(
        e.groups.update(g.group_id, None, Some(&[removing])),
        Err(IngestError::InvalidInput("folderIds"))
    ));
    assert_eq!(e.groups.get(g.group_id).unwrap().folder_ids, vec![f]);
    // 중복 id 는 제거한 뒤 성공
    let dup = e.groups.create("D", &[f, f, f]).unwrap();
    assert_eq!(dup.folder_ids, vec![f]);
    // 제거 중 폴더에 이미 걸려 있던 연결은 목록에서 빠진다 (연결 행은 CASCADE 로 사라질 때까지 남는다)
    e.exec(&format!(
        "UPDATE managed_folders SET enabled = 0, hidden = 1 WHERE folder_id = {f}"
    ));
    assert!(e.groups.get(g.group_id).unwrap().folder_ids.is_empty());
}

#[test]
fn t_libgrp_14_an_empty_folder_list_is_allowed_and_counts_zero() {
    // Arrange
    let e = SEnv::new();
    e.folder("tv", false, true);
    e.asset("tv/a.jpg");

    // Act
    let g = e.groups.create("빈 그룹", &[]).unwrap();

    // Assert
    assert!(g.folder_ids.is_empty());
    assert_eq!(g.asset_count, 0);
    assert_eq!(e.groups.ranges(g.group_id).unwrap(), Some(vec![]));
}

#[test]
fn t_libgrp_15_update_name_only_folders_only_both_and_noop_replace_all_folders() {
    // Arrange
    let e = SEnv::new();
    let (a, b, c) = (
        e.folder("a", false, true),
        e.folder("b", false, true),
        e.folder("c", false, true),
    );
    let g = e.groups.create("G", &[a, b]).unwrap().group_id;

    // Act / Assert: 이름만 — 폴더 유지
    let v = e.groups.update(g, Some("H"), None).unwrap();
    assert_eq!((v.name.as_str(), v.folder_ids.clone()), ("H", vec![a, b]));
    // 폴더만 — 전체 교체 (a 빠지고 c 들어옴), 이름 유지
    let v = e.groups.update(g, None, Some(&[c, b])).unwrap();
    assert_eq!((v.name.as_str(), v.folder_ids.clone()), ("H", vec![b, c]));
    // 둘 다
    let v = e.groups.update(g, Some("I"), Some(&[a])).unwrap();
    assert_eq!((v.name.as_str(), v.folder_ids.clone()), ("I", vec![a]));
    // 빈 목록으로 교체 = 연결 해제
    let v = e.groups.update(g, None, Some(&[])).unwrap();
    assert!(v.folder_ids.is_empty());
    // no-op (둘 다 생략) — 현재 값
    let before = e.groups.get(g).unwrap();
    assert_eq!(e.groups.update(g, None, None).unwrap(), before);
    // 이름·순서 외 표는 그대로
    assert_eq!(e.count("SELECT count(*) FROM library_group_folders"), 0);
}

#[test]
fn t_libgrp_16_update_and_delete_of_a_missing_group_are_not_found_and_delete_keeps_others() {
    // Arrange
    let e = SEnv::new();
    let f = e.folder("a", false, true);
    let keep = e.groups.create("Keep", &[f]).unwrap().group_id;

    // Act / Assert
    assert!(matches!(
        e.groups.update(999, Some("x"), None),
        Err(IngestError::NotFound)
    ));
    assert!(matches!(
        e.groups.update(999, None, Some(&[f])),
        Err(IngestError::NotFound)
    ));
    assert!(matches!(
        e.groups.update(999, None, None),
        Err(IngestError::NotFound)
    ));
    assert!(matches!(e.groups.delete(999), Err(IngestError::NotFound)));
    assert!(matches!(e.groups.get(999), Err(IngestError::NotFound)));
    // 삭제는 그 그룹과 연결만 — 폴더·다른 그룹은 그대로, 두 번째 삭제는 NotFound
    let gone = e.groups.create("Gone", &[f]).unwrap().group_id;
    e.groups.delete(gone).unwrap();
    assert!(matches!(e.groups.delete(gone), Err(IngestError::NotFound)));
    assert_eq!(e.groups.get(keep).unwrap().folder_ids, vec![f]);
    assert_eq!(e.count("SELECT count(*) FROM managed_folders"), 1);
}

#[test]
fn t_libgrp_17_reorder_requires_a_permutation_of_all_groups_and_renumbers_from_zero() {
    // Arrange
    let e = SEnv::new();
    let ids: Vec<i64> = ["A", "B", "C"]
        .iter()
        .map(|n| e.groups.create(n, &[]).unwrap().group_id)
        .collect();
    let bad = |v: &[i64]| {
        matches!(
            e.groups.reorder(v),
            Err(IngestError::InvalidInput("groupIds"))
        )
    };

    // Act / Assert: 순열이 아니면 거부 (빠짐·중복·낯선 id·빈 목록) — 순서는 그대로
    assert!(bad(&[ids[0], ids[1]]));
    assert!(bad(&[ids[0], ids[0], ids[1]]));
    assert!(bad(&[ids[0], ids[1], 999]));
    assert!(bad(&[]));
    assert_eq!(names(&e.groups.list().unwrap()), ["A", "B", "C"]);
    // 정상: 0..n 으로 다시 매긴다
    e.groups.reorder(&[ids[2], ids[0], ids[1]]).unwrap();
    let list = e.groups.list().unwrap();
    assert_eq!(names(&list), ["C", "A", "B"]);
    assert_eq!(
        list.iter().map(|g| g.sort_order).collect::<Vec<_>>(),
        [0, 1, 2]
    );
    // 그룹 0개에서 빈 순열은 허용
    let empty = SEnv::new();
    assert!(empty.groups.reorder(&[]).is_ok());
}

#[test]
fn t_libgrp_18_concurrent_creates_of_the_same_name_succeed_exactly_once() {
    // Arrange
    let e = SEnv::new();
    let barrier = std::sync::Barrier::new(4);

    // Act
    let results: Vec<Result<LibraryGroupView, IngestError>> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..4)
            .map(|i| {
                let (groups, barrier) = (&e.groups, &barrier);
                s.spawn(move || {
                    barrier.wait();
                    groups.create(if i % 2 == 0 { "TV" } else { "tv" }, &[])
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });

    // Assert
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|r| matches!(r, Err(IngestError::AlreadyRegistered)))
            .count(),
        3
    );
    assert_eq!(group_count(&e), 1);
}

#[test]
fn t_libgrp_20_asset_count_counts_only_present_active_attached_assets_outside_hidden_folders() {
    // Arrange: tv 에 present 3 + missing 1 + detached 1 + superseded 1, hid(숨김)에 present 2
    let e = SEnv::new();
    let tv = e.folder("tv", false, true);
    let hid = e.folder("hid", true, true);
    for n in ["a", "b", "c"] {
        e.asset_of(&format!("tv/{n}.mp4"), "video");
    }
    e.asset_of("tv/missing.mp4", "video");
    e.asset_of("tv/detached.mp4", "video");
    let superseded = e.asset_of("tv/old.mp4", "video");
    e.asset_of("hid/x.mp4", "video");
    e.asset_of("hid/y.mp4", "video");
    e.exec("UPDATE file_locations SET presence = 'missing' WHERE rel_path = 'tv/missing.mp4'");
    e.exec("UPDATE file_locations SET detached_at = 5 WHERE rel_path = 'tv/detached.mp4'");
    e.exec(&format!(
        "UPDATE media_assets SET status = 'superseded' WHERE asset_id = {superseded}"
    ));

    // Act
    let g = e.groups.create("G", &[tv, hid]).unwrap();

    // Assert: 숨김 폴더는 건수에서 빠지지만 연결(folderIds)은 유지된다
    assert_eq!(g.asset_count, 3);
    assert_eq!(g.folder_ids, vec![tv, hid]);
    // 숨김 해제 → 두 폴더 합산 (폴더 비중첩이라 단순 합)
    e.set_hidden(hid, false);
    assert_eq!(e.groups.get(g.group_id).unwrap().asset_count, 5);
}

#[test]
fn t_libgrp_20b_a_volume_root_folder_counts_the_whole_volume() {
    // Arrange: 루트('') 폴더 하나
    let e = SEnv::new();
    let root = e.folder("", false, true);
    e.asset("a.jpg");
    e.asset("deep/er/b.jpg");

    // Act
    let g = e.groups.create("전체", &[root]).unwrap();

    // Assert
    assert_eq!(g.asset_count, 2);
    let ranges = e.groups.ranges(g.group_id).unwrap().unwrap();
    assert_eq!(
        (ranges[0].lo.as_str(), ranges[0].hi.as_str()),
        ("", "\u{10FFFF}")
    );
}

#[test]
fn t_libgrp_21_a_folder_in_two_groups_counts_the_same_and_duplicate_files_in_two_folders_land_in_both()
 {
    // Arrange: 같은 내용의 파일이 두 폴더에 (서로 다른 자산)
    let e = SEnv::new();
    let (f1, f2) = (e.folder("one", false, true), e.folder("two", false, true));
    e.asset("one/same.jpg");
    e.asset("two/same.jpg");
    e.asset("one/only.jpg");

    // Act
    let g_a = e.groups.create("A", &[f1]).unwrap();
    let g_b = e.groups.create("B", &[f1, f2]).unwrap();
    let g_c = e.groups.create("C", &[f2]).unwrap();

    // Assert: 한 폴더가 두 그룹에 — 양쪽 같은 건수 기여
    assert_eq!(g_a.asset_count, 2);
    assert_eq!(g_b.asset_count, 3);
    assert_eq!(g_c.asset_count, 1);
    // 목록으로 읽어도 같다 (같은 폴더 범위는 캐시에서 한 번만 센다)
    assert_eq!(
        e.groups
            .list()
            .unwrap()
            .iter()
            .map(|g| g.asset_count)
            .collect::<Vec<_>>(),
        [2, 3, 1]
    );
}

#[test]
fn t_libgrp_22_folder_counts_are_cached_until_an_outbox_event_or_a_hide_toggle() {
    // Arrange
    let e = SEnv::new();
    let f = e.folder("tv", false, true);
    e.asset("tv/a.jpg");
    let g = e.groups.create("G", &[f]).unwrap().group_id;
    assert_eq!(e.groups.get(g).unwrap().asset_count, 1);

    // Act 1: outbox 이벤트 없이 위치가 늘어도 도장이 같아 캐시 적중 (실제 코드는 위치 추가마다 이벤트를 남긴다)
    e.asset("tv/b.jpg");
    // Assert 1
    assert_eq!(e.groups.get(g).unwrap().asset_count, 1, "변화 없으면 적중");

    // Act 2: 이벤트가 생기면 갱신
    e.bump_outbox();
    // Assert 2
    assert_eq!(e.groups.get(g).unwrap().asset_count, 2);

    // Act 3: 숨김 토글 — 숨김이면 소속에서 빠지고 해제하면 돌아온다 (캐시가 숨김 상태를 가리지 않는다)
    e.set_hidden(f, true);
    assert_eq!(e.groups.get(g).unwrap().asset_count, 0);
    e.set_hidden(f, false);
    assert_eq!(e.groups.get(g).unwrap().asset_count, 2);
    // 위치 추가 + 이벤트 → 다시 갱신
    e.asset("tv/c.jpg");
    e.bump_outbox();
    assert_eq!(e.groups.get(g).unwrap().asset_count, 3);
}

#[test]
fn t_libgrp_23_ranges_return_none_for_missing_groups_skip_hidden_and_removing_folders_and_sort_by_folder()
 {
    // Arrange
    let e = SEnv::new();
    let a = e.folder("a/b", false, true);
    let hidden = e.folder("h", true, true);
    let removing = e.folder("r", true, false);
    let z = e.folder("z", false, true);
    let g = e.grp("G", &[z, a, hidden]);
    // 제거 중 폴더에 건 연결 (제거가 시작되기 전에 걸려 있던 것) 을 SQL 로 심는다
    e.exec(&format!(
        "INSERT INTO library_group_folders (group_id, folder_id) VALUES ({g}, {removing})"
    ));

    // Act
    let none = e.groups.ranges(999).unwrap();
    let ranges = e.groups.ranges(g).unwrap().unwrap();

    // Assert: 없는 그룹 None, 숨김·제거 중 제외, folder_id 순, 범위 = key_range(path_key)
    assert!(none.is_none());
    assert_eq!(
        ranges.iter().map(|r| r.folder_id).collect::<Vec<_>>(),
        [a, z]
    );
    assert_eq!(
        (ranges[0].lo.as_str(), ranges[0].hi.as_str()),
        ("a/b/", "a/b0")
    );
    assert_eq!((ranges[1].lo.as_str(), ranges[1].hi.as_str()), ("z/", "z0"));
    // 모두 숨김 → 빈 범위 (오류 아님)
    e.set_hidden(a, true);
    e.set_hidden(z, true);
    assert_eq!(e.groups.ranges(g).unwrap(), Some(vec![]));
}

#[test]
fn t_libgrp_24_asset_count_of_a_group_with_every_folder_equals_the_default_total() {
    // Arrange: 폴더 둘(하나는 숨김) + 여러 상태의 자산 — 기본 필터 total = "전체 미디어"(TOTAL_COUNT_SQL)
    let e = SEnv::new();
    let (tv, movie, hid) = (
        e.folder("tv", false, true),
        e.folder("movie", false, true),
        e.folder("hid", true, true),
    );
    for p in ["tv/a.mp4", "tv/b.mp4", "movie/c.mp4", "hid/d.mp4"] {
        e.asset_of(p, "video");
    }
    e.asset("movie/p.jpg");
    e.asset_of("tv/gone.mp4", "video");
    e.exec("UPDATE file_locations SET presence = 'missing' WHERE rel_path = 'tv/gone.mp4'");
    let total_sql = mam_core::userdata::COUNT_SQLS[1];

    // Act
    let g = e.groups.create("전체", &[tv, movie, hid]).unwrap();

    // Assert
    assert_eq!(g.asset_count, e.count(total_sql));
    assert_eq!(g.asset_count, 4);
}

/// 위치 매개변수 `?N` 의 최대 N 만큼 값을 묶어 EXPLAIN QUERY PLAN 상세를 모은다
fn plan(c: &Connection, sql: &str) -> Vec<String> {
    let binds = (1..=16)
        .rev()
        .find(|n| sql.contains(&format!("?{n}")))
        .unwrap_or(0);
    let mut stmt = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
    stmt.query_map(
        rusqlite::params_from_iter(std::iter::repeat_n(1i64, binds)),
        |r| r.get::<_, String>(3),
    )
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

#[test]
fn t_libgrp_05b_the_real_group_queries_use_indexes_without_full_scans() {
    // Arrange
    let e = SEnv::new();
    e.folder("tv", false, true);
    let has = |l: &[String], n: &str| l.iter().any(|x| x.contains(n));
    let plans: Vec<(&str, Vec<String>)> = e
        .pool
        .read(|c| {
            Ok([
                ("ranges", mam_core::library_groups::ranges::RANGES_SQL),
                ("count", store::FOLDER_COUNT_SQL),
                ("name_taken", store::NAME_TAKEN_SQL),
                ("list", store::LIST_SQL),
                ("links", store::LINKS_SQL),
            ]
            .map(|(n, sql)| (n, plan(c, sql)))
            .to_vec())
        })
        .unwrap();
    let get = |n: &str| plans.iter().find(|(x, _)| *x == n).map(|(_, p)| p).unwrap();

    // Assert: 명세 §2.4
    let ranges = get("ranges");
    assert!(
        has(ranges, "SEARCH gf USING PRIMARY KEY (group_id=?)"),
        "{ranges:?}"
    );
    assert!(
        has(ranges, "SEARCH f USING INTEGER PRIMARY KEY"),
        "{ranges:?}"
    );
    assert!(!has(ranges, "SCAN f"), "{ranges:?}");
    let count = get("count");
    assert!(
        has(
            count,
            "SEARCH l USING INDEX uq_file_locations_active_path (volume_id=? AND path_key>? AND path_key<?)"
        ),
        "{count:?}"
    );
    assert!(
        has(count, "SEARCH a USING INTEGER PRIMARY KEY"),
        "{count:?}"
    );
    assert!(!has(count, "SCAN l"), "{count:?}");
    let taken = get("name_taken");
    assert!(
        has(
            taken,
            "SEARCH library_groups USING COVERING INDEX sqlite_autoindex_library_groups_1 (name_key=?)"
        ),
        "{taken:?}"
    );
    assert!(!has(taken, "SCAN"), "{taken:?}");
    // 목록·연결은 표가 작아 훑기·임시 정렬 허용 — 그러나 연결 조회는 폴더를 PK 로 찾는다
    assert!(has(get("list"), "SCAN library_groups"));
    assert!(
        has(get("links"), "SEARCH f USING INTEGER PRIMARY KEY"),
        "{:?}",
        get("links")
    );
    assert!(!has(get("links"), "SCAN f"), "{:?}", get("links"));
}

#[test]
fn t_libgrp_23b_query_service_group_folder_ids_follow_ranges() {
    // Arrange
    let e = SEnv::new();
    let (a, b, h) = (
        e.folder("a", false, true),
        e.folder("b", false, true),
        e.folder("h", true, true),
    );
    let g = e.grp("G", &[b, a, h]);
    let q = mam_core::query::QueryService::new(
        std::sync::Arc::clone(&e.pool),
        std::sync::Arc::new(crate::common::env::AtomicClock::new()),
    );

    // Act / Assert: 숨김 제외, 오름차순 / 없는 그룹 NotFound / 연결 0개는 빈 목록
    assert_eq!(q.group_folder_ids(g).unwrap(), vec![a as u64, b as u64]);
    assert!(matches!(
        q.group_folder_ids(999),
        Err(IngestError::NotFound)
    ));
    assert!(q.group_folder_ids(e.grp("빈", &[])).unwrap().is_empty());
}
