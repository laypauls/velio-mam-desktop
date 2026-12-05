//! 노드 갤러리 정렬 (T-pstruct-24 ~ 27) — 소속의 `sort` 는 **자기 노드 안**의 순서, 노드 간 순서는 트리 표시 순서(전위).
//!
//! 분류: Happy (시즌 3개를 뒤섞어 넣어도 S1 -> S2 -> S3) / Boundary (열린 노드 자신의 소속이 먼저, 페이지 경계) /
//! Business rule (수정·재매핑은 **배치 위치**의 순서를 따른다, 숨김 폴더 제외, 필터 반영 총량 = 목록 길이) /
//! Concurrency (같은 요청 반복 = 같은 결과) / Performance (200·2000 건 페이지 질의 시간 — 측정 보고).
//! 실제 SQLite + 마이그레이션.

use std::time::Instant;

use crate::struct_env::{PLUGIN, PROVIDER, SEnv};

use mam_core::plugin_struct::{NodeSel, PageRequest, StructPage};

fn req(node: i64, limit: usize) -> PageRequest {
    PageRequest {
        sel: NodeSel::Node(node),
        limit,
        cursor: None,
        backward: false,
        at: None,
        include_missing: false,
        online_volumes: None,
        media_types: vec![],
    }
}

fn page(e: &SEnv, r: &PageRequest) -> StructPage {
    e.svc.page(PLUGIN, PROVIDER, &e.params(1, 0.6), r).unwrap()
}

/// 정방향으로 끝까지 읽어 이어 붙인다 — 각 페이지의 `start_offset`·`total` 도 확인한다
fn forward(e: &SEnv, node: i64, limit: usize) -> Vec<i64> {
    let mut out = Vec::new();
    let mut r = req(node, limit);
    loop {
        let p = page(e, &r);
        assert_eq!(p.start_offset, out.len() as i64);
        out.extend(p.ids.iter().copied());
        match p.next_cursor {
            Some(c) => r.cursor = Some(c),
            None => break,
        }
    }
    out
}

/// 마지막 페이지의 `prev_cursor` 로 거꾸로 읽어 정방향 순서로 이어 붙인다
fn backward(e: &SEnv, node: i64, limit: usize) -> Vec<i64> {
    let total = page(e, &req(node, 1)).total;
    let mut r = req(node, limit);
    r.at = Some((total - 1).max(0));
    let last = page(e, &r);
    let mut chunks = vec![last.ids.clone()];
    let mut prev = last.prev_cursor;
    while let Some(c) = prev {
        let mut b = req(node, limit);
        b.cursor = Some(c);
        b.backward = true;
        let p = page(e, &b);
        prev = p.prev_cursor.clone();
        chunks.push(p.ids);
    }
    chunks.reverse();
    chunks.concat()
}

struct Series {
    show: i64,
    seasons: [i64; 3],
    /// `eps[s][i]` = 시즌 s 의 i+1 번째 에피소드 (정렬 키 "000{i+1}")
    eps: [[i64; 4]; 3],
    own: i64,
}

/// Show(own 1건) / S1·S2·S3 (노드 정렬 키 "01"·"02"·"03", 각 4편). 노드는 S3 -> S1 -> S2 순으로, 자산은 시즌을 뒤섞어 만든다
fn series(e: &SEnv) -> Series {
    e.folder("lib", false, true);
    let show = e.node(&["Show"]);
    let s3 = e.node_sorted(&["Show", "S3"], Some("03"));
    let s1 = e.node_sorted(&["Show", "S1"], Some("01"));
    let s2 = e.node_sorted(&["Show", "S2"], Some("02"));
    let seasons = [s1, s2, s3];
    let mut eps = [[0i64; 4]; 3];
    // 에피소드 번호를 거꾸로, 시즌을 돌려 가며 만든다 — asset_id 순서가 시즌·에피소드 순서와 무관하다
    for ep in (0..4).rev() {
        for s in [2usize, 0, 1] {
            let id = e.asset(&format!("lib/s{}e{}.mkv", s + 1, ep + 1));
            e.member(id, Some(seasons[s]), &format!("000{}", ep + 1), 1.0);
            eps[s][ep] = id;
        }
    }
    let own = e.asset("lib/extra.mkv");
    e.member(own, Some(show), "9999", 1.0);
    Series {
        show,
        seasons,
        eps,
        own,
    }
}

fn expected(s: &Series) -> Vec<i64> {
    let mut v = vec![s.own];
    for season in &s.eps {
        v.extend(season);
    }
    v
}

