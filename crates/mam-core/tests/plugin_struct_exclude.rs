//! 다른 구성에 분류된 자산 제외 (T-pstruct-excl-01 ~ 11) — 구성 P 의 `excludeClassifiedBy = [Q]`.
//!
//! 분류: Happy (건수·페이지·COUNT 에서 빠짐) / Business rule (확인 필요·수정·재매핑·종류·무손실·숨김) / Boundary (레지스트리 행 없음·빈 목록) /
//! Time (지문). 실제 SQLite + 마이그레이션 — 쿼리 mock 없음. 제외는 P 에서 배치가 NULL 인 자산에만 적용된다 (ADR-4).

use std::collections::BTreeSet;

use crate::struct_env::{PLUGIN, PROVIDER, SEnv};

use mam_core::plugin_struct::{ExcludeRef, NodeSel, PageRequest, StructParams};
use mam_db::Priority;
use mam_db::plugin_struct::edits::merge_node;

const Q: &str = "q";

fn req(sel: NodeSel) -> PageRequest {
    PageRequest {
        sel,
        limit: 2,
        cursor: None,
        backward: false,
        at: None,
        include_missing: false,
        online_volumes: None,
        media_types: vec![],
    }
}

fn q_ref(kinds: &[&str], min_confidence: f64) -> ExcludeRef {
    ExcludeRef {
        provider_id: Q.into(),
        asset_kinds: kinds.iter().map(|k| (*k).to_owned()).collect(),
        min_confidence,
    }
}

fn excl(e: &SEnv, min_members: u32) -> StructParams {
    e.params_ex(min_members, 0.6, vec![q_ref(&[], 0.6)])
}

/// 끝까지 정방향으로 읽은 id (limit 2)
fn read_all(e: &SEnv, provider: &str, params: &StructParams, r: &PageRequest) -> Vec<i64> {
    let mut r = r.clone();
    let mut ids = Vec::new();
    loop {
        let p = e.svc.page(PLUGIN, provider, params, &r).unwrap();
        ids.extend(p.ids.iter().copied());
        match p.next_cursor {
            Some(c) => r.cursor = Some(c),
            None => return ids,
        }
    }
}

/// 마지막 페이지에서 `prev_cursor` 로 거슬러 이은 id (정방향 순서로 되돌려 돌려준다)
fn read_all_backward(e: &SEnv, params: &StructParams, r: &PageRequest) -> Vec<i64> {
    let mut forward = r.clone();
    let mut last = e.svc.page(PLUGIN, PROVIDER, params, &forward).unwrap();
    while let Some(c) = last.next_cursor.clone() {
        forward.cursor = Some(c);
        last = e.svc.page(PLUGIN, PROVIDER, params, &forward).unwrap();
    }
    let mut ids = last.ids.clone();
    let mut prev = last.prev_cursor.clone();
    while let Some(c) = prev {
        let mut b = r.clone();
        b.cursor = Some(c);
        b.backward = true;
        let p = e.svc.page(PLUGIN, PROVIDER, params, &b).unwrap();
        ids.splice(0..0, p.ids.iter().copied());
        prev = p.prev_cursor;
    }
    ids
}

fn unclassified(e: &SEnv, params: &StructParams) -> BTreeSet<i64> {
    read_all(e, PROVIDER, params, &req(NodeSel::Unclassified))
        .into_iter()
        .collect()
}

struct Fx {
    e: SEnv,
    q: i64,
    qa: i64,
    /// Q 노드 + P null → 제외
    n1: i64,
    /// Q 확인 필요(신뢰도 0.3) + P null → 남음
    r1: i64,
    /// Q 확인 필요였지만 수정 = 노드 → 제외
    r2: i64,
    /// Q 원래 노드 NULL + P null → 남음
    x1: i64,
    /// Q 소속 없음 + P null → 남음
    x2: i64,
    /// Q 수정 = NULL ("구성에서 제외") + P null → 남음
    x3: i64,
}

