//! 구성 서비스의 사용자 수정·자산 정보 (T-pstruct-17 의 서비스 경계, `struct_asset_info`) — 문자열 ID 경계·입력 검증·집계 반영.
//!
//! 분류: Happy (옮기기·되돌리기·수락·합치기·분리) / Validation (빈 목록·5000 초과·없는 플러그인·다른 구성의 노드) /
//! Business rule (확인 필요만 수락, 수정은 재실행과 무관하게 유지, 제안 경로는 합친 대상) / Concurrency (되돌리기 멱등). 실제 SQLite.

use crate::struct_env::{PLUGIN, PROVIDER, SEnv};

use mam_core::plugin_struct::edit::MAX_EDIT_ASSETS;
use mam_core::scan::IngestError;

fn titles(path: &[mam_core::plugin_struct::PathEntry]) -> Vec<&str> {
    path.iter().map(|p| p.title.as_str()).collect()
}

#[test]
fn t_pstruct_service_asset_info_reports_label_override_and_suggestion_through_remaps() {
    // Arrange: A/s1 -> 합쳐진 B/s1, 낮은 신뢰도 자산·수정 자산·높은 신뢰도 자산
    let e = SEnv::new();
    e.folder("lib", false, true);
    let (a, b) = (e.node(&["A"]), e.node(&["B"]));
    let a_s1 = e.node(&["A", "s1"]);
    e.node(&["B", "s1"]);
    e.svc.merge_node(PLUGIN, PROVIDER, a, b).unwrap();
    let (low, moved, high, none) = (
        e.asset("lib/1.jpg"),
        e.asset("lib/2.jpg"),
        e.asset("lib/3.jpg"),
        e.asset("lib/4.jpg"),
    );
    e.member(low, Some(a_s1), "", 0.2);
    e.member(moved, Some(a_s1), "", 0.2);
    e.member(high, Some(a_s1), "", 0.9);
    let unprocessed = e.asset("lib/5.jpg");
    e.svc
        .move_assets(PLUGIN, PROVIDER, vec![moved], Some(b))
        .unwrap();
    let p = e.params(1, 0.6);

    // Act
    let infos = e
        .svc
        .asset_infos(PLUGIN, PROVIDER, &p, &[high, low, none, moved, unprocessed])
        .unwrap();

    // Assert: 입력 순, 소속 없는 자산은 생략, 제안은 확인 필요일 때만 — 합쳐진 최종 노드(B/s1)의 경로
    assert_eq!(
        infos.iter().map(|i| i.asset_id).collect::<Vec<_>>(),
        vec![high, low, moved]
    );
    assert_eq!(
        (infos[0].overridden, infos[0].suggestion.is_none()),
        (false, true)
    );
    assert!(!infos[1].overridden);
    assert_eq!(
        titles(infos[1].suggestion.as_ref().unwrap()),
        vec!["B", "s1"]
    );
    assert!(
        infos[2].overridden && infos[2].suggestion.is_none(),
        "수정이 있으면 확인 필요가 아니다"
    );
    let too_many: Vec<i64> = (0..201).collect();
    assert!(matches!(
        e.svc.asset_infos(PLUGIN, PROVIDER, &p, &too_many),
        Err(IngestError::InvalidInput("assetIds"))
    ));
}

#[test]
fn t_pstruct_service_accept_move_reset_flow_updates_the_census() {
    // Arrange
    let e = SEnv::new();
    e.folder("lib", false, true);
    let (a, b) = (e.node(&["A"]), e.node(&["B"]));
    let (low, plain) = (e.asset("lib/low.jpg"), e.asset("lib/plain.jpg"));
    e.member(low, Some(a), "", 0.3);
    e.member(plain, Some(a), "", 1.0);
    let p = e.params(1, 0.6);
    assert_eq!((e.census(&p).review, e.census(&p).nodes[&a].total), (1, 1));

    // Act 1: 제안 수락 — 확인 필요만 (plain 은 건너뜀)
    let accepted = e
        .svc
        .accept_suggestions(PLUGIN, PROVIDER, &p, vec![low, plain])
        .unwrap();
    // Assert 1
    assert_eq!(accepted, 1);
    assert_eq!((e.census(&p).review, e.census(&p).nodes[&a].total), (0, 2));

    // Act 2: 옮기기 → B
    assert_eq!(
        e.svc
            .move_assets(PLUGIN, PROVIDER, vec![low, plain], Some(b))
            .unwrap(),
        2
    );
    assert_eq!(
        (e.census(&p).nodes[&a].total, e.census(&p).nodes[&b].total),
        (0, 2)
    );

    // Act 3: 되돌리기(reset) — 원래 분류. 두 번째 호출은 0 (멱등). 수정이 사라지면 낮은 신뢰도는 다시 확인 필요
    assert_eq!(
        e.svc
            .reset_assets(PLUGIN, PROVIDER, vec![low, plain])
            .unwrap(),
        2
    );
    assert_eq!(
        e.svc
            .reset_assets(PLUGIN, PROVIDER, vec![low, plain])
            .unwrap(),
        0
    );
    let c = e.census(&p);
    assert_eq!((c.review, c.nodes[&a].total), (1, 1));
}

