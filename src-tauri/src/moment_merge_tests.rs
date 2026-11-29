// Categories: Boundary (병합 간격 2,000/2,001 · 길이 60,000/60,001) / Business rule (점수 = 최대, 구분자, 하이라이트 오프셋 이동) /
// Validation (커서 형식) / Happy (페이지 범위·정렬)
use super::*;

fn hit(
    asset: u64,
    seq: u64,
    start: i64,
    end: i64,
    score: f32,
    text: &str,
    hl: &[[u32; 2]],
) -> RawHit {
    RawHit {
        asset_id: asset,
        seq,
        start_ms: start,
        end_ms: end,
        score,
        text: text.to_string(),
        highlights: hl.to_vec(),
    }
}

#[test]
fn t_moment_12_merge_gap_boundary_2000_and_2001() {
    // 간격 = next.start - cur.end
    let merged = merge(vec![
        hit(1, 0, 0, 1_000, 1.0, "가", &[]),
        hit(1, 1, 3_000, 4_000, 1.0, "나", &[]),
    ]);
    assert_eq!(merged.len(), 1, "gap 2000 merges");
    assert_eq!((merged[0].start_ms, merged[0].end_ms), (0, 4_000));

    let split = merge(vec![
        hit(1, 0, 0, 1_000, 1.0, "가", &[]),
        hit(1, 1, 3_001, 4_000, 1.0, "나", &[]),
    ]);
    assert_eq!(split.len(), 2, "gap 2001 does not merge");
}

#[test]
fn t_moment_12_merge_span_boundary_60000_and_60001() {
    let ok = merge(vec![
        hit(1, 0, 0, 30_000, 1.0, "가", &[]),
        hit(1, 1, 31_000, 60_000, 1.0, "나", &[]),
    ]);
    assert_eq!(ok.len(), 1, "span 60000 merges");

    let over = merge(vec![
        hit(1, 0, 0, 30_000, 1.0, "가", &[]),
        hit(1, 1, 31_000, 60_001, 1.0, "나", &[]),
    ]);
    assert_eq!(over.len(), 2, "span 60001 does not merge");
}

#[test]
fn t_moment_12_merge_score_is_max_and_separators_depend_on_seq_continuity() {
    // 입력 순서가 섞여 있어도 (자산, 시작) 순으로 훑는다
    let merged = merge(vec![
        hit(1, 4, 3_500, 4_500, 0.5, "셋", &[]),
        hit(1, 0, 0, 1_000, 2.5, "하나", &[]),
        hit(1, 1, 1_000, 2_000, 1.0, "둘", &[]),
    ]);
    assert_eq!(merged.len(), 1);
    let m = &merged[0];
    assert_eq!(m.score, 2.5, "score = max");
    // seq 0 -> 1 은 연속(공백), 1 -> 4 는 사이 구간이 있다(` … `)
    assert_eq!(m.text, "하나 둘 … 셋");
}

#[test]
fn t_moment_12_merge_never_crosses_assets_and_handles_empty_input() {
    assert!(merge(vec![]).is_empty());
    let merged = merge(vec![
        hit(2, 0, 0, 1_000, 1.0, "가", &[]),
        hit(1, 0, 0, 1_000, 1.0, "가", &[]),
    ]);
    assert_eq!(merged.len(), 2);
    assert_eq!(merged[0].asset_id, 1);
}

#[test]
fn t_moment_13_merged_highlights_shift_by_utf16_length_of_text_and_separator() {
    // 앞 텍스트에 이모지(UTF-16 2 유닛)가 있어도 어긋나지 않는다
    let first = "😀 예산";
    let second = "예산 보고";
    let merged = merge(vec![
        hit(1, 0, 0, 1_000, 1.0, first, &[[3, 5]]),
        hit(1, 1, 1_500, 2_500, 1.0, second, &[[0, 2]]),
    ]);
    let m = &merged[0];
    assert_eq!(m.text, "😀 예산 예산 보고");
    let units: Vec<u16> = m.text.encode_utf16().collect();
    let slices: Vec<String> = m
        .highlights
        .iter()
        .map(|r| String::from_utf16(&units[r[0] as usize..r[1] as usize]).unwrap())
        .collect();
    assert_eq!(slices, ["예산", "예산"]);
}