/// P(tree) 자산 전부 분류되지 않음(null) — Q 쪽 상태만 다르다. 모두 이미지
fn fixture() -> Fx {
    let e = SEnv::new();
    e.folder("lib", false, true);
    let q = e.provider(Q);
    let qa = e.node_in(q, &["A"]);
    let seed = |name: &str, q_member: Option<(Option<i64>, f64)>| {
        let id = e.asset(&format!("lib/{name}"));
        e.member(id, None, "", 1.0);
        if let Some((node, conf)) = q_member {
            e.member_in(q, id, node, "1", conf);
        }
        id
    };
    let n1 = seed("n1.jpg", Some((Some(qa), 1.0)));
    let r1 = seed("r1.jpg", Some((Some(qa), 0.3)));
    let r2 = seed("r2.jpg", Some((Some(qa), 0.1)));
    let x1 = seed("x1.jpg", Some((None, 1.0)));
    let x2 = seed("x2.jpg", None);
    let x3 = seed("x3.jpg", Some((Some(qa), 1.0)));
    e.override_in(q, r2, Some(qa));
    e.override_in(q, x3, None);
    Fx {
        e,
        q,
        qa,
        n1,
        r1,
        r2,
        x1,
        x2,
        x3,
    }
}

#[test]
fn t_pstruct_excl_01_assets_classified_in_q_leave_unclassified_and_are_counted_as_excluded() {
    // Arrange
    let fx = fixture();
    let e = &fx.e;
    let (plain, with) = (e.params(1, 0.6), excl(e, 1));
    assert_eq!(e.census(&plain).unclassified, 6);

    // Act
    let c = e.census(&with);

    // Assert: 집계·VIRTUAL 페이지·필터 COUNT 모두 같은 값
    assert_eq!((c.unclassified, c.excluded), (4, 2));
    let shown = unclassified(e, &with);
    assert_eq!(shown, BTreeSet::from([fx.r1, fx.x1, fx.x2, fx.x3]));
    assert!(!shown.contains(&fx.n1) && !shown.contains(&fx.r2));
    let mut filtered = req(NodeSel::Unclassified);
    filtered.include_missing = true;
    assert_eq!(e.svc.total(PLUGIN, PROVIDER, &with, &filtered).unwrap(), 4);
    assert_eq!(
        e.svc
            .total(PLUGIN, PROVIDER, &with, &req(NodeSel::Unclassified))
            .unwrap(),
        4
    );
}

#[test]
fn t_pstruct_excl_02_q_review_stays_but_a_q_override_to_a_node_excludes_even_at_low_confidence() {
    // Arrange / Act
    let fx = fixture();
    let shown = unclassified(&fx.e, &excl(&fx.e, 1));

    // Assert: r1 = Q 확인 필요(남음), r2 = 수정 = 노드(원래 0.1 이라도 제외)
    assert!(shown.contains(&fx.r1), "Q 확인 필요는 빼지 않는다 (U2)");
    assert!(
        !shown.contains(&fx.r2),
        "Q 수정=노드는 사용자 확정이라 뺀다"
    );
}

#[test]
fn t_pstruct_excl_03_no_q_row_null_original_node_and_override_to_null_all_stay() {
    // Arrange / Act
    let fx = fixture();
    let shown = unclassified(&fx.e, &excl(&fx.e, 1));

    // Assert
    for (name, id) in [
        ("x1 원래 노드 NULL", fx.x1),
        ("x2 소속 없음", fx.x2),
        ("x3 수정=NULL", fx.x3),
    ] {
        assert!(shown.contains(&id), "{name} 은 남아야 한다");
    }
}

#[test]
fn t_pstruct_excl_04_q_remapped_node_and_q_small_node_assets_are_excluded() {
    // Arrange: Q 노드 A -> B 합치기(재매핑), 또 다른 Q 노드 S(소속 1개 — Q minMembers 와 무관하게 eff 는 NULL 이 아니다)
    let fx = fixture();
    let e = &fx.e;
    let qb = e.node_in(fx.q, &["B"]);
    let qs = e.node_in(fx.q, &["S"]);
    let (pr, q, qa) = (e.pr, fx.q, fx.qa);
    e.pool
        .write(Priority::High, move |c| {
            let tx = c.transaction()?;
            merge_node(&tx, pr, q, qa, qb, 1).unwrap();
            tx.commit()?;
            Ok(())
        })
        .unwrap();
    let small = e.asset("lib/small.jpg");
    e.member(small, None, "", 1.0);
    e.member_in(q, small, Some(qs), "9", 1.0);

    // Act
    let shown = unclassified(e, &excl(e, 1));

    // Assert: 재매핑 뒤에도 n1·r2 는 제외, Q 작은 노드 자산도 제외 (Q 어딘가에 보인다)
    assert!(!shown.contains(&fx.n1) && !shown.contains(&fx.r2));
    assert!(!shown.contains(&small));
    assert!(
        shown.contains(&fx.x3),
        "수정=NULL 은 재매핑과 무관하게 남는다"
    );
}

