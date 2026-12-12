//! 정리·대기 삭제의 경계·동시성·재집계 (T-dismiss-13, 14, 19, 20).
//!
//! 분류: Boundary·Validation (13) / Concurrency (14) / Business rule (19, 20). 실제 SQLite + 수동 시계.

use crate::common;
use crate::job_dismiss::{job, jobs_of, marks};
use crate::job_dismiss_fail::{dismiss, failing_thumbs, retryable};
use crate::job_retry::{asset, fail_deriv, fail_job, image, seed_volumes};

use common::env::Env;
use mam_core::ingest::Ingest;
use mam_core::jobs::JobKind;
use mam_core::scan::IngestError;

#[test]
fn t_dismiss_13_boundaries_and_validation() {
    // Arrange
    let env = failing_thumbs(2);
    let invalid = |r: Result<_, IngestError>| matches!(r, Err(IngestError::InvalidInput(_)));
    let too_many: Vec<i64> = (1..=10_001).collect();

    // Act / Assert: 입력 검증 — 아무것도 바뀌지 않는다
    for kind in [
        JobKind::Scan,
        JobKind::Index,
        JobKind::Scene,
        JobKind::Plugin,
    ] {
        assert!(
            invalid(env.ingest.dismiss_failed(kind, None).map(|_| ())),
            "{kind:?}"
        );
        assert!(
            invalid(env.ingest.failed_list(kind, None, 10).map(|_| ())),
            "{kind:?}"
        );
    }
    for ids in [&[][..], &[0][..], &[1, -2][..], &too_many[..]] {
        assert!(invalid(
            env.ingest
                .dismiss_failed(JobKind::Thumb, Some(ids))
                .map(|_| ())
        ));
    }
    for (cursor, limit) in [(None, 0), (None, 501), (Some(0), 10), (Some(-1), 10)] {
        assert!(invalid(
            env.ingest
                .failed_list(JobKind::Thumb, cursor, limit)
                .map(|_| ())
        ));
    }
    // 없는 id 가 하나라도 있으면 not_found 이고 변경이 없다
    let e = env
        .ingest
        .dismiss_failed(JobKind::Thumb, Some(&[1, 999]))
        .unwrap_err();
    assert!(matches!(e, IngestError::NotFound));
    assert_eq!(env.count("SELECT COUNT(*) FROM job_dismissals"), 0);
    // 0건 성공: 실패가 없는 종류 전체 정리 / 존재하지만 실패 아닌 자산은 skipped
    assert_eq!(
        env.ingest
            .dismiss_failed(JobKind::Meta, None)
            .unwrap()
            .dismissed,
        0
    );
    image(&env, 3);
    assert_eq!(dismiss(&env, JobKind::Thumb, &[3]), (0, 1));
    // limit 경계는 통과
    assert_eq!(
        env.ingest
            .failed_list(JobKind::Thumb, None, 500)
            .unwrap()
            .items
            .len(),
        2
    );
    assert_eq!(
        env.ingest
            .failed_list(JobKind::Thumb, Some(1), 1)
            .unwrap()
            .items
            .len(),
        1
    );
}

#[test]
fn t_dismiss_14_concurrent_dismiss_and_cancel_are_idempotent_and_totals_match() {
    // Arrange: 썸네일 실패 10 + 대기 작업 20
    let env = failing_thumbs(10);
    (11..=30).for_each(|i| {
        image(&env, i);
        job(&env, "thumb", i, "pending");
    });
    let ingest: &Ingest = &env.ingest;
    let ids: Vec<i64> = (1..=10).collect();

    // Act: 두 스레드가 같은 요청을 동시에 보낸다
    let (dismissed, removed) = std::thread::scope(|s| {
        let d: Vec<_> = (0..2)
            .map(|_| s.spawn(|| ingest.dismiss_failed(JobKind::Thumb, Some(&ids)).unwrap()))
            .collect();
        let c: Vec<_> = (0..2)
            .map(|_| s.spawn(|| ingest.cancel_pending(JobKind::Thumb).unwrap()))
            .collect();
        (
            d.into_iter().map(|h| h.join().unwrap()).collect::<Vec<_>>(),
            c.into_iter().map(|h| h.join().unwrap()).collect::<Vec<_>>(),
        )
    });

    // Assert: 정리 합계 = 실패 수, 각 호출의 dismissed + skipped = 요청 수, 대기는 한 번만 지워진다
    assert_eq!(dismissed.iter().map(|r| r.dismissed).sum::<u64>(), 10);
    assert!(dismissed.iter().all(|r| r.dismissed + r.skipped == 10));
    assert_eq!(removed.iter().sum::<u64>(), 20);
    assert_eq!(marks(&env, "thumb", "dismissed").len(), 10);
    assert_eq!(marks(&env, "thumb", "cancelled").len(), 20);
}

