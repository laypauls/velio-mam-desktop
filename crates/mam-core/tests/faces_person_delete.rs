//! T-face-133~135 - 인물만 삭제 (얼굴은 미분류로 풀림).
//! 분류: Happy (행 삭제·얼굴 보존·outbox) / Business rule (user 지정도 auto 로, 다른 인물 불변, 거부 기록 정리, 재묶기) / Validation (없는 id·두 번째 삭제 = NotFound).

#[path = "common/ai_env.rs"]
mod ai_env;
mod common;
#[path = "common/faces_env.rs"]
mod faces_env;

use faces_env::FaceEnv;
use mam_core::faces::*;

const GROUP_THRESHOLD: f32 = 0.50;
/// `faces::outbox::USER_PRIORITY`
const USER_PRIORITY: i64 = 0;

fn on() -> FaceEnv {
    let e = FaceEnv::new();
    e.set_enabled(true);
    e
}

/// 같은 축의 얼굴 3개(자산 3개)를 처리하고 묶는다 -> 인물 하나
fn trio(e: &FaceEnv, axis: usize) -> (Vec<i64>, i64) {
    let assets: Vec<i64> = (0..3).map(|_| e.process("image", &[axis])).collect();
    let rep = e.hub.group_unassigned(GROUP_THRESHOLD).unwrap();
    assert_eq!((rep.new_persons, rep.grouped), (1, 3), "{rep:?}");
    let pid = e.person_of(e.faces_of(assets[0])[0]).unwrap();
    (assets, pid)
}

#[test]
fn t_face_133_delete_person_releases_faces_keeps_rows_and_bumps_only_changed_assets() {
    // Arrange: 인물 둘, 한 얼굴은 사용자 지정(assign='user')
    let e = on();
    let (a, p1) = trio(&e, 1);
    let (b, p2) = trio(&e, 2);
    let f0 = e.faces_of(a[0])[0];
    e.hub.move_faces(&[f0], p1).unwrap();
    assert_eq!(
        e.count(&format!(
            "SELECT COUNT(*) FROM faces WHERE assign='user' AND person_id={p1}"
        )),
        1
    );
    let faces_total = e.count("SELECT COUNT(*) FROM faces");
    let revs: Vec<i64> = a.iter().map(|x| e.revision(*x)).collect();
    let events: Vec<usize> = a.iter().map(|x| e.outbox(*x).len()).collect();
    let b_revs: Vec<i64> = b.iter().map(|x| e.revision(*x)).collect();
    let b_events: Vec<usize> = b.iter().map(|x| e.outbox(*x).len()).collect();

    // Act
    let out = e.hub.delete_person(p1).unwrap();

    // Assert: 인물 행만 사라지고 얼굴·벡터는 그대로, 전부 미분류 + auto
    assert_eq!((out.faces, out.assets), (3, 3));
    assert_eq!(
        e.count(&format!(
            "SELECT COUNT(*) FROM persons WHERE person_id={p1}"
        )),
        0
    );
    assert_eq!(e.count("SELECT COUNT(*) FROM faces"), faces_total);
    for x in &a {
        for f in e.faces_of(*x) {
            assert_eq!(e.person_of(f), None);
        }
    }
    assert_eq!(e.count("SELECT COUNT(*) FROM faces WHERE assign='user'"), 0);
    // 같은 트랜잭션의 revision + 사용자 우선순위 outbox
    for (i, x) in a.iter().enumerate() {
        assert_eq!(e.revision(*x), revs[i] + 1);
        let ob = e.outbox(*x);
        assert_eq!(ob.len(), events[i] + 1);
        assert_eq!(*ob.last().unwrap(), USER_PRIORITY);
    }
    // 다른 인물은 그대로
    for (i, x) in b.iter().enumerate() {
        assert_eq!(e.person_of(e.faces_of(*x)[0]), Some(p2));
        assert_eq!(e.revision(*x), b_revs[i]);
        assert_eq!(e.outbox(*x).len(), b_events[i]);
    }
}

#[test]
fn t_face_134_delete_person_drops_rejects_and_released_faces_can_be_regrouped() {
    // Arrange: 한 얼굴을 "이 사람 아님"으로 거부해 face_rejects 가 있는 상태
    let e = on();
    let (a, p1) = trio(&e, 3);
    let f0 = e.faces_of(a[0])[0];
    e.hub.reject(&[f0], p1).unwrap();
    assert_eq!(e.count("SELECT COUNT(*) FROM face_rejects"), 1);

    // Act
    let out = e.hub.delete_person(p1).unwrap();

    // Assert: 풀린 얼굴 2개(거부된 얼굴은 이미 미분류), 거부 기록 제거
    assert_eq!(out.faces, 2);
    assert_eq!(e.count("SELECT COUNT(*) FROM face_rejects"), 0);
    assert_eq!(e.count("SELECT COUNT(*) FROM persons"), 0);
    // 다음 자동 묶기(커서가 한 바퀴 돌 수 있어 두 번)가 다시 하나의 인물로 묶는다
    e.hub.group_unassigned(GROUP_THRESHOLD).unwrap();
    e.hub.group_unassigned(GROUP_THRESHOLD).unwrap();
    assert_eq!(e.count("SELECT COUNT(*) FROM persons"), 1);
    assert_eq!(
        e.count("SELECT COUNT(*) FROM faces WHERE person_id IS NULL"),
        0
    );
}

#[test]
fn t_face_135_delete_unknown_or_already_deleted_person_is_not_found_and_changes_nothing() {
    // Arrange
    let e = on();
    let (a, p1) = trio(&e, 4);
    let rev = e.revision(a[0]);

    // Act / Assert: 없는 id, 잘못된 id
    assert!(matches!(
        e.hub.delete_person(9_999),
        Err(FaceError::NotFound)
    ));
    assert!(matches!(
        e.hub.delete_person(0),
        Err(FaceError::Invalid("personId"))
    ));
    assert_eq!(e.count("SELECT COUNT(*) FROM persons"), 1);
    assert_eq!(e.revision(a[0]), rev);
    // 첫 삭제 성공, 두 번째는 NotFound
    e.hub.delete_person(p1).unwrap();
    let rev_after = e.revision(a[0]);
    assert!(matches!(e.hub.delete_person(p1), Err(FaceError::NotFound)));
    assert_eq!(e.revision(a[0]), rev_after);
}
