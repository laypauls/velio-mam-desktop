//! 연결 쓰기 우선순위 (T-penrich-link-01 ~ 05) — 사용자 고정 > 보강(작성자 = 보강 플러그인) > 레거시 구성 `ref`(작성자 NULL).
//!
//! 분류: Business rule (누가 누구를 덮는가 — 모든 쌍을 양성·음성 대조로) / Boundary (같은 값 재기록은 쓰기 0, 작성자만 다르면 쓴다) /
//! Validation (unlinked ⇔ target 없음 CHECK). 실제 SQLite(V39).

use crate::common::{T0, TestDb, migrated_db};
use crate::tmdb_support::ids;
use mam_db::tmdb::MediaType;
use mam_db::tmdb::links::{
    LinkOrigin, LinkState, link_get, link_reset_user, link_set_user, link_upsert_auto,
    link_upsert_enrichment,
};
use rusqlite::Connection;

const KEY: &str = "show";
const TV: Option<(MediaType, i64)> = Some((MediaType::Tv, 1399));
const OTHER: Option<(MediaType, i64)> = Some((MediaType::Movie, 603));

type Snapshot = Option<(LinkOrigin, LinkState, Option<(MediaType, i64)>, i64)>;

struct Fx {
    db: TestDb,
    owner: (i64, i64),
    e1: i64,
    e2: i64,
}

fn fx() -> Fx {
    let db = migrated_db();
    let owner = ids(&db.conn, "app.velio.series", "series");
    let e1 = ids(&db.conn, "app.velio.tmdb", "tmdb").0;
    let e2 = ids(&db.conn, "com.example.anime", "anime").0;
    Fx { db, owner, e1, e2 }
}

fn writer(c: &Connection) -> Option<i64> {
    c.query_row(
        "SELECT enrich_plugin_ref FROM tmdb_links WHERE key_path = ?1",
        [KEY],
        |r| r.get(0),
    )
    .unwrap()
}

impl Fx {
    fn legacy(&self, state: LinkState, target: Option<(MediaType, i64)>, now: i64) -> usize {
        let (pr, vr) = self.owner;
        link_upsert_auto(&self.db.conn, pr, vr, KEY, state, target, now).unwrap()
    }

    fn enrich(
        &self,
        e: i64,
        state: LinkState,
        target: Option<(MediaType, i64)>,
        now: i64,
    ) -> usize {
        let (pr, vr) = self.owner;
        link_upsert_enrichment(&self.db.conn, e, pr, vr, KEY, state, target, now).unwrap()
    }

    fn get(&self) -> Snapshot {
        let (pr, vr) = self.owner;
        link_get(&self.db.conn, pr, vr, KEY)
            .unwrap()
            .map(|l| (l.origin, l.state, l.target, l.updated_at))
    }
}

#[test]
fn t_penrich_link_01_legacy_upsert_writes_when_absent_or_legacy_but_never_over_an_enrichment_row() {
    // Arrange + Act: 행 없음 → 쓴다, 레거시 행 → 값이 바뀌면 쓴다
    let f = fx();
    assert_eq!(f.legacy(LinkState::Linked, TV, T0), 1);
    assert_eq!(writer(&f.db.conn), None);
    assert_eq!(f.legacy(LinkState::Linked, OTHER, T0 + 1), 1);

    // Act: 보강 플러그인이 그 행을 가져간 뒤 레거시가 다른 값을 쓰려 한다
    assert_eq!(f.enrich(f.e1, LinkState::Linked, TV, T0 + 2), 1);
    let before = f.get();
    let changed = f.legacy(LinkState::Linked, OTHER, T0 + 3);
    let cleared_attempt = f.legacy(LinkState::Unlinked, None, T0 + 4);

    // Assert: 값·작성자·시각 모두 그대로
    assert_eq!((changed, cleared_attempt), (0, 0));
    assert_eq!(f.get(), before);
    assert_eq!(writer(&f.db.conn), Some(f.e1));
}

