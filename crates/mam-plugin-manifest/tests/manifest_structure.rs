//! 분류: Happy / Boundary / Validation / Business rule(구성 provider·`asset.read.location`).
//! External·Concurrency 는 순수 crate(IO·공유 상태 없음)라 해당 없음.

use mam_plugin_manifest::{
    ActivationEvent, Manifest, ManifestError as E, Permission, parse_manifest,
};
use serde_json::{Value, json};

fn manifest(perms: Value, providers: Value, extra: Value) -> Value {
    let mut v = json!({
        "apiVersion": 1, "id": "com.example.struct", "version": "0.1.0",
        "engines": { "mam": ">=0.1.0" }, "main": "main.js", "displayName": "plugin.name",
        "permissions": perms,
        "contributes": { "providers": providers }
    });
    for (k, val) in extra.as_object().expect("object") {
        v[k] = val.clone();
    }
    v
}

fn parse(v: &Value) -> Result<Manifest, E> {
    parse_manifest(&v.to_string())
}

fn one(entry: Value) -> Result<Manifest, E> {
    parse(&manifest(
        json!([]),
        json!({ "structure": [entry] }),
        json!({}),
    ))
}

fn base_entry() -> Value {
    json!({ "id": "series", "title": "t", "maxDepth": 3 })
}

fn with_field(k: &str, val: Value) -> Value {
    let mut e = base_entry();
    e[k] = val;
    e
}

fn structs(prefix: &str, n: usize) -> Value {
    Value::Array(
        (0..n)
            .map(|i| json!({ "id": format!("{prefix}{i}"), "title": "t", "maxDepth": 1 }))
            .collect(),
    )
}

#[test]
fn t_pmanifest_struct_01_happy_defaults_and_unknown_field() {
    // Arrange / Act
    let m = one(base_entry()).expect("minimal structure provider");
    let s = &m.contributes.providers.structure[0];
    // Assert: 기본값
    assert_eq!(s.id.as_str(), "series");
    assert_eq!(
        (
            s.max_depth,
            s.min_members,
            s.min_confidence,
            s.uses_siblings
        ),
        (3, 1, 0.6, false)
    );
    assert!(s.asset_kinds.is_empty());
    // 알 수 없는 필드 거부
    assert!(matches!(
        one(with_field("bogus", json!(1))),
        Err(E::Json { .. })
    ));
    // 직렬화 키는 camelCase
    let v = serde_json::to_value(&m).expect("ser");
    assert_eq!(v["contributes"]["providers"]["structure"][0]["maxDepth"], 3);
}

#[test]
fn t_pmanifest_struct_02_max_depth_required_and_range() {
    let mut e = base_entry();
    e.as_object_mut().expect("o").remove("maxDepth");
    assert!(
        matches!(one(e), Err(E::MissingField { path }) if path.ends_with("structure[0].maxDepth"))
    );
    for bad in [0, 5, 100] {
        assert!(
            matches!(one(with_field("maxDepth", json!(bad))),
                Err(E::OutOfRange { path, min, max }) if path.ends_with("maxDepth") && min == 1.0 && max == 4.0),
            "{bad}"
        );
    }
    for ok in [1, 4] {
        assert!(one(with_field("maxDepth", json!(ok))).is_ok(), "{ok}");
    }
    // 비정수·음수는 serde 단계의 Json 오류
    for bad in [json!(1.5), json!(-1), json!("2")] {
        assert!(matches!(
            one(with_field("maxDepth", bad)),
            Err(E::Json { .. })
        ));
    }
}

#[test]
fn t_pmanifest_struct_03_min_members_range() {
    for bad in [0, 1001] {
        assert!(
            matches!(one(with_field("minMembers", json!(bad))),
                Err(E::OutOfRange { path, .. }) if path.ends_with("minMembers")),
            "{bad}"
        );
    }
    for ok in [1, 1000] {
        let m = one(with_field("minMembers", json!(ok))).expect("ok");
        assert_eq!(m.contributes.providers.structure[0].min_members, ok);
    }
}

