//! 구간 색인(장면 검색) 단위 테스트 — 실제 Tantivy(임시 디렉터리), SQLite 없음.
//! 분류: T-moment-01 Boundary(생성·메타 불일치) / T-moment-03 Happy(형태소·AND) / T-moment-06 Concurrency(revision 역전) /
//! T-moment-11 Business rule(필터 선적용 — 상위 N 앞) / T-moment-13a Boundary(하이라이트 UTF-16)

use std::collections::HashSet;
use std::sync::Arc;

use mam_search::SearchError;
use mam_search::segments::{
    SegmentHandle, SegmentIndex, SegmentOptions, SegmentRow, SegmentUpsert, clean_text,
    highlight_ranges, meta_path, query_token_set,
};
use tempfile::tempdir;

fn row(seq: u64, text: &str) -> SegmentRow {
    SegmentRow {
        seq,
        start_ms: seq * 1000,
        end_ms: seq * 1000 + 900,
        text: text.to_string(),
    }
}

fn all() -> Arc<dyn Fn(u64) -> bool + Send + Sync> {
    Arc::new(|_| true)
}

fn texts(h: &SegmentHandle, q: &str) -> Vec<(u64, u64)> {
    h.top_hits(q, all(), 1000)
        .unwrap()
        .hits
        .iter()
        .map(|x| (x.asset_id, x.seq))
        .collect()
}

#[test]
fn t_moment_01_creates_empty_index_and_rejects_changed_meta() {
    // Arrange
    let tmp = tempdir().unwrap();
    let dir = tmp.path().join("segments");

    // Act: 빈 폴더 생성
    let idx = SegmentIndex::open_or_create(&dir, SegmentOptions::small()).unwrap();
    let h = SegmentHandle::for_index(&idx);

    // Assert
    assert_eq!(idx.num_docs(), 0);
    assert!(h.is_ready());
    assert!(meta_path(&dir).is_file());
    assert!(texts(&h, "예산").is_empty());
    drop(h);
    drop(idx);

    // 메타 불일치 -> IndexMismatch (재구축 대상)
    std::fs::write(meta_path(&dir), "format_version=1\nanalyzer_version=0\n").unwrap();
    let err = SegmentIndex::open_or_create(&dir, SegmentOptions::small())
        .err()
        .unwrap();
    assert!(matches!(err, SearchError::IndexMismatch(_)), "{err}");
}

#[test]
fn t_moment_01b_not_ready_handle_fails_with_not_ready() {
    let h = SegmentHandle::new();
    assert!(!h.is_ready());
    let err = h.top_hits("예산", all(), 10).unwrap_err();
    assert!(matches!(err, SearchError::NotReady));
}

#[test]
fn t_moment_03_matches_morphemes_and_ands_words() {
    // Arrange
    let tmp = tempdir().unwrap();
    let idx = SegmentIndex::open_or_create(&tmp.path().join("s"), SegmentOptions::small()).unwrap();
    idx.add_unguarded(
        1,
        1,
        &[
            row(0, "내년 예산을 확정했습니다"),
            row(1, "오늘 날씨가 맑습니다"),
            row(2, "   "),
        ],
    )
    .unwrap();
    idx.commit().unwrap();
    let h = SegmentHandle::for_index(&idx);

    // Act / Assert: 조사가 붙은 형태도 어간으로 일치
    assert_eq!(texts(&h, "예산"), vec![(1, 0)]);
    assert_eq!(texts(&h, "예산을"), vec![(1, 0)]);
    // 단어 AND — 같은 구간에 둘 다 있어야 한다
    assert_eq!(texts(&h, "예산 확정"), vec![(1, 0)]);
    assert!(texts(&h, "예산 날씨").is_empty());
    // 쓸 수 있는 단어가 없는 질의(기호뿐)·빈 질의는 빈 결과 (오류 아님)
    assert!(texts(&h, "&").is_empty());
    assert!(texts(&h, "   ").is_empty());
    // 빈 텍스트 구간은 색인하지 않는다
    assert_eq!(idx.num_docs(), 2);
}

#[test]
fn t_moment_03b_clean_text_trims_and_caps_length() {
    assert_eq!(clean_text("  안녕  ").as_deref(), Some("안녕"));
    assert_eq!(clean_text(" \n\t "), None);
    let long = "가".repeat(2_500);
    assert_eq!(clean_text(&long).unwrap().chars().count(), 2_000);
}

#[test]
fn t_moment_04a_replace_asset_removes_previous_segments() {
    // Arrange: 5 구간 -> 재전사로 2 구간
    let tmp = tempdir().unwrap();
    let idx = SegmentIndex::open_or_create(&tmp.path().join("s"), SegmentOptions::small()).unwrap();
    let five: Vec<SegmentRow> = (0..5).map(|i| row(i, "예산 회의")).collect();
    assert_eq!(
        idx.replace_asset(7, 1, &five).unwrap(),
        SegmentUpsert::Applied
    );
    idx.commit().unwrap();
    let h = SegmentHandle::for_index(&idx);
    assert_eq!(texts(&h, "예산").len(), 5);

    // Act
    idx.replace_asset(7, 2, &[row(0, "날씨 예보"), row(1, "예산 보고")])
        .unwrap();
    idx.commit().unwrap();

    // Assert: 이전 구간 잔존 0
    assert_eq!(idx.num_docs(), 2);
    assert_eq!(texts(&h, "예산"), vec![(7, 1)]);
    // 삭제
    idx.delete_asset(7).unwrap();
    idx.commit().unwrap();
    assert_eq!(idx.num_docs(), 0);
}