#[test]
fn t_penrich_link_02_user_pin_survives_both_automatic_writers_and_clears_the_writer() {
    // Arrange: 보강이 쓴 행 위에 사용자가 고정한다
    let f = fx();
    f.enrich(f.e1, LinkState::Linked, TV, T0);
    let (pr, vr) = f.owner;
    link_set_user(&f.db.conn, pr, vr, KEY, OTHER, T0 + 1).unwrap();
    assert_eq!(writer(&f.db.conn), None, "사용자 고정 행은 작성자가 없다");
    let pinned = f.get();

    // Act
    let by_enrich = f.enrich(f.e2, LinkState::Linked, TV, T0 + 2);
    let by_legacy = f.legacy(LinkState::Linked, TV, T0 + 3);

    // Assert: 어느 쪽도 못 덮는다
    assert_eq!((by_enrich, by_legacy), (0, 0));
    assert_eq!(f.get(), pinned);
    assert_eq!(pinned.map(|p| p.0), Some(LinkOrigin::User));

    // Act: 고정 해제 후에는 보강이 다시 쓸 수 있다
    link_reset_user(&f.db.conn, pr, vr, KEY).unwrap();
    assert_eq!(f.enrich(f.e2, LinkState::Linked, TV, T0 + 4), 1);
    assert_eq!(writer(&f.db.conn), Some(f.e2));
}

#[test]
fn t_penrich_link_03_enrichment_overwrites_a_legacy_row_and_another_enrichers_row_taking_the_writer()
 {
    // Arrange: 레거시 행
    let f = fx();
    f.legacy(LinkState::Review, TV, T0);

    // Act + Assert: 보강이 덮고 작성자를 기록한다
    assert_eq!(f.enrich(f.e1, LinkState::Linked, TV, T0 + 1), 1);
    assert_eq!(writer(&f.db.conn), Some(f.e1));
    assert_eq!(f.get().map(|g| g.1), Some(LinkState::Linked));

    // Act + Assert: 다른 보강자가 덮으면 작성자가 바뀐다 ("연결 없음" 판단도 auto unlinked 행으로 쓴다)
    assert_eq!(f.enrich(f.e2, LinkState::Unlinked, None, T0 + 2), 1);
    assert_eq!(writer(&f.db.conn), Some(f.e2));
    assert_eq!(
        f.get().map(|g| (g.1, g.2)),
        Some((LinkState::Unlinked, None))
    );
}

#[test]
fn t_penrich_link_04_same_value_and_writer_is_not_rewritten_but_a_new_writer_is() {
    // Arrange
    let f = fx();
    assert_eq!(f.enrich(f.e1, LinkState::Linked, TV, T0), 1);
    let first = f.get();

    // Act: 같은 값·같은 작성자 재기록
    let again = f.enrich(f.e1, LinkState::Linked, TV, T0 + 10);

    // Assert: 쓰기 0, 시각도 그대로
    assert_eq!(again, 0);
    assert_eq!(f.get(), first);

    // Act: 레거시가 쓴 같은 값 행을 보강이 처음 가져간다 (값 같음, 작성자 NULL → e2)
    let g = fx();
    g.legacy(LinkState::Linked, TV, T0);
    let adopted = g.enrich(g.e2, LinkState::Linked, TV, T0 + 1);

    // Assert: 작성자를 넘겨받아야 철회가 이 연결을 찾는다
    assert_eq!(adopted, 1);
    assert_eq!(writer(&g.db.conn), Some(g.e2));
}

#[test]
fn t_penrich_link_05_check_constraint_rejects_unlinked_with_a_target() {
    // Arrange
    let f = fx();
    let (pr, vr) = f.owner;

    // Act + Assert: unlinked 인데 대상이 있으면 CHECK 위반, linked 인데 대상이 없어도 같다 (양성 대조군은 위 시험)
    assert!(
        link_upsert_enrichment(&f.db.conn, f.e1, pr, vr, KEY, LinkState::Unlinked, TV, T0).is_err()
    );
    assert!(
        link_upsert_enrichment(&f.db.conn, f.e1, pr, vr, KEY, LinkState::Linked, None, T0).is_err()
    );
    assert_eq!(f.get(), None);
}