#[test]
fn t_pmanifest_struct_04_min_confidence_range() {
    for bad in [-0.1, 1.1] {
        assert!(
            matches!(one(with_field("minConfidence", json!(bad))),
                Err(E::OutOfRange { path, .. }) if path.ends_with("minConfidence")),
            "{bad}"
        );
    }
    for ok in [0.0, 0.5, 1.0] {
        let m = one(with_field("minConfidence", json!(ok))).expect("ok");
        assert_eq!(m.contributes.providers.structure[0].min_confidence, ok);
    }
    // 정수 1 도 실수로 받는다
    assert!(one(with_field("minConfidence", json!(1))).is_ok());
}

#[test]
fn t_pmanifest_struct_05_uses_siblings_requires_location_permission() {
    let mut entry = with_field("usesSiblings", json!(true));
    entry["id"] = json!("series2");
    let providers = json!({ "structure": [base_entry(), entry] });
    let err = parse(&manifest(json!([]), providers.clone(), json!({}))).unwrap_err();
    assert_eq!(
        err,
        E::MissingPermissionFor {
            path: "contributes.providers.structure[1].usesSiblings".to_owned(),
            permission: Permission::AssetReadLocation,
        }
    );
    // 게이트 ON: 권한이 있으면 통과
    let m = parse(&manifest(
        json!(["asset.read.location"]),
        providers,
        json!({}),
    ))
    .expect("ok");
    assert!(m.contributes.providers.structure[1].uses_siblings);
    assert!(m.permissions.contains(&Permission::AssetReadLocation));
    // false 는 권한 불필요
    assert!(one(with_field("usesSiblings", json!(false))).is_ok());
}

#[test]
fn t_pmanifest_struct_06_structure_count_limit_8() {
    let ok = manifest(
        json!([]),
        json!({ "structure": structs("s", 8) }),
        json!({}),
    );
    assert!(parse(&ok).is_ok());
    let bad = manifest(
        json!([]),
        json!({ "structure": structs("s", 9) }),
        json!({}),
    );
    assert!(matches!(
        parse(&bad),
        Err(E::TooMany { path, max: 8 }) if path == "contributes.providers.structure"
    ));
}

#[test]
fn t_pmanifest_struct_07_id_unique_across_kinds() {
    let providers = json!({
        "metadata": [{ "id": "dup", "title": "t" }],
        "structure": [{ "id": "dup", "title": "t", "maxDepth": 1 }]
    });
    assert!(matches!(
        parse(&manifest(json!([]), providers, json!({}))),
        Err(E::DuplicateId { id, .. }) if id == "dup"
    ));
    let providers = json!({ "structure": [base_entry(), base_entry()] });
    assert!(matches!(
        parse(&manifest(json!([]), providers, json!({}))),
        Err(E::DuplicateId { .. })
    ));
}

#[test]
fn t_pmanifest_struct_08_activation_on_provider_structure() {
    let ok = manifest(
        json!([]),
        json!({ "structure": [base_entry()] }),
        json!({ "activationEvents": ["onProvider:series"] }),
    );
    let m = parse(&ok).expect("declared structure id is accepted");
    assert!(
        matches!(&m.activation_events[0], ActivationEvent::OnProvider(id) if id.as_str() == "series")
    );
    let bad = manifest(
        json!([]),
        json!({ "structure": [base_entry()] }),
        json!({ "activationEvents": ["onProvider:nope"] }),
    );
    assert!(matches!(parse(&bad), Err(E::UnknownProviderRef { .. })));
}

