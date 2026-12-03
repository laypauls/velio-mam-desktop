//! 구성 집계 캐시·지문 (T-pstruct-22) — gens·숨김·outbox·범위·manifest 값이 바뀌면 다시 계산하고, 그렇지 않으면 같은 값을 쓴다.
//!
//! 분류: Business rule (지문 입력 5종 + manifest 값) / Concurrency (같은 지문 = 같은 Arc) / Boundary (JS 안전 정수 53비트). 실제 SQLite.

use crate::struct_env::{PLUGIN, PROVIDER, SEnv};

use mam_db::Priority;
use mam_db::plugin_scope::{Scope, set_scope};
use std::sync::Arc;

/// 변화를 일으키고 집계를 다시 받는다 — 다른 Arc·다른 지문이어야 한다
fn step(
    e: &SEnv,
    p: &mam_core::plugin_struct::StructParams,
    last: &Arc<mam_core::plugin_struct::Census>,
    label: &str,
    change: &dyn Fn(),
) -> Arc<mam_core::plugin_struct::Census> {
    change();
    let next = e.census(p);
    assert!(!Arc::ptr_eq(last, &next), "{label}: 재계산");
    assert_ne!(last.fingerprint, next.fingerprint, "{label}: 지문 변경");
    next
}

#[test]
fn t_pstruct_22_cache_is_reused_until_a_fingerprint_input_changes() {
    // Arrange
    let e = SEnv::new();
    let folder = e.folder("lib", false, true);
    let n = e.node(&["A"]);
    let a = e.asset("lib/a.jpg");
    e.member(a, Some(n), "", 1.0);
    let p = e.params(1, 0.6);
    let first = e.census(&p);
    assert!(Arc::ptr_eq(&first, &e.census(&p)), "변화 없으면 같은 집계");
    assert_eq!(
        e.svc.fingerprint(PLUGIN, PROVIDER, &p).unwrap(),
        first.fingerprint
    );
    assert!(
        first.generation() >= 0 && first.generation() < (1i64 << 53),
        "JS 안전 정수"
    );
    let mut last = first;

    // 변화마다 새로 계산하고 값이 반영돼야 한다
    // 1) 구성 쓰기(gens)
    last = step(&e, &p, &last, "gens", &|| {
        e.member(e.asset("lib/b.jpg"), Some(n), "", 1.0)
    });
    assert_eq!(last.nodes[&n].total, 2);
    // 2) 자산 변경(outbox 이벤트 — 위치 이동·삭제·presence 변화의 대리)
    last = step(&e, &p, &last, "outbox", &|| {
        e.exec("INSERT INTO search_outbox (asset_id, revision, event_type, created_at) VALUES (1, 1, 'upsert', 0)")
    });
    // 3) 숨김 폴더 변화
    last = step(&e, &p, &last, "hidden", &|| e.set_hidden(folder, true));
    assert_eq!(last.nodes[&n].total, 0, "숨김은 반영된다");
    last = step(&e, &p, &last, "unhidden", &|| e.set_hidden(folder, false));
    assert_eq!(last.nodes[&n].total, 2);
    // 4) 범위 변경
    last = step(&e, &p, &last, "scope", &|| {
        e.pool
            .write(Priority::High, move |c| {
                let tx = c.transaction()?;
                set_scope(&tx, PLUGIN, &Scope::Folders(vec![folder]), 77).unwrap();
                tx.commit()?;
                Ok(())
            })
            .unwrap();
    });
    // 5) 수정(편집 command 도 gens 를 올린다)
    last = step(&e, &p, &last, "edit", &|| {
        assert_eq!(
            e.svc.move_assets(PLUGIN, PROVIDER, vec![a], None).unwrap(),
            1
        );
    });
    assert_eq!(last.unclassified, 1);

    // manifest 값이 바뀌면 지문이 다르다 (assetKinds·minMembers·minConfidence)
    let base = e.svc.fingerprint(PLUGIN, PROVIDER, &p).unwrap();
    for changed in [
        e.params(2, 0.6),
        e.params(1, 0.7),
        mam_core::plugin_struct::StructParams {
            asset_kinds: vec!["video".into()],
            ..e.params(1, 0.6)
        },
    ] {
        assert_ne!(e.svc.fingerprint(PLUGIN, PROVIDER, &changed).unwrap(), base);
    }
    // 같은 값의 manifest 는 같은 지문 (종류 순서·중복 무관)
    let reordered = mam_core::plugin_struct::StructParams {
        asset_kinds: vec![
            "audio".into(),
            "video".into(),
            "image".into(),
            "image".into(),
        ],
        ..e.params(1, 0.6)
    };
    assert_eq!(
        e.svc.fingerprint(PLUGIN, PROVIDER, &reordered).unwrap(),
        base
    );
}

#[test]
fn t_pstruct_22b_unknown_plugin_or_provider_is_not_found_and_creates_no_registry_row() {
    // Arrange
    let e = SEnv::new();
    let p = e.params(1, 0.6);
    let plugins_before = e.count("SELECT count(*) FROM plugins");
    let providers_before = e.count("SELECT count(*) FROM plugin_providers");

    // Act / Assert: 읽기는 행을 만들지 않는다 (db.md §2)
    for (plugin, provider) in [("com.unknown", PROVIDER), (PLUGIN, "unknown")] {
        let err = e.svc.census(plugin, provider, &p).unwrap_err();
        assert!(
            matches!(err, mam_core::scan::IngestError::NotFound),
            "{err:?}"
        );
        assert!(e.svc.fingerprint(plugin, provider, &p).is_err());
    }
    assert_eq!(e.count("SELECT count(*) FROM plugins"), plugins_before);
    assert_eq!(
        e.count("SELECT count(*) FROM plugin_providers"),
        providers_before
    );
}