#[test]
fn t_pstruct_excl_05_assets_outside_q_asset_kinds_stay_even_with_a_leftover_q_row() {
    // Arrange: Q 는 video 만 — 이미지 자산의 남은 Q 행(n1)은 Q 화면에 없다. 비디오 자산은 제외
    let fx = fixture();
    let e = &fx.e;
    let video = e.asset_of("lib/v.mkv", "video");
    e.member(video, None, "", 1.0);
    e.member_in(fx.q, video, Some(fx.qa), "7", 1.0);
    let params = e.params_ex(1, 0.6, vec![q_ref(&["video"], 0.6)]);

    // Act
    let shown = unclassified(e, &params);

    // Assert
    assert!(shown.contains(&fx.n1), "Q 종류 밖 이미지는 남는다");
    assert!(!shown.contains(&video), "Q 종류 안 비디오는 제외");
}

#[test]
fn t_pstruct_excl_06_own_review_nodes_and_small_nodes_are_unchanged_by_declaring_exclusion() {
    // Arrange: P 의 확인 필요·큰 노드·작은 1단 노드(minMembers 2 미만)가 있고, 같은 자산이 Q 에서 분류돼 있다
    let e = SEnv::new();
    e.folder("lib", false, true);
    let q = e.provider(Q);
    let qa = e.node_in(q, &["A"]);
    let (big, small) = (e.node(&["Big"]), e.node(&["Small"]));
    for (i, (node, conf)) in [
        (Some(big), 1.0),
        (Some(big), 1.0),
        (Some(small), 1.0),
        (Some(big), 0.3),
    ]
    .into_iter()
    .enumerate()
    {
        let id = e.asset(&format!("lib/p{i}.jpg"));
        e.member(id, node, &i.to_string(), conf);
        e.member_in(q, id, Some(qa), "1", 1.0);
    }

    // Act
    let (plain, with) = (e.census(&e.params(2, 0.6)), e.census(&excl(&e, 2)));

    // Assert: 제외는 "분류되지 않음"(eff NULL)에만 — 나머지 필드는 선언 전후 같다
    assert_eq!(plain.classified, with.classified);
    assert_eq!(plain.review, with.review);
    assert_eq!(plain.unclassified, with.unclassified);
    assert_eq!(plain.small_roots, with.small_roots);
    assert_eq!(plain.nodes, with.nodes);
    assert_eq!(
        (with.excluded, plain.review, plain.small_roots.len()),
        (0, 1, 1)
    );
}

/// 상태 5종 — 소속 없음 / 구성 밖(null) / 큰 노드 / 작은 1단 노드 / 확인 필요
#[derive(Clone, Copy, PartialEq, Debug)]
enum St {
    NoRow,
    Null,
    Big,
    Small,
    Review,
}

