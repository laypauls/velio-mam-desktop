//! T-face-61~65 - 자동 묶기·거부·사용자 판단·병합/분리/이동 (+ 색인 동기화).
//! 분류: Business rule (임계값·거부·사용자 우선) / Boundary (1개는 인물이 아님) / Concurrency (재묶기 멱등) / 색인 동기화 (revision + outbox).

#[path = "common/ai_env.rs"]
mod ai_env;
mod common;
#[path = "common/faces_env.rs"]
mod faces_env;

use faces_env::FaceEnv;
use mam_core::faces::*;

/// 이 파일의 픽스처(같은 축 ~1 · 다른 축 ~0)는 기본값이 아니라 고정 임계값 기준이다
const GROUP_THRESHOLD: f32 = 0.50;

fn on() -> FaceEnv {
    let e = FaceEnv::new();
    e.set_enabled(true);
    e
}

fn person_count(e: &FaceEnv) -> i64 {
    e.count("SELECT COUNT(*) FROM persons")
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
fn t_face_61_unassigned_faces_group_only_when_two_or_more_match_and_new_faces_join_existing_people()
{
    // Arrange: 축 0 얼굴 2개, 축 4 얼굴 1개 (모두 아직 미분류)
    let e = on();
    let a = e.process("image", &[0]);
    let b = e.process("image", &[0]);
    let lone = e.process("image", &[4]);

    // Act
    let rep = e.hub.group_unassigned(GROUP_THRESHOLD).unwrap();

    // Assert: 2개가 새 인물, 혼자인 얼굴은 미분류로 남는다
    assert_eq!((rep.examined, rep.new_persons, rep.grouped), (3, 1, 2));
    let pid = e.person_of(e.faces_of(a)[0]).unwrap();
    assert_eq!(e.person_of(e.faces_of(b)[0]), Some(pid));
    assert_eq!(e.person_of(e.faces_of(lone)[0]), None);
    assert_eq!(person_count(&e), 1);

    // Act 2: 같은 사람의 새 얼굴은 처리 즉시 그 인물에 자동 지정 (revision + 낮은 우선순위 outbox)
    let c = e.process("image", &[0]);
    assert_eq!(e.person_of(e.faces_of(c)[0]), Some(pid));
    assert_eq!(e.outbox(c).last(), Some(&1));
    let page = e.hub.list_persons(None, None, 20).unwrap();
    assert_eq!(
        (page.items[0].face_count, page.items[0].asset_count),
        (3, 3)
    );
    assert_eq!(page.unassigned_faces, Some(1));

    // Act 3: 다시 묶어도 결과가 같다 (멱등)
    let again = e.hub.group_unassigned(GROUP_THRESHOLD).unwrap();
    assert_eq!((again.new_persons, again.joined), (0, 0));
}

#[test]
fn t_face_62_rejected_faces_never_return_to_that_person_across_regrouping() {
    // Arrange
    let e = on();
    let (assets, pid) = trio(&e, 1);
    let face = e.faces_of(assets[0])[0];

    // Act: "이 사람 아님" -> 미분류 + 거부 기록. 이후 자동 묶기를 돌리고, 같은 사람의 새 얼굴도 처리
    let out = e.hub.reject(&[face], pid).unwrap();
    let newer = e.process("image", &[1]);
    e.hub.group_unassigned(GROUP_THRESHOLD).unwrap();
    e.hub.group_unassigned(GROUP_THRESHOLD).unwrap();

    // Assert
    assert_eq!(out.faces, 1);
    assert_eq!(
        e.person_of(face),
        None,
        "거부한 얼굴은 그 인물로 되돌아가지 않는다"
    );
    assert_eq!(
        e.person_of(e.faces_of(newer)[0]),
        Some(pid),
        "다른 같은 사람 얼굴은 정상 지정"
    );
    assert_eq!(
        e.count(&format!(
            "SELECT COUNT(*) FROM face_rejects WHERE face_id = {face} AND person_id = {pid}"
        )),
        1
    );
    let page = e.hub.list_persons(None, None, 20).unwrap();
    assert_eq!(
        page.items[0].face_count, 3,
        "3명 중 1개 빠지고 새 얼굴 1개 추가"
    );
}

#[test]
fn t_face_63_user_assigned_faces_are_never_moved_by_automatic_grouping() {
    // Arrange: 축 2 인물, 축 5 인물. 축 2 얼굴 하나를 사용자가 축 5 인물로 옮겼다
    let e = on();
    let (a2, p2) = trio(&e, 2);
    let (_a5, p5) = trio(&e, 5);
    let moved = e.faces_of(a2[0])[0];
    e.hub.move_faces(&[moved], p5).unwrap();

    // Act: 새 얼굴 처리 + 반복 묶기
    e.process("image", &[2]);
    e.process("image", &[5]);
    e.hub.group_unassigned(GROUP_THRESHOLD).unwrap();
    e.hub.group_unassigned(GROUP_THRESHOLD).unwrap();

    // Assert: 사용자가 옮긴 얼굴은 코사인상 p2 에 더 가까워도 p5 에 남는다
    assert_eq!(e.person_of(moved), Some(p5));
    assert_ne!(p2, p5);
    assert_eq!(
        e.count(&format!(
            "SELECT COUNT(*) FROM faces WHERE face_id = {moved} AND assign = 'user'"
        )),
        1
    );
}

#[test]
fn t_face_64_merge_and_split_keep_face_and_asset_counts_consistent_and_reindex_in_the_same_transaction()
 {
    // Arrange: 두 인물 (자산 3개씩), 하나에 이름
    let e = on();
    let (a, pa) = trio(&e, 0);
    let (b, pb) = trio(&e, 3);
    e.hub.rename(pb, Some("  홍길동 ")).unwrap();
    let rev_before: Vec<i64> = a.iter().chain(&b).map(|id| e.revision(*id)).collect();

    // Act: pb 를 pa 로 병합 (대상에 이름이 없으니 원본의 이름을 물려받는다)
    let out = e.hub.merge(pa, &[pb, pb, pa]).unwrap();

    // Assert
    assert_eq!((out.person_id, out.faces), (Some(pa), 3));
    assert_eq!(out.assets, 3, "pb 쪽 자산만 색인 집합이 바뀐다");
    assert_eq!(person_count(&e), 1);
    let page = e.hub.list_persons(None, None, 20).unwrap();
    assert_eq!(page.items[0].name.as_deref(), Some("홍길동"));
    assert_eq!(
        (page.items[0].face_count, page.items[0].asset_count),
        (6, 6)
    );
    // 같은 트랜잭션에서 revision 이 올라가고 사용자 편집 우선순위(0) outbox 가 남는다
    for (id, before) in b.iter().zip(&rev_before[3..]) {
        assert_eq!(e.revision(*id), before + 1);
        assert_eq!(e.outbox(*id).last(), Some(&0));
    }
    for (id, before) in a.iter().zip(&rev_before[..3]) {
        assert_eq!(
            e.revision(*id),
            *before,
            "이미 pa 였던 자산은 색인할 것이 없다"
        );
    }

    // Act 2: 얼굴 2개를 새 인물로 분리
    let faces: Vec<i64> = [a[0], b[0]].iter().map(|id| e.faces_of(*id)[0]).collect();
    let split = e.hub.split(&faces).unwrap();
    let new_pid = split.person_id.unwrap();

    // Assert 2
    assert_eq!(person_count(&e), 2);
    assert!(faces.iter().all(|f| e.person_of(*f) == Some(new_pid)));
    let sizes: Vec<(i64, i64)> = e
        .hub
        .list_persons(None, None, 20)
        .unwrap()
        .items
        .iter()
        .map(|p| (p.face_count, p.asset_count))
        .collect();
    assert_eq!(sizes, vec![(4, 4), (2, 2)]);
    assert_eq!(
        e.count(&format!(
            "SELECT COUNT(*) FROM faces WHERE person_id = {new_pid} AND assign = 'user'"
        )),
        2
    );

    // Act 3: 분리했던 인물을 되돌려 합치면 빈 인물은 남지 않는다
    e.hub.merge(pa, &[new_pid]).unwrap();
    assert_eq!(person_count(&e), 1);
    assert_eq!(
        e.count("SELECT COUNT(*) FROM faces WHERE person_id IS NULL"),
        0
    );
}

#[test]
fn t_face_65_move_clears_the_reject_and_empty_people_disappear() {
    // Arrange
    let e = on();
    let (a, pa) = trio(&e, 6);
    let (_b, pb) = trio(&e, 7);
    let f = e.faces_of(a[0])[0];
    e.hub.reject(&[f], pa).unwrap();

    // Act: 사용자가 그 얼굴을 다시 pa 로 옮기면 사용자 결정이 거부를 덮는다
    e.hub.move_faces(&[f], pa).unwrap();
    // pb 의 모든 얼굴을 pa 로 옮기면 pb 는 비어 사라진다
    let all_b: Vec<i64> = e
        .hub
        .person_faces(Some(pb), None, 50)
        .unwrap()
        .items
        .iter()
        .map(|x| x.face_id)
        .collect();
    e.hub.move_faces(&all_b, pa).unwrap();

    // Assert
    assert_eq!(e.person_of(f), Some(pa));
    assert_eq!(
        e.count(&format!(
            "SELECT COUNT(*) FROM face_rejects WHERE person_id = {pa}"
        )),
        0
    );
    assert_eq!(
        e.count(&format!(
            "SELECT COUNT(*) FROM persons WHERE person_id = {pb}"
        )),
        0
    );
    assert!(matches!(
        e.hub.move_faces(&[f], pb),
        Err(FaceError::NotFound)
    ));
}
