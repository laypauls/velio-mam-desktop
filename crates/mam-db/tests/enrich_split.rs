//! 노드 소유자·메타 소유자 분리용 mam-db 보조 (T-penrich-split-01~05, T-tmdb-links-clear-01) — 작업 id touch·노드 대기자 읽기/삭제/부팅 훑기·
//! 시즌 번호(부모 아래)·시즌 끔 판정·레거시 `ref: null` 의 보강 연결 보호.
//!
//! 분류: Happy (touch·읽기·지우기) / Boundary (없는 작업 id·빈 목록·다른 부모 접두) / Business rule (보강이 쓴 연결은 레거시 clear 가 못 지운다,
//! 사용자 고정·레거시 연결의 시즌은 끄지 않는다) / Concurrency (같은 id 재호출 안전). 실제 SQLite(V39).

use crate::common::{T0, migrated_db};
use crate::enrich_db::fx;
use crate::tmdb_support::{ids, n, plan};
use mam_db::enrich_tasks::{complete, priority, touch_tasks};
use mam_db::tmdb::MediaType;
use mam_db::tmdb::links::{
    CLEAR_AUTO_SQL, LinkState, SEASONS_DISABLED_SQL, link_clear_auto, link_get,
    link_seasons_disabled, link_set_user, link_upsert_auto, link_upsert_enrichment,
};
use mam_db::tmdb::node_waiters::{
    OF_SQL, node_waiter_add, node_waiters_delete, node_waiters_of, node_waiters_ready_boot,
};
use mam_db::tmdb::refs::{SEASONS_OF_PARENT_SQL, season_ref_upsert, season_refs_of_parent};

const TV: Option<(MediaType, i64)> = Some((MediaType::Tv, 1399));

#[test]
fn t_penrich_split_01_touch_tasks_bumps_revision_by_id_and_skips_missing_ids() {
    // Arrange: 끝난 작업 A(done), 대기 작업 B(priority 60)
    let mut f = fx();
    f.touch("A", priority::BULK, T0);
    f.touch("B", priority::BULK, T0);
    let (a, b) = (f.task_id("A"), f.task_id("B"));
    f.with_tx(|tx| complete(tx, a, 1, true, T0).unwrap());
    assert_eq!(f.row("A").2, "done");

    // Act: A, B 와 없는 id 를 한꺼번에 touch
    let touched = touch_tasks(
        &f.db.conn,
        &[a, b, 987_654],
        priority::CACHE_ARRIVED,
        T0 + 5,
    )
    .unwrap();

    // Assert: 있는 두 행만 갱신, 둘 다 pending·revision +1·priority 20
    assert_eq!(touched, 2);
    let (ra, rb) = (f.row("A"), f.row("B"));
    assert_eq!((ra.0, ra.2.as_str(), ra.3), (2, "pending", 20));
    assert_eq!((rb.0, rb.2.as_str(), rb.3), (2, "pending", 20));
    // 같은 id 를 다시 불러도 안전하다 (revision 만 한 번 더 오른다)
    assert_eq!(
        touch_tasks(&f.db.conn, &[a], priority::CACHE_ARRIVED, T0 + 6).unwrap(),
        1
    );
    assert_eq!(f.row("A").0, 3);
    // 빈 목록은 아무것도 하지 않는다
    assert_eq!(
        touch_tasks(&f.db.conn, &[], priority::CACHE_ARRIVED, T0).unwrap(),
        0
    );
}

#[test]
fn t_penrich_split_01b_a_pending_task_keeps_a_more_urgent_priority() {
    // Arrange: 대기 중이고 이미 급한(10) 작업
    let mut f = fx();
    f.touch("A", priority::RESET_LINK, T0);
    let a = f.task_id("A");

    // Act: 덜 급한(20) 사유로 touch
    touch_tasks(&f.db.conn, &[a], priority::CACHE_ARRIVED, T0 + 1).unwrap();

    // Assert: 대기 중이면 더 급한 값을 유지한다
    assert_eq!(f.row("A").3, priority::RESET_LINK);
}

