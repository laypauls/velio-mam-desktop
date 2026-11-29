//! T-face-66~68 - 이름·입력 검증·조회 페이지.
//! 분류: Validation (이름·id·개수) / Boundary (keyset·limit) / 색인 동기화 (이름 변경은 revision 없음).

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
fn t_face_66_rename_validates_and_never_touches_the_search_index() {
    // Arrange
    let e = on();
    let (a, pid) = trio(&e, 1);
    let rev = e.revision(a[0]);
    let events = e.outbox(a[0]).len();

    // Act / Assert: 이름 지정·삭제
    e.hub.rename(pid, Some("Alice")).unwrap();
    assert_eq!(
        e.hub
            .list_persons(Some("lic"), None, 10)
            .unwrap()
            .items
            .len(),
        1
    );
    assert_eq!(
        e.hub
            .list_persons(Some("zzz"), None, 10)
            .unwrap()
            .items
            .len(),
        0
    );
    assert_eq!(
        e.hub
            .list_persons(Some("100%_"), None, 10)
            .unwrap()
            .items
            .len(),
        0,
        "LIKE 와일드카드는 이스케이프"
    );
    e.hub.rename(pid, Some("   ")).unwrap();
    assert_eq!(
        e.hub.list_persons(None, None, 10).unwrap().items[0].name,
        None
    );
    // 검증 실패 경로
    assert!(matches!(
        e.hub.rename(pid, Some(&"가".repeat(101))),
        Err(FaceError::Invalid("name"))
    ));
    assert!(matches!(
        e.hub.rename(pid, Some("a\u{7}b")),
        Err(FaceError::Invalid("name"))
    ));
    assert!(matches!(
        e.hub.rename(9999, Some("x")),
        Err(FaceError::NotFound)
    ));
    // 이름은 색인과 무관하다 — revision·outbox 불변
    assert_eq!(e.revision(a[0]), rev);
    assert_eq!(e.outbox(a[0]).len(), events);
}

#[test]
fn t_face_67_edit_inputs_are_validated_and_failures_change_nothing() {
    // Arrange
    let e = on();
    let (a, pid) = trio(&e, 2);
    let f = e.faces_of(a[0])[0];
    let before = e.count("SELECT COUNT(*) FROM faces WHERE person_id IS NOT NULL");

    // Act / Assert
    assert!(matches!(
        e.hub.split(&[]),
        Err(FaceError::Invalid("faceIds"))
    ));
    assert!(matches!(
        e.hub.split(&[f, 424_242]),
        Err(FaceError::NotFound)
    ));
    assert!(matches!(
        e.hub.split(&[-1]),
        Err(FaceError::Invalid("faceIds"))
    ));
    assert!(matches!(
        e.hub.merge(pid, &[]),
        Err(FaceError::Invalid("sourceIds"))
    ));
    assert!(matches!(
        e.hub.merge(pid, &[pid]),
        Err(FaceError::Invalid("sourceIds"))
    ));
    assert!(matches!(e.hub.merge(pid, &[777]), Err(FaceError::NotFound)));
    assert!(matches!(e.hub.reject(&[f], 777), Err(FaceError::NotFound)));
    let many: Vec<i64> = (1..=(MAX_FACE_IDS as i64 + 1)).collect();
    assert!(matches!(
        e.hub.split(&many),
        Err(FaceError::Invalid("faceIds"))
    ));
    assert_eq!(
        e.count("SELECT COUNT(*) FROM faces WHERE person_id IS NOT NULL"),
        before
    );
    assert_eq!(person_count(&e), 1);
}