#[test]
fn t_moment_06a_older_revision_is_ignored() {
    // Arrange
    let tmp = tempdir().unwrap();
    let idx = SegmentIndex::open_or_create(&tmp.path().join("s"), SegmentOptions::small()).unwrap();
    idx.replace_asset(1, 5, &[row(0, "새 자막")]).unwrap();
    // commit 전(대기 맵)에도 가드가 동작한다
    assert_eq!(
        idx.replace_asset(1, 3, &[row(0, "옛 자막")]).unwrap(),
        SegmentUpsert::Stale {
            indexed_revision: 5
        }
    );
    idx.commit().unwrap();
    let h = SegmentHandle::for_index(&idx);

    // Act: commit 뒤 늦게 도착한 이전 revision
    let late = idx.replace_asset(1, 4, &[row(0, "옛 자막")]).unwrap();

    // Assert
    assert_eq!(
        late,
        SegmentUpsert::Stale {
            indexed_revision: 5
        }
    );
    idx.commit().unwrap();
    assert_eq!(texts(&h, "새"), vec![(1, 0)]);
    assert!(texts(&h, "옛").is_empty());
    // 같은 revision 은 멱등 재적용
    assert_eq!(
        idx.replace_asset(1, 5, &[row(0, "새 자막")]).unwrap(),
        SegmentUpsert::Applied
    );
    idx.commit().unwrap();
    assert_eq!(idx.num_docs(), 1);
}

#[test]
fn t_moment_11_allowed_filter_applies_before_top_n() {
    // Arrange: 허용되지 않은 자산 1,500개의 고득점(짧은 필드) 일치 + 허용 자산 1개의 낮은 득점 일치
    let tmp = tempdir().unwrap();
    let idx = SegmentIndex::open_or_create(&tmp.path().join("s"), SegmentOptions::small()).unwrap();
    for id in 1..=1_500u64 {
        idx.add_unguarded(id, 1, &[row(0, "예산")]).unwrap();
    }
    idx.add_unguarded(
        9_999,
        1,
        &[row(0, "내년도 예산 관련 회의 일정과 안건 논의 결과 보고")],
    )
    .unwrap();
    idx.commit().unwrap();
    let h = SegmentHandle::for_index(&idx);

    // Act
    let unfiltered = h.top_hits("예산", all(), 1_000).unwrap();
    let filtered = h
        .top_hits("예산", Arc::new(|id| id == 9_999), 1_000)
        .unwrap();

    // Assert: 필터가 없으면 허용 자산이 상위 1,000 밖(대조군), 선적용하면 포함된다
    assert!(unfiltered.capped);
    assert_eq!(unfiltered.hits.len(), 1_000);
    assert!(unfiltered.hits.iter().all(|x| x.asset_id != 9_999));
    assert_eq!(filtered.hits.len(), 1);
    assert_eq!(filtered.hits[0].asset_id, 9_999);
    assert!(!filtered.capped);
    // 아무 자산도 허용하지 않으면 빈 결과
    assert!(
        h.top_hits("예산", Arc::new(|_| false), 1_000)
            .unwrap()
            .hits
            .is_empty()
    );
}

#[test]
fn t_moment_11b_results_are_sorted_by_score_then_asset_then_seq() {
    let tmp = tempdir().unwrap();
    let idx = SegmentIndex::open_or_create(&tmp.path().join("s"), SegmentOptions::small()).unwrap();
    for id in [3u64, 1, 2] {
        idx.add_unguarded(id, 1, &[row(1, "예산"), row(0, "예산")])
            .unwrap();
    }
    idx.commit().unwrap();
    let h = SegmentHandle::for_index(&idx);
    let got = texts(&h, "예산");
    assert_eq!(got, vec![(1, 0), (1, 1), (2, 0), (2, 1), (3, 0), (3, 1)]);
}

#[test]
fn t_moment_13a_highlight_ranges_are_utf16_and_merged() {
    // 이모지(UTF-16 2 유닛)가 앞에 있어도 JS 문자열 인덱스와 일치해야 한다
    let toks: HashSet<String> = query_token_set("예산").unwrap();
    let text = "😀 내년 예산을 확정";
    let r = highlight_ranges(text, &toks).unwrap();
    let units: Vec<u16> = text.encode_utf16().collect();
    assert_eq!(r.len(), 1);
    let got = String::from_utf16(&units[r[0][0] as usize..r[0][1] as usize]).unwrap();
    assert_eq!(got, "예산");

    // 같은 단어가 붙어 있으면 한 범위로 합친다 / 질의 토큰이 없으면 없음
    let r = highlight_ranges("예산예산", &toks).unwrap();
    assert!(r.len() <= 1);
    assert!(highlight_ranges("날씨", &toks).unwrap().is_empty());
    assert!(
        highlight_ranges("예산", &HashSet::new())
            .unwrap()
            .is_empty()
    );
}
