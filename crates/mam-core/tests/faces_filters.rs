//! T-face-93 - `SearchFilters.personIds` 의 저장된 검색 JSON 호환.
//! 분류: Validation (기본값·직렬화 생략) / Business rule (is_default).

use mam_core::query::SearchFilters;
use serde_json::json;

/// 인물 필터가 없던 시절(저장된 검색)의 JSON
fn old_json() -> serde_json::Value {
    json!({
        "mediaTypes": [],
        "includeOffline": true,
        "includeMissing": false,
        "capturedFrom": null, "capturedTo": null,
        "sizeMin": null, "sizeMax": null,
        "durationMinMs": null, "durationMaxMs": null,
        "folder": null,
        "favoritesOnly": false,
        "collectionId": null,
        "tagIds": []
    })
}

#[test]
fn t_face_93_person_ids_default_to_empty_are_omitted_when_empty_and_roundtrip_when_set() {
    // Arrange / Act: 구 JSON 읽기
    let old: SearchFilters = serde_json::from_value(old_json()).unwrap();

    // Assert: 빈 목록, 기본 필터, 직렬화에 키가 없다 (기존 기록과 같은 JSON)
    assert!(old.person_ids.is_empty());
    assert!(old.is_default());
    assert!(
        serde_json::to_value(&old)
            .unwrap()
            .get("personIds")
            .is_none()
    );

    // Act 2: 인물 지정 -> 기본 필터가 아니고, 키가 camelCase 로 나가며, 다시 읽으면 같다
    let mut with = old.clone();
    with.person_ids = vec![3, 9];
    let v = serde_json::to_value(&with).unwrap();
    let back: SearchFilters = serde_json::from_value(v.clone()).unwrap();

    // Assert 2
    assert!(!with.is_default());
    assert_eq!(v["personIds"], json!([3, 9]));
    assert_eq!(back, with);
}

#[test]
fn t_face_94_person_ids_reject_non_numbers() {
    // Arrange
    let mut v = old_json();
    v["personIds"] = json!(["홍길동"]);

    // Act / Assert: 이름 같은 문자열은 필터로 받지 않는다 (id 만)
    assert!(serde_json::from_value::<SearchFilters>(v).is_err());
}