#[test]
fn t_pstruct_service_edits_validate_input_and_never_create_registry_rows() {
    // Arrange
    let e = SEnv::new();
    e.folder("lib", false, true);
    let n = e.node(&["A"]);
    let x = e.asset("lib/x.jpg");
    e.member(x, Some(n), "", 1.0);
    let p = e.params(1, 0.6);
    let plugins = e.count("SELECT count(*) FROM plugins");

    // Act / Assert
    assert!(matches!(
        e.svc.move_assets(PLUGIN, PROVIDER, vec![], Some(n)),
        Err(IngestError::InvalidInput("assetIds"))
    ));
    let many: Vec<i64> = (1..=(MAX_EDIT_ASSETS as i64 + 1)).collect();
    assert!(matches!(
        e.svc.move_assets(PLUGIN, PROVIDER, many.clone(), Some(n)),
        Err(IngestError::InvalidInput("assetIds"))
    ));
    assert!(matches!(
        e.svc.reset_assets(PLUGIN, PROVIDER, many.clone()),
        Err(IngestError::InvalidInput("assetIds"))
    ));
    assert!(matches!(
        e.svc.accept_suggestions(PLUGIN, PROVIDER, &p, many),
        Err(IngestError::InvalidInput("assetIds"))
    ));
    assert!(
        matches!(
            e.svc.move_assets(PLUGIN, PROVIDER, vec![x], Some(9_999)),
            Err(IngestError::NotFound)
        ),
        "없는 노드"
    );
    assert!(matches!(
        e.svc.move_assets("com.unknown", PROVIDER, vec![x], Some(n)),
        Err(IngestError::NotFound)
    ));
    assert!(matches!(
        e.svc.merge_node(PLUGIN, PROVIDER, n, n),
        Err(IngestError::InvalidInput("same_node"))
    ));
    assert!(matches!(
        e.svc.unmerge_node(PLUGIN, PROVIDER, n),
        Err(IngestError::NotFound)
    ));
    assert!(matches!(
        e.svc.merged_origins(PLUGIN, PROVIDER, 9_999),
        Err(IngestError::NotFound)
    ));
    assert_eq!(
        e.count("SELECT count(*) FROM plugins"),
        plugins,
        "편집이 레지스트리 행을 만들지 않는다"
    );
    assert_eq!(
        e.count("SELECT count(*) FROM plugin_struct_overrides"),
        0,
        "실패한 요청은 아무것도 쓰지 않는다"
    );
}

#[test]
fn t_pstruct_service_merge_and_unmerge_change_the_tree_and_the_merged_badge() {
    // Arrange: A(1) / B(1) 를 합친다
    let e = SEnv::new();
    e.folder("lib", false, true);
    let (a, b) = (e.node(&["A"]), e.node(&["B"]));
    e.member(e.asset("lib/a.jpg"), Some(a), "", 1.0);
    e.member(e.asset("lib/b.jpg"), Some(b), "", 1.0);
    let p = e.params(1, 0.6);
    assert_eq!(e.census(&p).children[&None], vec![a, b]);

    // Act
    let target = e.svc.merge_node(PLUGIN, PROVIDER, a, b).unwrap();
    let merged = e.census(&p);

    // Assert: A 는 사라지고 B 가 2 건 + merged 배지, 합친 목록에 A
    assert_eq!(target, b);
    assert_eq!(merged.children[&None], vec![b]);
    assert_eq!(merged.nodes[&b].total, 2);
    assert_eq!(merged.nodes[&b].merged_from, vec![a]);
    assert_eq!(
        e.svc.merged_origins(PLUGIN, PROVIDER, b).unwrap(),
        vec![(a, "A".to_owned())]
    );
    let page = e
        .svc
        .children(PLUGIN, PROVIDER, &p, None, None, 10)
        .unwrap();
    assert!(page.items[0].merged);

    // Act: 분리
    e.svc.unmerge_node(PLUGIN, PROVIDER, a).unwrap();

    // Assert: 원래대로
    let restored = e.census(&p);
    assert_eq!(restored.children[&None], vec![a, b]);
    assert!(restored.nodes[&b].merged_from.is_empty());
    assert!(
        e.svc
            .merged_origins(PLUGIN, PROVIDER, b)
            .unwrap()
            .is_empty()
    );
}