#[test]
fn t_pstruct_24_a_node_with_children_pages_own_members_then_each_child_in_display_order() {
    // Arrange
    let e = SEnv::new();
    let s = series(&e);
    let want = expected(&s);
    assert_eq!(want.len(), 13);

    // Act: 여러 페이지 크기로 정방향 / 역방향
    for limit in [1, 3, 4, 5, 13, 100] {
        // Assert
        assert_eq!(forward(&e, s.show, limit), want, "forward limit {limit}");
        assert_eq!(backward(&e, s.show, limit), want, "backward limit {limit}");
    }

    // Act: at 은 전체 순서의 같은 위치를 가리킨다
    for at in 0..13i64 {
        let mut r = req(s.show, 4);
        r.at = Some(at);
        let p = page(&e, &r);
        let end = (at as usize + 4).min(13);
        assert_eq!(p.ids, want[at as usize..end], "at {at}");
        assert_eq!((p.start_offset, p.total), (at, 13));
    }

    // Assert: 열린 노드가 시즌이면 그 시즌만, 같은 요청은 같은 결과
    assert_eq!(forward(&e, s.seasons[1], 10), s.eps[1].to_vec());
    assert_eq!(forward(&e, s.show, 5), forward(&e, s.show, 5));
}

#[test]
fn t_pstruct_25_override_and_merge_place_a_member_by_its_effective_node() {
    // Arrange
    let e = SEnv::new();
    let s = series(&e);
    let [s1, s2, s3] = s.seasons;
    // S1 의 3 화를 S2 로 옮긴다 (수정) — 자기 정렬 키 "0003" 으로 S2 의 3 화(같은 키) 옆, asset_id 순
    let moved = s.eps[0][2];
    assert_eq!(
        e.svc
            .move_assets(PLUGIN, PROVIDER, vec![moved], Some(s2))
            .unwrap(),
        1
    );
    // 정렬 키가 가장 작은 새 에피소드를 S3 에 넣고 S1 으로 수정 -> S1 맨 앞
    let first = e.asset("lib/prologue.mkv");
    e.member(first, Some(s3), "0000", 1.0);
    e.svc
        .move_assets(PLUGIN, PROVIDER, vec![first], Some(s1))
        .unwrap();

    // Act
    let got = forward(&e, s.show, 4);

    // Assert: S1(prologue, e1, e2, e4) -> S2(e1, e2, e3a, e3b(asset_id 순), e4) -> S3
    let (a, b) = (moved.min(s.eps[1][2]), moved.max(s.eps[1][2]));
    let want = [
        vec![s.own, first, s.eps[0][0], s.eps[0][1], s.eps[0][3]],
        vec![s.eps[1][0], s.eps[1][1], a, b, s.eps[1][3]],
        s.eps[2].to_vec(),
    ]
    .concat();
    assert_eq!(got, want);
    assert_eq!(backward(&e, s.show, 4), want);

    // Act: S3 을 S2 로 합친다 — S3 의 소속은 S2 의 순서(정렬 키)로 섞인다. S3 노드는 사라진다
    e.svc.merge_node(PLUGIN, PROVIDER, s3, s2).unwrap();
    let merged = forward(&e, s.show, 4);

    // Assert: S2 = 정렬 키 0001 ×2, 0002 ×2, 0003 ×3, 0004 ×2 — 키 안에서는 asset_id 순
    let mut s2_members: Vec<(String, i64)> = Vec::new();
    for (i, id) in s.eps[1].iter().enumerate() {
        s2_members.push((format!("000{}", i + 1), *id));
    }
    for (i, id) in s.eps[2].iter().enumerate() {
        s2_members.push((format!("000{}", i + 1), *id));
    }
    s2_members.push(("0003".into(), moved));
    s2_members.sort();
    let want_merged = [
        vec![s.own, first, s.eps[0][0], s.eps[0][1], s.eps[0][3]],
        s2_members.iter().map(|m| m.1).collect(),
    ]
    .concat();
    assert_eq!(merged, want_merged);
    assert_eq!(backward(&e, s.show, 3), want_merged);
    assert_eq!(page(&e, &req(s.show, 1)).total, want_merged.len() as i64);
}