#[test]
fn t_pmanifest_struct_09_permission_string() {
    assert_eq!(
        Permission::AssetReadLocation.as_str(),
        "asset.read.location"
    );
    assert_eq!(
        "asset.read.location".parse::<Permission>(),
        Ok(Permission::AssetReadLocation)
    );
    assert_eq!(Permission::ALL.len(), 8);
    // 기존 권한의 순서(= 게이트웨이 권한 비트 위치)가 유지되고 새 권한은 항상 마지막이다
    assert_eq!(Permission::ALL[0], Permission::AssetReadMetadata);
    assert_eq!(Permission::ALL[5], Permission::ExportWrite);
    assert_eq!(Permission::ALL[6], Permission::AssetReadLocation);
    assert_eq!(Permission::ALL[7], Permission::MetaTmdb);
    assert!(matches!(
        "asset.read.locations".parse::<Permission>(),
        Err(E::UnknownPermission { .. })
    ));
    // 중복 선언 거부
    let dup = manifest(
        json!(["asset.read.location", "asset.read.location"]),
        json!({}),
        json!({}),
    );
    assert!(matches!(parse(&dup), Err(E::DuplicatePermission { .. })));
}

#[test]
fn t_pmanifest_struct_10_total_provider_limit_32_includes_structure() {
    let provs = |p: &str, n: usize| -> Value {
        Value::Array(
            (0..n)
                .map(|i| json!({ "id": format!("{p}{i}"), "title": "t" }))
                .collect(),
        )
    };
    let total = |structure: usize| {
        manifest(
            json!([]),
            json!({ "metadata": provs("m", 16), "analysis": provs("a", 8), "structure": structs("s", structure) }),
            json!({}),
        )
    };
    // 16 + 8 + 8 = 32 통과, 33 은 합계 초과
    assert!(parse(&total(8)).is_ok());
    let over = manifest(
        json!([]),
        json!({ "metadata": provs("m", 16), "analysis": provs("a", 9), "structure": structs("s", 8) }),
        json!({}),
    );
    assert!(matches!(
        parse(&over),
        Err(E::TooMany { path, max: 32 }) if path == "contributes.providers"
    ));
}

#[test]
fn t_pmanifest_struct_11_error_display_out_of_range() {
    let err = one(with_field("maxDepth", json!(9))).unwrap_err();
    assert_eq!(
        err.to_string(),
        "value at `contributes.providers.structure[0].maxDepth` is out of range (1..=4)"
    );
}

fn two(a: Value, b: Value) -> Result<Manifest, E> {
    parse(&manifest(
        json!([]),
        json!({ "structure": [a, b] }),
        json!({}),
    ))
}

fn entry(id: &str, extra: Value) -> Value {
    let mut e = json!({ "id": id, "title": "t", "maxDepth": 1 });
    for (k, v) in extra.as_object().expect("object") {
        e[k] = v.clone();
    }
    e
}

const EXCL0: &str = "contributes.providers.structure[0].excludeClassifiedBy[0]";

#[test]
fn t_pmanifest_struct_12_exclude_happy_and_singles_title_removed() {
    // Arrange / Act
    let m = two(
        entry("movies", json!({ "excludeClassifiedBy": ["tv"] })),
        entry("tv", json!({})),
    )
    .expect("ok");
    let s = &m.contributes.providers.structure;
    // Assert
    assert_eq!(s[0].exclude_classified_by.len(), 1);
    assert_eq!(s[0].exclude_classified_by[0].as_str(), "tv");
    assert!(s[1].exclude_classified_by.is_empty());
    let v = serde_json::to_value(&m).expect("ser");
    let st = &v["contributes"]["providers"]["structure"];
    assert_eq!(st[0]["excludeClassifiedBy"], json!(["tv"]));
    // 없으면 키 자체가 없다
    assert!(st[1].get("excludeClassifiedBy").is_none());
    // 제거된 필드는 알 수 없는 필드로 거부된다
    assert!(matches!(
        one(with_field("singlesTitle", json!("provider.singles"))),
        Err(E::Json { .. })
    ));
}