#[test]
fn t_penrich_split_02_node_waiters_are_read_without_deleting_then_deleted_by_task() {
    // Arrange: 작업 3개가 같은 키를 기다린다 (한 개는 다른 키)
    let mut f = fx();
    for k in ["A", "B", "C"] {
        f.touch(k, priority::BULK, T0);
    }
    let (a, b, c) = (f.task_id("A"), f.task_id("B"), f.task_id("C"));
    let e = f.e.plugin_ref;
    node_waiter_add(&f.db.conn, e, "s1:tv:x", a, T0).unwrap();
    node_waiter_add(&f.db.conn, e, "s1:tv:x", b, T0 + 7).unwrap();
    node_waiter_add(&f.db.conn, e, "d1:tv:9", c, T0).unwrap();

    // Act: 읽기 (지우지 않는다)
    let mut seen = node_waiters_of(&f.db.conn, e, "s1:tv:x", 10).unwrap();
    seen.sort_by_key(|w| w.task_id);

    // Assert
    assert_eq!(
        seen.iter()
            .map(|w| (w.task_id, w.created_at))
            .collect::<Vec<_>>(),
        vec![(a, T0), (b, T0 + 7)]
    );
    assert_eq!(n(&f.db.conn, "SELECT COUNT(*) FROM tmdb_node_waiters"), 3);
    // 한도는 존중한다
    assert_eq!(
        node_waiters_of(&f.db.conn, e, "s1:tv:x", 1).unwrap().len(),
        1
    );

    // Act: A 만 지운다
    assert_eq!(
        node_waiters_delete(&f.db.conn, e, "s1:tv:x", &[a, 424_242]).unwrap(),
        1
    );

    // Assert: B 와 다른 키의 C 는 남는다
    let left = node_waiters_of(&f.db.conn, e, "s1:tv:x", 10).unwrap();
    assert_eq!(left.iter().map(|w| w.task_id).collect::<Vec<_>>(), vec![b]);
    assert_eq!(
        node_waiters_of(&f.db.conn, e, "d1:tv:9", 10).unwrap().len(),
        1
    );
}

#[test]
fn t_penrich_split_03_boot_sweep_lists_only_keys_whose_cache_already_exists() {
    // Arrange: 키 둘을 기다리는 작업, 한 키만 캐시가 있다
    let mut f = fx();
    f.touch("A", priority::BULK, T0);
    let (e, a) = (f.e.plugin_ref, f.task_id("A"));
    node_waiter_add(&f.db.conn, e, "d1:tv:1", a, T0).unwrap();
    node_waiter_add(&f.db.conn, e, "d1:tv:2", a, T0).unwrap();
    f.db.conn
        .execute(
            "INSERT INTO tmdb_cache (plugin_ref, cache_key, kind, status, body, fetched_at, refresh_after, expires_at)
             VALUES (?1, 'd1:tv:1', 'tv', 'ok', '{}', 1, 2, 3)",
            [e],
        )
        .unwrap();

    // Act
    let ready = node_waiters_ready_boot(&f.db.conn, T0 + 100, 10).unwrap();
    let too_young = node_waiters_ready_boot(&f.db.conn, T0 - 1, 10).unwrap();

    // Assert: 캐시가 있는 키만, 정착 시각 이전 것만
    assert_eq!(ready, vec![(e, "d1:tv:1".to_owned())]);
    assert!(too_young.is_empty());
}

#[test]
fn t_penrich_split_04_season_numbers_are_listed_under_the_parent_only() {
    // Arrange: 부모 show 아래 시즌 1·2(+ 같은 번호 중복), 접두가 비슷한 다른 1단 노드 show2 의 시즌 9
    let db = migrated_db();
    let c = &db.conn;
    let (pr, vr) = ids(c, "app.velio.series", "series");
    let sep = mam_db::plugin_struct::KEY_SEP;
    for (key, season) in [
        (format!("show{sep}a"), 2),
        (format!("show{sep}b"), 1),
        (format!("show{sep}c"), 2),
        (format!("show2{sep}a"), 9),
    ] {
        season_ref_upsert(c, pr, vr, &key, season, T0).unwrap();
    }

    // Act
    let show = season_refs_of_parent(c, pr, vr, "show", 100).unwrap();
    let other = season_refs_of_parent(c, pr, vr, "show2", 100).unwrap();
    let none = season_refs_of_parent(c, pr, vr, "nope", 100).unwrap();
    let capped = season_refs_of_parent(c, pr, vr, "show", 1).unwrap();

    // Assert: 부모별 중복 제거·정렬, 접두 충돌 없음, 상한은 노드 수 기준
    assert_eq!(show, vec![1, 2]);
    assert_eq!(other, vec![9]);
    assert!(none.is_empty());
    assert_eq!(capped.len(), 1);
    // 질의 계획: PK 접두 범위, 표 훑기 없음
    let joined = plan(c, SEASONS_OF_PARENT_SQL).join(" | ");
    assert!(
        !joined.contains("SCAN") && joined.contains("PRIMARY KEY"),
        "{joined}"
    );
}