#[test]
fn t_moment_12_group_by_file_applies_moment_length_after_merge() {
    let moments = merge(vec![
        hit(1, 0, 0, 1_000, 1.0, "가", &[]),
        hit(1, 1, 1_500, 2_500, 3.0, "나", &[]), // 합치면 2.5초
        hit(2, 0, 0, 500, 9.0, "다", &[]),       // 0.5초
    ]);
    // 최소 2초 -> 파일 2 의 장면이 걸러져 묶음째 사라진다 (합치기 전 길이였다면 파일 1 도 사라졌을 것)
    let groups = group_by_file(moments.clone(), Some(2_000), None);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].asset_id, 1);
    assert_eq!(groups[0].max_score, 3.0);
    // 최대 1초 -> 파일 1 의 합쳐진 장면(2.5초)이 걸러진다
    let groups = group_by_file(moments, None, Some(1_000));
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].asset_id, 2);
}

fn group(asset: u64, score: f32) -> FileGroup {
    FileGroup {
        asset_id: asset,
        max_score: score,
        moments: vec![],
    }
}

#[test]
fn t_moment_17_relevance_ties_break_by_asset_id_and_missing_keys_sort_last() {
    let mut g = vec![group(5, 1.0), group(2, 3.0), group(3, 1.0), group(1, 1.0)];
    sort_by_relevance(&mut g);
    assert_eq!(
        g.iter().map(|x| x.asset_id).collect::<Vec<_>>(),
        [2, 1, 3, 5]
    );

    let mut g = vec![group(1, 0.0), group(2, 0.0), group(3, 0.0), group(4, 0.0)];
    let key = |x: &FileGroup| match x.asset_id {
        1 => Some(10),
        2 => None,
        3 => Some(30),
        _ => Some(10),
    };
    sort_by_key_desc(&mut g, key);
    assert_eq!(
        g.iter().map(|x| x.asset_id).collect::<Vec<_>>(),
        [3, 1, 4, 2]
    );
    sort_by_key_asc(&mut g, key);
    assert_eq!(
        g.iter().map(|x| x.asset_id).collect::<Vec<_>>(),
        [1, 4, 3, 2]
    );
}

#[test]
fn t_moment_16_page_range_never_splits_groups_and_ends_with_no_next() {
    assert_eq!(page_range(10, 0, 4), (4, Some(4)));
    assert_eq!(page_range(10, 8, 4), (10, None));
    assert_eq!(page_range(10, 10, 4), (10, None));
    assert_eq!(page_range(0, 0, 30), (0, None));
    assert_eq!(page_range(5, 0, usize::MAX), (5, None), "no overflow");
}

#[test]
fn t_moment_15_cursor_round_trips_and_rejects_malformed_input() {
    let c = encode_cursor(0xdead_beef_1234, 0xabc, 77);
    assert_eq!(decode_cursor(&c), Some((0xdead_beef_1234, 0xabc, 77)));
    for bad in [
        "",
        "m1",
        "m1.1.2",
        "m2.1.2.3",
        "m1.zz.2.3",
        "m1.1.2.3.4",
        "m1.1.2.-3",
        "m1.1.2.ffffffffffffffffffff",
    ] {
        assert_eq!(decode_cursor(bad), None, "{bad}");
    }
}

#[test]
fn t_moment_15_fingerprint_separates_parts() {
    assert_ne!(fingerprint(&["ab", "c"]), fingerprint(&["a", "bc"]));
    assert_eq!(fingerprint(&["a", "b"]), fingerprint(&["a", "b"]));
}