#[test]
fn t_pstruct_26_hidden_folders_missing_files_and_filters_keep_the_order_and_total_equals_the_paged_length()
 {
    // Arrange: 시즌 순서가 뒤섞인 상태에서 일부를 숨김 폴더·파일 없음으로
    let e = SEnv::new();
    let s = series(&e);
    let hid = e.folder("hid", true, true);
    let in_hidden = e.asset("hid/s2e9.mkv");
    e.member(in_hidden, Some(s.seasons[1]), "0000", 1.0);
    let gone = s.eps[1][1];
    e.exec(&format!(
        "UPDATE file_locations SET presence = 'missing' WHERE asset_id = {gone}"
    ));
    let base = expected(&s);

    // Act / Assert: 숨김 폴더는 제외, 파일 없음은 요청할 때만
    let without_missing: Vec<i64> = base.iter().copied().filter(|a| *a != gone).collect();
    assert_eq!(forward(&e, s.show, 3), without_missing);
    let mut r = req(s.show, 100);
    r.include_missing = true;
    assert_eq!(page(&e, &r).ids, base);
    assert_eq!(page(&e, &r).total, base.len() as i64);

    // 필터를 걸어도 총량 = 페이지로 읽은 길이
    for (missing, volumes) in [
        (false, None),
        (true, None),
        (false, Some(vec![e.vol])),
        (true, Some(vec![e.vol])),
        (true, Some(vec![])),
    ] {
        let mut r = req(s.show, 4);
        r.include_missing = missing;
        r.online_volumes = volumes;
        let first = page(&e, &r);
        let mut read = first.ids.len();
        let mut cursor = first.next_cursor;
        while let Some(c) = cursor {
            r.cursor = Some(c);
            let p = page(&e, &r);
            assert_eq!(p.total, first.total);
            read += p.ids.len();
            cursor = p.next_cursor;
        }
        assert_eq!(read as i64, first.total, "missing {missing}");
    }

    // 숨김을 풀면 그 자산이 S2 의 맨 앞(정렬 키 0000)에 나타난다
    e.set_hidden(hid, false);
    let shown = forward(&e, s.show, 100);
    let at = shown.iter().position(|a| *a == in_hidden).unwrap();
    assert_eq!(
        shown[at - 1],
        s.eps[0][3],
        "S1 의 마지막 다음이 S2 의 첫 항목"
    );
}

#[test]
fn t_pstruct_27_node_page_query_time_on_dev_scale_cases() {
    // Arrange / Act / Assert: (자식 노드 수, 노드당 건수) — 개발 규모 10 x 20, 확대 100 x 20
    for (nodes, per) in [(10usize, 20usize), (100, 20)] {
        let e = SEnv::new();
        e.folder("lib", false, true);
        let root = e.node(&["Show"]);
        // 노드는 거꾸로 만들고(id 순서 ≠ 표시 순서) 표시 순서로 되돌려 둔다
        let mut kids: Vec<i64> = (0..nodes)
            .rev()
            .map(|n| e.node_sorted(&["Show", &format!("S{n:03}")], Some(&format!("{n:03}"))))
            .collect();
        kids.reverse();
        let mut want = Vec::new();
        for (n, kid) in kids.iter().enumerate() {
            for i in (0..per).rev() {
                let id = e.asset(&format!("lib/n{n}e{i}.mkv"));
                e.member(id, Some(*kid), &format!("{i:04}"), 1.0);
            }
            let mut ids: Vec<i64> = e
                .pool
                .read(|c| {
                    Ok(c.prepare(
                        "SELECT asset_id FROM plugin_struct_members WHERE node_id = ?1 ORDER BY sort_key",
                    )
                    .and_then(|mut s| {
                        s.query_map([*kid], |r| r.get::<_, i64>(0))?
                            .collect::<Result<Vec<_>, _>>()
                    }))
                })
                .unwrap()
                .unwrap();
            want.append(&mut ids);
        }
        let total = (nodes * per) as i64;

        // 첫 페이지·키셋 다음 페이지·역방향·위치 이동을 각각 시간 잰다 (캐시 예열 1회 제외)
        let _ = page(&e, &req(root, 100));
        let t = Instant::now();
        let first = page(&e, &req(root, 100));
        let t_first = t.elapsed();
        let mut next = req(root, 100);
        next.cursor = first.next_cursor.clone();
        let t = Instant::now();
        let second = page(&e, &next);
        let t_after = t.elapsed();
        let mut back = req(root, 100);
        back.cursor = second.prev_cursor.clone();
        back.backward = true;
        let t = Instant::now();
        let before = page(&e, &back);
        let t_before = t.elapsed();
        let mut at = req(root, 100);
        at.at = Some(total - 50);
        let t = Instant::now();
        let tail = page(&e, &at);
        let t_at = t.elapsed();
        eprintln!(
            "T-pstruct-27 nodes={nodes} per={per} members={total}: first={t_first:?} after={t_after:?} before={t_before:?} at={t_at:?}"
        );

        // Assert: 정확성 + 느슨한 상한 (회귀 감지용 — 정확한 수치는 보고서)
        assert_eq!(first.total, total);
        assert_eq!(first.ids, want[..100.min(want.len())]);
        assert_eq!(before.ids, first.ids);
        assert_eq!(tail.ids, want[want.len() - 50..]);
        assert_eq!(forward(&e, root, 150), want);
        for d in [t_first, t_after, t_before, t_at] {
            assert!(d.as_millis() < 2_000, "{d:?}");
        }
    }
}