#[test]
fn t_pstruct_excl_07_mutual_exclusion_loses_no_asset() {
    // Arrange: P(tree) ↔ Q(q) 서로 제외, minMembers 2. 모든 상태 쌍(소속 없음끼리 제외)마다 자산 하나
    let e = SEnv::new();
    e.folder("lib", false, true);
    let q = e.provider(Q);
    let (pb, qb) = (e.node(&["PB"]), e.node_in(q, &["QB"]));
    let states = [St::NoRow, St::Null, St::Big, St::Small, St::Review];
    let mut assets: Vec<(i64, St, St)> = Vec::new();
    let mut seq = 0;
    for ps in states {
        for qs in states {
            if ps == St::NoRow && qs == St::NoRow {
                continue;
            }
            seq += 1;
            let id = e.asset(&format!("lib/a{seq}.jpg"));
            let sort = format!("{seq:03}");
            let place = |vr: Option<i64>, st: St, big: i64| match st {
                St::NoRow => {}
                St::Null => place_in(&e, vr, id, None, &sort, 1.0),
                St::Big => place_in(&e, vr, id, Some(big), &sort, 1.0),
                St::Review => place_in(&e, vr, id, Some(big), &sort, 0.3),
                St::Small => {
                    let n =
                        e.node_sorted_in(vr.unwrap_or(e.vr), &[&format!("S{seq}")], Some(&sort));
                    place_in(&e, vr, id, Some(n), &sort, 1.0);
                }
            };
            place(None, ps, pb);
            place(Some(q), qs, qb);
            assets.push((id, ps, qs));
        }
    }
    let p_params = e.params_ex(2, 0.6, vec![q_ref(&[], 0.6)]);
    let q_params = e.params_ex(
        2,
        0.6,
        vec![ExcludeRef {
            provider_id: PROVIDER.into(),
            asset_kinds: vec![],
            min_confidence: 0.6,
        }],
    );

    // Act: 각 트리의 (표시 노드 ∪ 확인 필요 ∪ 분류되지 않음) 합집합
    let view = |provider: &str, params: &StructParams| -> BTreeSet<i64> {
        let c = e.svc.census(PLUGIN, provider, params).unwrap();
        let mut out: BTreeSet<i64> = BTreeSet::new();
        for sel in [NodeSel::Unclassified, NodeSel::Review] {
            out.extend(read_all(&e, provider, params, &req(sel)));
        }
        for root in c.children.get(&None).cloned().unwrap_or_default() {
            out.extend(read_all(&e, provider, params, &req(NodeSel::Node(root))));
        }
        out
    };
    let (in_p, in_q) = (view(PROVIDER, &p_params), view(Q, &q_params));

    // Assert: 소속이 하나라도 있는 자산은 두 트리 중 어딘가에 보인다. 양쪽 null 은 양쪽 분류되지 않음에 있다
    for (id, ps, qs) in &assets {
        assert!(
            in_p.contains(id) || in_q.contains(id),
            "자산 {id} ({ps:?}, {qs:?}) 이 두 트리에서 사라졌다"
        );
        if *ps == St::Null && *qs == St::Null {
            assert!(in_p.contains(id) && in_q.contains(id), "양쪽 null {id}");
        }
    }
}

fn place_in(e: &SEnv, vr: Option<i64>, asset: i64, node: Option<i64>, sort: &str, conf: f64) {
    match vr {
        None => e.member(asset, node, sort, conf),
        Some(vr) => e.member_in(vr, asset, node, sort, conf),
    }
}

#[test]
fn t_pstruct_excl_08_unknown_q_registry_row_excludes_nothing_and_is_not_an_error() {
    // Arrange: 레지스트리에 없는 provider 참조 (읽기는 행을 만들지 않는다)
    let fx = fixture();
    let e = &fx.e;
    let ghost = e.params_ex(
        1,
        0.6,
        vec![ExcludeRef {
            provider_id: "ghost".into(),
            asset_kinds: vec![],
            min_confidence: 0.6,
        }],
    );
    let before = e.count("SELECT count(*) FROM plugin_providers");

    // Act
    let (g, p) = (e.census(&ghost), e.census(&e.params(1, 0.6)));

    // Assert: 제외 0·오류 없음, 필드가 선언하지 않은 구성과 같다, 행은 만들지 않았다
    assert_eq!(g.excluded, 0);
    assert_eq!(
        (g.unclassified, g.classified, g.review, g.unprocessed),
        (p.unclassified, p.classified, p.review, p.unprocessed)
    );
    assert_eq!((&g.nodes, &g.children), (&p.nodes, &p.children));
    assert_eq!(e.count("SELECT count(*) FROM plugin_providers"), before);
    assert_eq!(unclassified(e, &ghost).len(), 6);
}