#[test]
fn t_dismiss_19_a_cancelled_asset_whose_running_job_then_fails_is_counted_again() {
    // Arrange: 자산 1 의 썸네일 대기를 지움 (표시 `cancelled`) — 자산 2 는 지울 때 실행 중이라 남았다
    let env = Env::new();
    seed_volumes(&env);
    (1..=2).for_each(|i| image(&env, i));
    job(&env, "thumb", 1, "pending");
    job(&env, "thumb", 2, "running");
    job(&env, "thumb", 2, "pending");
    env.ingest.cancel_pending(JobKind::Thumb).unwrap();
    assert_eq!(
        marks(&env, "thumb", "cancelled"),
        vec![1],
        "실행 중이던 자산 2 는 표시하지 않는다"
    );

    // Act: 실행 중이던 작업이 실패로 끝남 + 지웠던 자산도 나중에 실패
    fail_deriv(&env, 2, "thumb");
    fail_deriv(&env, 1, "thumb");

    // Assert: `cancelled` 는 실패 집계를 가리지 않는다 (`dismissed` 만 뺀다)
    assert_eq!(retryable(&env, JobKind::Thumb), 2);
    let page = env.ingest.failed_list(JobKind::Thumb, None, 10).unwrap();
    assert_eq!(
        page.items.iter().map(|r| r.asset_id).collect::<Vec<_>>(),
        vec![1, 2]
    );
    // 오프라인 자산도 목록에 있다 (총계와 같은 기준)
    asset(&env, 3, "image", "active", 2);
    fail_deriv(&env, 3, "thumb");
    env.ingest.invalidate_failure_counts(); // SQL 로 직접 넣었으므로 집계 캐시를 비운다
    let page = env.ingest.failed_list(JobKind::Thumb, None, 10).unwrap();
    assert!(page.items.iter().find(|r| r.asset_id == 3).unwrap().offline);
    assert_eq!(page.total, retryable(&env, JobKind::Thumb));
}

#[test]
fn t_dismiss_20_job_row_retry_for_assets_resets_only_those_rows_even_if_dismissed() {
    // Arrange: 메타 `jobs` 실패 1·2, 1 은 정리함
    let env = Env::new();
    seed_volumes(&env);
    (1..=2).for_each(|i| {
        image(&env, i);
        fail_job(&env, "meta", i);
    });
    dismiss(&env, JobKind::Meta, &[1]);

    // Act
    let n = env
        .ingest
        .retry_failed_job_rows(JobKind::Meta, &[1])
        .unwrap();

    // Assert: 지정한 자산의 행만 되돌린다 (정리 표시가 있어도 — 자산 지정 재시도). 2 는 그대로
    assert_eq!(n, 1);
    assert_eq!(
        env.count(
            "SELECT COUNT(*) FROM jobs WHERE kind = 'meta' AND asset_id = 1 AND status = 'pending'"
        ),
        1
    );
    assert_eq!(jobs_of(&env, "meta", "failed"), 1);
    assert_eq!(
        env.ingest
            .retry_failed_job_rows(JobKind::Meta, &[99])
            .unwrap(),
        0
    );
}