#[test]
fn t_pmanifest_struct_13_exclude_target_must_be_structure_provider() {
    // 선언되지 않은 id
    let err = two(
        entry("a", json!({ "excludeClassifiedBy": ["nope"] })),
        entry("b", json!({})),
    )
    .unwrap_err();
    assert!(matches!(&err, E::UnknownProviderRef { path, provider }
        if path == EXCL0 && provider == "nope"));
    // metadata provider id 는 structure 가 아니므로 거부
    let providers = json!({
        "metadata": [{ "id": "meta", "title": "t" }],
        "structure": [entry("a", json!({ "excludeClassifiedBy": ["meta"] }))]
    });
    assert!(matches!(
        parse(&manifest(json!([]), providers, json!({}))),
        Err(E::UnknownProviderRef { path, .. }) if path == EXCL0
    ));
}

#[test]
fn t_pmanifest_struct_14_self_duplicate_and_invalid_id() {
    let err = one(with_field("excludeClassifiedBy", json!(["series"]))).unwrap_err();
    assert_eq!(
        err,
        E::SelfProviderRef {
            path: EXCL0.to_owned()
        }
    );
    assert_eq!(
        err.to_string(),
        format!("`{EXCL0}` must not reference its own provider")
    );
    let err = two(
        entry("a", json!({ "excludeClassifiedBy": ["b", "b"] })),
        entry("b", json!({})),
    )
    .unwrap_err();
    assert!(matches!(err, E::DuplicateId { path, id }
        if path.ends_with("excludeClassifiedBy[1]") && id == "b"));
    let err = one(with_field("excludeClassifiedBy", json!(["A B"]))).unwrap_err();
    assert!(matches!(err, E::InvalidId { path, .. } if path == EXCL0));
    // 배열이 아니면 serde 단계 오류
    assert!(matches!(
        one(with_field("excludeClassifiedBy", json!("tv"))),
        Err(E::Json { .. })
    ));
}

#[test]
fn t_pmanifest_struct_15_exclude_count_boundary() {
    let build = |n: usize, refs: Vec<String>| {
        let mut list: Vec<Value> = (1..n)
            .map(|i| json!({ "id": format!("s{i}"), "title": "t", "maxDepth": 1 }))
            .collect();
        list.insert(
            0,
            json!({ "id": "s0", "title": "t", "maxDepth": 1, "excludeClassifiedBy": refs }),
        );
        parse(&manifest(
            json!([]),
            json!({ "structure": list }),
            json!({}),
        ))
    };
    // 빈 배열 허용
    let m = build(2, vec![]).expect("empty ok");
    assert!(
        m.contributes.providers.structure[0]
            .exclude_classified_by
            .is_empty()
    );
    // 구성 8개 + 7개 참조 허용
    let seven: Vec<String> = (1..8).map(|i| format!("s{i}")).collect();
    assert!(build(8, seven).is_ok());
    // 8개 → TooMany (개수 검사가 원소 검사보다 먼저: 8번째는 존재하지 않는 id)
    let mut eight: Vec<String> = (1..8).map(|i| format!("s{i}")).collect();
    eight.push("zzz".to_owned());
    assert!(matches!(
        build(8, eight),
        Err(E::TooMany { path, max: 7 })
            if path == "contributes.providers.structure[0].excludeClassifiedBy"
    ));
    assert_eq!(mam_plugin_manifest::limits::MAX_EXCLUDE_CLASSIFIED_BY, 7);
}

#[test]
fn t_pmanifest_struct_17_mutual_refs_and_min_members_one_allowed() {
    let m = two(
        entry(
            "a",
            json!({ "excludeClassifiedBy": ["b"], "minMembers": 1 }),
        ),
        entry("b", json!({ "excludeClassifiedBy": ["a"] })),
    )
    .expect("mutual refs allowed");
    let s = &m.contributes.providers.structure;
    assert_eq!(s[0].exclude_classified_by[0].as_str(), "b");
    assert_eq!(s[1].exclude_classified_by[0].as_str(), "a");
    assert_eq!(s[0].min_members, 1);
}