#[test]
fn t_pstruct_excl_09_hidden_folder_assets_are_in_no_count_and_return_by_rule_after_unhiding() {
    // Arrange: 숨김 폴더 안의 자산 — Q 노드 소속(P null)
    let fx = fixture();
    let e = &fx.e;
    let hid = e.folder("hid", true, true);
    let h = e.asset("hid/h.jpg");
    e.member(h, None, "", 1.0);
    e.member_in(fx.q, h, Some(fx.qa), "5", 1.0);
    let params = excl(e, 1);

    // Act / Assert: 숨김 중에는 어느 건수에도 없다
    let hidden = e.census(&params);
    assert_eq!((hidden.unclassified, hidden.excluded), (4, 2));
    assert!(!unclassified(e, &params).contains(&h));

    // Act: 숨김 해제 (재처리 없음)
    e.set_hidden(hid, false);
    let shown = e.census(&params);

    // Assert: 규칙대로 — Q 노드라 제외 건수만 늘고 분류되지 않음은 그대로
    assert_eq!((shown.unclassified, shown.excluded), (4, 3));
    assert!(!unclassified(e, &params).contains(&h));
}

#[test]
fn t_pstruct_excl_10_filtered_count_equals_forward_and_backward_paged_length() {
    // Arrange: 파일 없음·오프라인 볼륨·비디오 자산 섞기
    let fx = fixture();
    let e = &fx.e;
    e.exec(
        "INSERT INTO volumes (kind, volume_key, label, last_mount_point, availability, last_seen_at)
         VALUES ('removable', 'vol-off', 'USB', 'E:\\', 'offline', 1);",
    );
    let off = e.count("SELECT volume_id FROM volumes WHERE volume_key = 'vol-off'");
    let mut extra = Vec::new();
    for (name, kind) in [
        ("m1.jpg", "image"),
        ("m2.jpg", "image"),
        ("o1.jpg", "image"),
        ("v1.mkv", "video"),
        ("v2.mkv", "video"),
    ] {
        let id = e.asset_of(&format!("lib/{name}"), kind);
        e.member(id, None, "", 1.0);
        extra.push(id);
    }
    e.member_in(fx.q, extra[1], Some(fx.qa), "8", 1.0); // 제외되는 파일 없음 자산
    e.exec(&format!(
        "UPDATE file_locations SET presence = 'missing' WHERE asset_id IN ({}, {})",
        extra[0], extra[1]
    ));
    e.exec(&format!(
        "UPDATE file_locations SET volume_id = {off} WHERE asset_id = {}",
        extra[2]
    ));
    let params = excl(e, 1);

    // Act / Assert: 필터마다 total() = 정방향 길이 = 역방향 길이
    let mut cases = Vec::new();
    for include_missing in [false, true] {
        for online in [None, Some(vec![e.vol])] {
            for media in [vec![], vec!["video".to_owned()]] {
                let mut r = req(NodeSel::Unclassified);
                r.include_missing = include_missing;
                r.online_volumes = online.clone();
                r.media_types = media;
                cases.push(r);
            }
        }
    }
    for r in cases {
        let total = e.svc.total(PLUGIN, PROVIDER, &params, &r).unwrap();
        let fwd = read_all(e, PROVIDER, &params, &r);
        let bwd = read_all_backward(e, &params, &r);
        assert_eq!(total, fwd.len() as i64, "{r:?}");
        assert_eq!(fwd, bwd, "{r:?}");
    }
}

