//! 구성 `shape` 와 보강(`enrichment`) provider — 분류: Happy / Boundary / Validation / Business rule(권한·비밀·중복).
//! External·Concurrency 는 순수 crate(IO·공유 상태 없음)라 해당 없음.

use mam_plugin_manifest::{
    ActivationEvent, Manifest, ManifestError as E, Permission, SHAPES, SOURCES, parse_manifest,
    shape_def, source_def,
};
use serde_json::{Value, json};

fn manifest(perms: Value, providers: Value, extra: Value) -> Value {
    let mut v = json!({
        "apiVersion": 1, "id": "com.example.enrich", "version": "0.1.0",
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

fn structure(entry: Value) -> Result<Manifest, E> {
    parse(&manifest(
        json!([]),
        json!({ "structure": [entry] }),
        json!({}),
    ))
}

fn struct_entry(max_depth: u32, shape: Option<&str>) -> Value {
    let mut e = json!({ "id": "series", "title": "t", "maxDepth": max_depth });
    if let Some(s) = shape {
        e["shape"] = json!(s);
    }
    e
}

fn tmdb_entry(id: &str) -> Value {
    json!({ "id": id, "title": "provider.tmdb", "targetShape": "series", "source": "tmdb" })
}

/// 권한·비밀을 갖춘 보강 매니페스트 (기본 = 올바른 선언)
fn enrich(entries: Value) -> Value {
    manifest(
        json!(["meta.tmdb"]),
        json!({ "enrichment": entries }),
        json!({ "settings": "./settings.jsonc", "secrets": ["tmdbApiKey"] }),
    )
}

// ── T-pman-sh: 구성 provider 의 shape ─────────────────────────────────────────

#[test]
fn t_pman_sh_01_series_shape_is_accepted_and_omitted_means_none() {
    // Arrange / Act
    let depth2 = structure(struct_entry(2, Some("series"))).expect("series, depth 2");
    let depth1 = structure(struct_entry(1, Some("series"))).expect("series, depth 1");
    let plain = structure(struct_entry(4, None)).expect("no shape, depth 4");

    // Assert
    let s = &depth2.contributes.providers.structure[0];
    assert_eq!(s.shape, Some("series"));
    assert_eq!(s.shape_def(), shape_def("series"));
    assert_eq!(
        depth1.contributes.providers.structure[0].shape,
        Some("series")
    );
    let p = &plain.contributes.providers.structure[0];
    assert_eq!((p.shape, p.shape_def()), (None, None));
    let json = serde_json::to_value(&depth2).expect("serialize");
    assert_eq!(
        json["contributes"]["providers"]["structure"][0]["shape"],
        "series"
    );
    let json = serde_json::to_value(&plain).expect("serialize");
    assert!(
        json["contributes"]["providers"]["structure"][0]
            .get("shape")
            .is_none()
    );
}

#[test]
fn t_pman_sh_02_unknown_shape_is_rejected() {
    // Arrange: 닫힌 집합 밖 — 다른 이름·대소문자·빈 문자열·공백
    for bad in ["album", "Series", "", " series"] {
        // Act
        let err = structure(struct_entry(2, Some(bad))).expect_err(bad);

        // Assert
        assert_eq!(
            err,
            E::InvalidShape {
                path: "contributes.providers.structure[0].shape".to_owned(),
                value: bad.to_owned()
            },
            "{bad:?}"
        );
    }
    // shape 가 문자열이 아니면 원시 구조 단계의 JSON 오류
    assert!(matches!(
        structure(json!({"id": "s", "title": "t", "maxDepth": 1, "shape": 1})),
        Err(E::Json { .. })
    ));
}

#[test]
fn t_pman_sh_03_series_with_max_depth_over_limit_is_rejected() {
    // Arrange / Act / Assert: series 의 상한은 SHAPES 정의(2) — 3·4 거부, 형태 없는 구성은 그대로 4 까지
    assert_eq!(shape_def("series").map(|d| d.max_depth), Some(2));
    for depth in [3, 4] {
        assert_eq!(
            structure(struct_entry(depth, Some("series"))).expect_err("over limit"),
            E::ShapeConstraint {
                path: "contributes.providers.structure[0].maxDepth".to_owned()
            },
            "depth {depth}"
        );
    }
    // 범위 밖 maxDepth 는 기존 오류가 먼저다(형태 검사보다 앞)
    assert!(matches!(
        structure(struct_entry(5, Some("series"))),
        Err(E::OutOfRange { .. })
    ));
    assert!(structure(struct_entry(4, None)).is_ok());
}

// ── T-pman-en: 보강 provider ──────────────────────────────────────────────────

#[test]
fn t_pman_en_01_enrichment_provider_happy_path() {
    // Arrange / Act
    let m = parse(&enrich(json!([tmdb_entry("tmdb")]))).expect("valid enrichment");

    // Assert
    let e = &m.contributes.providers.enrichment;
    assert_eq!(e.len(), 1);
    assert_eq!(e[0].id.as_str(), "tmdb");
    assert_eq!((e[0].target_shape, e[0].source), ("series", "tmdb"));
    assert_eq!(e[0].target_shape_def(), shape_def("series"));
    assert_eq!(e[0].source_def(), source_def("tmdb"));
    assert_eq!(m.api_version, 1);
    let json = serde_json::to_value(&m).expect("serialize");
    let ser = &json["contributes"]["providers"]["enrichment"][0];
    assert_eq!(
        (&ser["targetShape"], &ser["source"]),
        (&json!("series"), &json!("tmdb"))
    );
    assert!(
        ser.get("assetKinds").is_none(),
        "enrichment has no assetKinds"
    );
    // 닫힌 집합 정의
    assert_eq!((SHAPES.len(), SOURCES.len()), (1, 1));
    let tmdb = source_def("tmdb").expect("tmdb");
    assert_eq!(tmdb.permission, Permission::MetaTmdb);
    assert_eq!(tmdb.secret, "tmdbApiKey");
    assert_eq!(
        (tmdb.shapes, tmdb.link_types),
        (&["series"][..], &["tv", "movie"][..])
    );
}

#[test]
fn t_pman_en_02_unknown_source_or_shape_and_missing_fields_are_rejected() {
    // Arrange: 모르는 source / 모르는 targetShape / 누락 / assetKinds(보강에는 없는 필드)
    let mut bad_source = tmdb_entry("tmdb");
    bad_source["source"] = json!("imdb");
    let mut bad_shape = tmdb_entry("tmdb");
    bad_shape["targetShape"] = json!("album");
    let mut no_source = tmdb_entry("tmdb");
    no_source.as_object_mut().expect("obj").remove("source");
    let mut no_shape = tmdb_entry("tmdb");
    no_shape.as_object_mut().expect("obj").remove("targetShape");
    let mut with_kinds = tmdb_entry("tmdb");
    with_kinds["assetKinds"] = json!(["video"]);
    let base = "contributes.providers.enrichment[0]";

    // Act
    let err = |e: Value| parse(&enrich(json!([e]))).expect_err("must fail");

    // Assert
    assert_eq!(
        err(bad_source),
        E::InvalidSource {
            path: format!("{base}.source"),
            value: "imdb".to_owned()
        }
    );
    assert_eq!(
        err(bad_shape),
        E::InvalidShape {
            path: format!("{base}.targetShape"),
            value: "album".to_owned()
        }
    );
    assert_eq!(
        err(no_source),
        E::MissingField {
            path: format!("{base}.source")
        }
    );
    assert_eq!(
        err(no_shape),
        E::MissingField {
            path: format!("{base}.targetShape")
        }
    );
    assert!(matches!(err(with_kinds), E::Json { .. }));
}

#[test]
fn t_pman_en_03_enrichment_without_source_permission_is_rejected() {
    // Arrange: 권한 목록에 meta.tmdb 가 없다 (비밀은 선언)
    let v = manifest(
        json!(["asset.read.metadata"]),
        json!({ "enrichment": [tmdb_entry("tmdb")] }),
        json!({ "settings": "./settings.jsonc", "secrets": ["tmdbApiKey"] }),
    );

    // Act
    let err = parse(&v).expect_err("meta.tmdb required");

    // Assert
    assert_eq!(
        err,
        E::MissingPermissionFor {
            path: "contributes.providers.enrichment[0].source".to_owned(),
            permission: Permission::MetaTmdb
        }
    );
}

#[test]
fn t_pman_en_04_meta_tmdb_still_requires_the_api_key_secret() {
    // Arrange: 보강 선언 있음/없음 모두 — 기존 규칙(meta.tmdb -> tmdbApiKey)이 SOURCES 표로 옮겨져도 같아야 한다
    let with_enrichment = manifest(
        json!(["meta.tmdb"]),
        json!({ "enrichment": [tmdb_entry("tmdb")] }),
        json!({ "settings": "./settings.jsonc", "secrets": ["apiKey"] }),
    );
    let permission_only = manifest(json!(["meta.tmdb"]), json!({}), json!({}));
    let expected = E::MissingSecretFor {
        permission: Permission::MetaTmdb,
        key: "tmdbApiKey",
    };

    // Act / Assert
    assert_eq!(parse(&with_enrichment).expect_err("no key"), expected);
    assert_eq!(parse(&permission_only).expect_err("no key"), expected);
}

#[test]
fn t_pman_en_05_duplicate_shape_source_pair_or_id_is_rejected() {
    // Arrange: 같은 (targetShape, source) 쌍을 다른 id 로 / 같은 id
    let pair = enrich(json!([tmdb_entry("tmdb-a"), tmdb_entry("tmdb-b")]));
    let same_id = enrich(json!([tmdb_entry("tmdb"), tmdb_entry("tmdb")]));

    // Act
    let (pair_err, id_err) = (
        parse(&pair).expect_err("duplicate pair"),
        parse(&same_id).expect_err("duplicate id"),
    );

    // Assert
    assert_eq!(
        pair_err,
        E::DuplicateId {
            path: "contributes.providers.enrichment[1].source".to_owned(),
            id: "series:tmdb".to_owned()
        }
    );
    assert_eq!(
        id_err,
        E::DuplicateId {
            path: "contributes.providers.enrichment[1].id".to_owned(),
            id: "tmdb".to_owned()
        }
    );
    // 다른 종류의 provider 와 id 를 공유해도 중복(한 매니페스트의 provider id 는 유일)
    let clash = manifest(
        json!(["meta.tmdb"]),
        json!({
            "structure": [struct_entry(1, Some("series"))],
            "enrichment": [tmdb_entry("series")],
        }),
        json!({ "settings": "./settings.jsonc", "secrets": ["tmdbApiKey"] }),
    );
    assert!(matches!(parse(&clash), Err(E::DuplicateId { .. })));
}

#[test]
fn t_pman_en_06_enrichment_count_limit_and_total_provider_cap() {
    // Arrange: 5개 (한도 4) — 개수 검사가 개별 검증보다 앞이므로 항목이 어떻든 TooMany
    let five: Vec<Value> = (0..5).map(|i| tmdb_entry(&format!("t{i}"))).collect();
    let metas = |n: usize| -> Vec<Value> {
        (0..n)
            .map(|i| json!({ "id": format!("m{i}"), "title": "t" }))
            .collect()
    };

    // Act
    let over = parse(&enrich(json!(five))).expect_err("over the enrichment limit");
    // 합계: metadata 16 + analysis 15 + structure 0 + enrichment 1 = 32 (허용), 하나 더하면 33 (거부)
    let analysis = |n: usize| -> Vec<Value> {
        (0..n)
            .map(|i| json!({ "id": format!("a{i}"), "title": "t" }))
            .collect()
    };
    let build = |a: usize| {
        manifest(
            json!(["meta.tmdb"]),
            json!({
                "metadata": metas(16), "analysis": analysis(a),
                "enrichment": [tmdb_entry("tmdb")],
            }),
            json!({ "settings": "./settings.jsonc", "secrets": ["tmdbApiKey"] }),
        )
    };
    let at_cap = parse(&build(15));
    let over_cap = parse(&build(16));

    // Assert
    assert_eq!(
        over,
        E::TooMany {
            path: "contributes.providers.enrichment".to_owned(),
            max: 4
        }
    );
    assert!(at_cap.is_ok(), "{at_cap:?}");
    assert_eq!(
        over_cap.expect_err("33 providers"),
        E::TooMany {
            path: "contributes.providers".to_owned(),
            max: 32
        }
    );
}

#[test]
fn t_pman_en_07_on_provider_activation_accepts_the_enrichment_id() {
    // Arrange
    let mut ok = enrich(json!([tmdb_entry("tmdb")]));
    ok["activationEvents"] = json!(["onProvider:tmdb"]);
    let mut unknown = enrich(json!([tmdb_entry("tmdb")]));
    unknown["activationEvents"] = json!(["onProvider:other"]);

    // Act
    let m = parse(&ok).expect("onProvider:<enrichment id>");
    let err = parse(&unknown).expect_err("undeclared provider");

    // Assert
    assert!(matches!(
        m.activation_events.as_slice(),
        [ActivationEvent::OnProvider(id)] if id.as_str() == "tmdb"
    ));
    assert!(matches!(err, E::UnknownProviderRef { .. }));
}