#[test]
fn t_penrich_split_05_seasons_are_disabled_only_for_enrichment_links_whose_task_says_so() {
    // Arrange: 보강 E 가 쓴 연결 + 작업(seasons 기본 1)
    let mut f = fx();
    let (pr, vr) = f.node;
    f.touch("show", priority::BULK, T0);
    let e = f.e.plugin_ref;
    link_upsert_enrichment(&f.db.conn, e, pr, vr, "show", LinkState::Linked, TV, T0).unwrap();
    assert!(
        !link_seasons_disabled(&f.db.conn, pr, vr, "show").unwrap(),
        "seasons=1 → 켜짐"
    );

    // Act: 마지막 결과가 seasons=0 으로 끝났다
    let id = f.task_id("show");
    f.with_tx(|tx| complete(tx, id, 1, false, T0 + 1).unwrap());

    // Assert: 보강이 쓴 자동 연결은 꺼짐
    assert!(link_seasons_disabled(&f.db.conn, pr, vr, "show").unwrap());
    // 사용자가 고정하면 (작성자 NULL) 다시 켜진다
    link_set_user(&f.db.conn, pr, vr, "show", TV, T0 + 2).unwrap();
    assert!(!link_seasons_disabled(&f.db.conn, pr, vr, "show").unwrap());
    // 작업이 없는 노드·연결 없는 노드는 꺼지지 않는다
    assert!(!link_seasons_disabled(&f.db.conn, pr, vr, "ghost").unwrap());
    // 질의 계획: 연결 PK + 작업 유일 인덱스
    let joined = plan(&f.db.conn, SEASONS_DISABLED_SQL).join(" | ");
    assert!(!joined.contains("SCAN"), "{joined}");
    // 읽기 질의는 노드 대기자 읽기와 같이 PK 접두를 쓴다
    let joined = plan(&f.db.conn, OF_SQL).join(" | ");
    assert!(
        !joined.contains("SCAN") && !joined.contains("TEMP B-TREE"),
        "{joined}"
    );
}

#[test]
fn t_tmdb_links_clear_01_legacy_clear_never_deletes_an_enrichment_written_link() {
    // Arrange: 같은 구성 플러그인에 레거시 자동 연결 'old' 와 보강 E 의 연결 'new', 사용자 고정 'pin'
    let db = migrated_db();
    let c = &db.conn;
    let (pr, vr) = ids(c, "app.velio.series", "series");
    let e = ids(c, "app.velio.tmdb", "tmdb").0;
    link_upsert_auto(c, pr, vr, "old", LinkState::Linked, TV, T0).unwrap();
    link_upsert_enrichment(c, e, pr, vr, "new", LinkState::Linked, TV, T0).unwrap();
    link_set_user(c, pr, vr, "pin", TV, T0).unwrap();

    // Act: 레거시 `ref: null` 이 세 노드를 모두 지우려 한다
    let cleared: Vec<usize> = ["old", "new", "pin"]
        .iter()
        .map(|k| link_clear_auto(c, pr, vr, k).unwrap())
        .collect();

    // Assert: 레거시 행만 지워지고 보강·사용자 행은 그대로
    assert_eq!(cleared, vec![1, 0, 0]);
    assert!(link_get(c, pr, vr, "old").unwrap().is_none());
    assert!(link_get(c, pr, vr, "new").unwrap().is_some());
    assert!(link_get(c, pr, vr, "pin").unwrap().is_some());
    let joined = plan(c, CLEAR_AUTO_SQL).join(" | ");
    assert!(joined.contains("PRIMARY KEY"), "{joined}");
}
