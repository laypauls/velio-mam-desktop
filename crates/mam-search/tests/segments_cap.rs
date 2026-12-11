//! 구간 색인 보강 테스트 (색인 단위) - 빈 구간 자산은 변경 없음, 상한 표시는 n 개를 넘을 때만.
//! 분류: T-moment-24b Business rule / T-moment-25 Boundary(정확히 1,000 / 1,001)

use std::sync::Arc;

use mam_search::segments::{
    SegmentHandle, SegmentIndex, SegmentOptions, SegmentRow, SegmentUpsert,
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

#[test]
fn t_moment_24b_empty_rows_for_unindexed_asset_is_unchanged_and_delete_reports_change() {
    let tmp = tempdir().unwrap();
    let idx = SegmentIndex::open_or_create(&tmp.path().join("s"), SegmentOptions::small()).unwrap();

    // 색인에 없는 자산 + 빈 구간/공백 구간 -> 아무것도 하지 않는다
    assert_eq!(
        idx.replace_asset(1, 1, &[]).unwrap(),
        SegmentUpsert::Unchanged
    );
    assert_eq!(
        idx.replace_asset(1, 1, &[row(0, "   ")]).unwrap(),
        SegmentUpsert::Unchanged
    );
    assert!(!idx.delete_asset(1).unwrap(), "nothing to delete");

    // 색인에 문서가 있으면 빈 구간으로 교체 = 삭제 (Applied), 대기 중 문서의 삭제도 변경으로 보고한다
    idx.replace_asset(2, 1, &[row(0, "예산")]).unwrap();
    idx.commit().unwrap();
    assert_eq!(
        idx.replace_asset(2, 2, &[]).unwrap(),
        SegmentUpsert::Applied
    );
    idx.commit().unwrap();
    assert_eq!(idx.num_docs(), 0);
    idx.replace_asset(3, 1, &[row(0, "예산")]).unwrap();
    assert!(idx.delete_asset(3).unwrap(), "pending doc counts as change");
}

#[test]
fn t_moment_25_capped_only_when_more_than_n_hits_exist() {
    let tmp = tempdir().unwrap();
    let idx = SegmentIndex::open_or_create(&tmp.path().join("s"), SegmentOptions::small()).unwrap();
    for id in 1..=1_000u64 {
        idx.add_unguarded(id, 1, &[row(0, "예산")]).unwrap();
    }
    idx.commit().unwrap();
    let h = SegmentHandle::for_index(&idx);
    let all: Arc<dyn Fn(u64) -> bool + Send + Sync> = Arc::new(|_| true);

    // 정확히 1,000 개 - 잘린 것이 아니다
    let exact = h.top_hits("예산", Arc::clone(&all), 1_000).unwrap();
    assert_eq!(exact.hits.len(), 1_000);
    assert!(!exact.capped);

    // 1,001 개 - 1,000 개만 돌려주고 capped
    idx.add_unguarded(1_001, 1, &[row(0, "예산")]).unwrap();
    idx.commit().unwrap();
    let over = h.top_hits("예산", all, 1_000).unwrap();
    assert_eq!(over.hits.len(), 1_000);
    assert!(over.capped);
    // 결정적 순서: 경계 동점은 asset_id 가 작은 쪽이 남는다
    assert_eq!(over.hits.last().unwrap().asset_id, 1_000);
}