#[test]
fn t_face_68_queries_page_by_keyset_and_asset_faces_carry_the_person_name() {
    // Arrange: 인물 3명 (자산 수 3, 2, 2)
    let e = on();
    let (_a, p0) = trio(&e, 0);
    for axis in [3usize, 6] {
        let x = e.process("image", &[axis]);
        let y = e.process("image", &[axis]);
        e.hub.group_unassigned(GROUP_THRESHOLD).unwrap();
        assert!(e.person_of(e.faces_of(x)[0]).is_some() && e.person_of(e.faces_of(y)[0]).is_some());
    }
    e.hub.rename(p0, Some("가나다")).unwrap();

    // Act
    let first = e.hub.list_persons(None, None, 2).unwrap();
    let second = e.hub.list_persons(None, first.next_cursor, 2).unwrap();
    let faces = e.hub.person_faces(Some(p0), None, 2).unwrap();
    let rest = e.hub.person_faces(Some(p0), faces.next_after, 2).unwrap();
    let detail = e.hub.asset_faces(faces.items[0].asset_id).unwrap();

    // Assert: 자산 수 내림차순, 중복·누락 없는 페이지, 다음 페이지에는 미분류 수를 다시 세지 않는다
    assert_eq!(first.items.len(), 2);
    assert_eq!(first.items[0].person_id, p0);
    assert!(first.unassigned_faces.is_some() && second.unassigned_faces.is_none());
    assert_eq!(second.items.len(), 1);
    assert!(second.next_cursor.is_none());
    assert_eq!(
        (faces.items.len(), rest.items.len(), rest.next_after),
        (2, 1, None)
    );
    assert_eq!(detail[0].person_name.as_deref(), Some("가나다"));
    // IPC 계약: 얼굴 필드가 평평하게(flatten) 나오고 camelCase 다
    let json = serde_json::to_value(&detail[0]).unwrap();
    for key in [
        "faceId",
        "assetId",
        "frameMs",
        "bbox",
        "personId",
        "assign",
        "quality",
        "personName",
    ] {
        assert!(json.get(key).is_some(), "{key}");
    }
    assert!(first.items[0].cover_asset_id.is_some());
    assert_eq!(
        e.hub.list_persons(None, None, 0).unwrap().items.len(),
        1,
        "limit 0 은 1 로 보정"
    );
}

#[test]
fn t_face_114_persons_get_returns_only_existing_people_once_and_validates_the_cap() {
    // Arrange: 이름 있는 인물 하나와 이름 없는 인물 하나
    let e = on();
    let (_a, p1) = trio(&e, 0);
    let (_b, p2) = trio(&e, 4);
    e.hub.rename(p1, Some("가나다")).unwrap();

    // Act
    let got = e.hub.persons_get(&[p2, 9_999, p1, p1, -3]).unwrap();
    let empty = e.hub.persons_get(&[]).unwrap();
    let over: Vec<i64> = (1..=(MAX_PERSON_IDS as i64 + 1)).collect();
    let at_cap: Vec<i64> = (1..=MAX_PERSON_IDS as i64).collect();

    // Assert: 없는 id·음수는 빠지고 중복은 한 번, id 오름차순. 상한 초과만 오류
    let ids: Vec<i64> = got.iter().map(|p| p.person_id).collect();
    assert_eq!(ids, vec![p1.min(p2), p1.max(p2)]);
    let named = got.iter().find(|p| p.person_id == p1).unwrap();
    assert_eq!(named.name.as_deref(), Some("가나다"));
    assert_eq!(got.iter().find(|p| p.person_id == p2).unwrap().name, None);
    assert!(empty.is_empty());
    assert!(matches!(
        e.hub.persons_get(&over),
        Err(FaceError::Invalid("personIds"))
    ));
    assert!(e.hub.persons_get(&at_cap).is_ok());
    let json = serde_json::to_value(&got[0]).unwrap();
    assert!(json.get("personId").is_some() && json.get("name").is_some());
    // 질의 계획: json_each 로 구동하고 persons 는 기본키
    let plan: String = e.ai.env.read(|c| {
        let mut s = c
            .prepare(&format!("EXPLAIN QUERY PLAN {}", PERSONS_GET_SQL))
            .unwrap();
        s.query_map(["[1,2]"], |r| r.get::<_, String>(3))
            .unwrap()
            .map(Result::unwrap)
            .collect::<Vec<_>>()
            .join(" | ")
    });
    assert!(
        plan.contains("SEARCH p USING INTEGER PRIMARY KEY"),
        "{plan}"
    );
}