#[test]
fn t_pstruct_excl_11_fingerprint_follows_q_data_and_declaration_but_not_other_plugins() {
    // Arrange
    let fx = fixture();
    let e = &fx.e;
    let fp = |p: &StructParams| e.svc.fingerprint(PLUGIN, PROVIDER, p).unwrap();
    let base = excl(e, 1);
    let base_fp = fp(&base);
    assert_eq!(fp(&base), base_fp, "같은 상태는 같은 지문");

    // Act / Assert: 선언 값 — Q minConfidence·종류·참조 목록
    let changed = [
        e.params_ex(1, 0.6, vec![q_ref(&[], 0.7)]),
        e.params_ex(1, 0.6, vec![q_ref(&["video"], 0.6)]),
        e.params(1, 0.6),
    ];
    for p in &changed {
        assert_ne!(fp(p), base_fp, "{p:?}");
    }

    // Act / Assert: Q 데이터 — 기록·수정 (Q 세대 +1)
    let a = e.asset("lib/new.jpg");
    e.member_in(fx.q, a, None, "", 1.0);
    let after_record = fp(&base);
    assert_ne!(after_record, base_fp, "Q 기록");
    e.override_in(fx.q, a, Some(fx.qa));
    let after_override = fp(&base);
    assert_ne!(after_override, after_record, "Q 수정");

    // Act / Assert: 레지스트리 행이 생기면 (아직 없던 구성 참조)
    let late = e.params_ex(
        1,
        0.6,
        vec![ExcludeRef {
            provider_id: "late".into(),
            asset_kinds: vec![],
            min_confidence: 0.6,
        }],
    );
    let before_row = fp(&late);
    e.provider("late");
    assert_ne!(fp(&late), before_row, "레지스트리 행 생성");

    // Act / Assert: 다른 플러그인의 쓰기는 지문을 바꾸지 않는다
    let stable = fp(&base);
    e.pool
        .write(Priority::High, move |c| {
            let other = mam_db::plugin_registry::ensure(c, "com.other").unwrap();
            let vr = mam_db::plugin_registry::ensure_provider(c, other, "other").unwrap();
            c.execute(
                "INSERT INTO plugin_struct_gens (plugin_ref, provider_ref, generation) VALUES (?1, ?2, 5)",
                [other, vr],
            )?;
            Ok(())
        })
        .unwrap();
    assert_eq!(fp(&base), stable, "다른 플러그인 쓰기");
}

#[test]
fn t_pstruct_excl_14_two_exclusion_slots_each_apply_their_own_kinds_and_confidence_on_every_path() {
    // Arrange: Q(이미지만, 0.6)·R(비디오만, 0.9) 를 함께 제외 — 슬롯마다 구성·신뢰도·종류가 다르다 (번호 인자 3개씩)
    let e = SEnv::new();
    e.folder("lib", false, true);
    let (q, r) = (e.provider(Q), e.provider("r"));
    let (qa, ra) = (e.node_in(q, &["A"]), e.node_in(r, &["A"]));
    let seed = |name: &str, kind: &str, in_q: Option<f64>, in_r: Option<f64>| {
        let id = e.asset_of(&format!("lib/{name}"), kind);
        e.member(id, None, "", 1.0);
        if let Some(c) = in_q {
            e.member_in(q, id, Some(qa), "1", c);
        }
        if let Some(c) = in_r {
            e.member_in(r, id, Some(ra), "1", c);
        }
        id
    };
    let _q_image = seed("a1.jpg", "image", Some(1.0), None); // Q 가 분류 -> 제외
    let r_wrong_kind = seed("a2.jpg", "image", None, Some(1.0)); // R 은 비디오만 -> 남음
    let _r_video = seed("a3.mkv", "video", None, Some(0.95)); // R 이 분류 -> 제외
    let r_low = seed("a4.mkv", "video", None, Some(0.8)); // R 신뢰도 0.9 미만 = R 확인 필요 -> 남음
    let q_wrong_kind = seed("a5.mkv", "video", Some(1.0), None); // Q 는 이미지만 -> 남음
    let none = seed("a6.jpg", "image", None, None); // 어디에도 없음 -> 남음
    let _both = seed("a7.jpg", "image", Some(1.0), Some(1.0)); // 둘 다 -> 제외
    let params = e.params_ex(
        1,
        0.6,
        vec![q_ref(&["image"], 0.6), {
            let mut x = q_ref(&["video"], 0.9);
            x.provider_id = "r".into();
            x
        }],
    );
    let want = BTreeSet::from([r_wrong_kind, r_low, q_wrong_kind, none]);

    // Act
    let census = e.census(&params);
    let via_list = unclassified(&e, &params); // 기본 필터 — id 목록 경로
    let mut filtered = req(NodeSel::Unclassified);
    filtered.include_missing = true; // 기본이 아닌 필터 — SQL 경로와 COUNT 질의
    let via_sql: BTreeSet<i64> = read_all(&e, PROVIDER, &params, &filtered)
        .into_iter()
        .collect();
    let counted = e.svc.total(PLUGIN, PROVIDER, &params, &filtered).unwrap();

    // Assert: 네 경로(집계·목록·SQL 페이지·COUNT)가 같다
    assert_eq!((census.unclassified, census.excluded), (4, 3));
    assert_eq!(via_list, want);
    assert_eq!(via_sql, want);
    assert_eq!(counted, 4);
}
