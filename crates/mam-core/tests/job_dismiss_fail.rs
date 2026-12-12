//! 처리 실패 정리·재시도 (T-dismiss-08 ~ 10, 12) — 정리(`dismissed`)가 집계·일괄 재시도에서만 빠지고 실패 원문 행은 남는지,
//! 자산 지정 재시도가 표시를 풀어 되돌리는지 확인한다.
//!
//! 분류: Business rule. 실제 SQLite + 수동 시계.

use crate::common;
use crate::job_dismiss::{job, jobs_of, marks};
use crate::job_retry::{fail_deriv, fail_hash, fail_job, image, seed_volumes, sql};

use common::env::Env;
use mam_core::jobs::JobKind;
use mam_core::processing::backfill_jobs;
use mam_core::query::{ProcessingKind, asset_detail};

pub(crate) fn retryable(env: &Env, kind: JobKind) -> u64 {
    env.ingest.summary().unwrap().retryable[&kind]
}

pub(crate) fn dismiss(env: &Env, kind: JobKind, ids: &[i64]) -> (u64, u64) {
    let r = env.ingest.dismiss_failed(kind, Some(ids)).unwrap();
    (r.dismissed, r.skipped)
}

/// 썸네일 실패 자산 1~n
pub(crate) fn failing_thumbs(n: i64) -> Env {
    let env = Env::new();
    seed_volumes(&env);
    for i in 1..=n {
        image(&env, i);
        fail_deriv(&env, i, "thumb");
    }
    env
}

#[test]
fn t_dismiss_08_dismiss_lowers_retryable_but_keeps_the_failure_rows_and_detail() {
    // Arrange: 1~3 = 파생물 실패, 4 = `jobs` 실패만
    let env = failing_thumbs(3);
    image(&env, 4);
    fail_job(&env, "thumb", 4);
    assert_eq!(retryable(&env, JobKind::Thumb), 4);

    // Act
    let (dismissed, skipped) = dismiss(&env, JobKind::Thumb, &[1, 2, 4]);

    // Assert: 집계는 즉시(캐시 무효화) 줄고, 실패 원문 행·상세의 `processingFailures` 는 유지된다
    assert_eq!((dismissed, skipped), (3, 0));
    assert_eq!(retryable(&env, JobKind::Thumb), 1);
    assert_eq!(
        env.count(
            "SELECT COUNT(*) FROM asset_derivatives WHERE kind = 'thumb' AND state = 'failed'"
        ),
        3
    );
    assert_eq!(jobs_of(&env, "thumb", "failed"), 1);
    assert_eq!(marks(&env, "thumb", "dismissed"), vec![1, 2, 4]);
    let detail = env.read(|c| asset_detail(c, 1).unwrap());
    assert_eq!(detail.processing_failures.len(), 1);
    // 같은 요청을 다시 보내면 건너뛴다 (멱등)
    assert_eq!(dismiss(&env, JobKind::Thumb, &[1, 2, 4]), (0, 3));
}

#[test]
fn t_dismiss_09_bulk_retry_skips_dismissed_and_reset_count_equals_retryable() {
    // Arrange: 썸네일 실패 1~3 (1 은 `jobs` 실패도 있다) + 해시 실패 4, 5
    let env = failing_thumbs(3);
    fail_job(&env, "thumb", 1);
    (4..=5).for_each(|i| image(&env, i));
    (4..=5).for_each(|i| fail_hash(&env, i));
    dismiss(&env, JobKind::Thumb, &[1]);
    dismiss(&env, JobKind::Hash, &[4]);
    let (thumb, hash) = (
        retryable(&env, JobKind::Thumb),
        retryable(&env, JobKind::Hash),
    );
    assert_eq!((thumb, hash), (2, 1));

    // Act: [실패 모두 재시도] 와 같은 경로
    let t = env
        .ingest
        .retry_processing(Some(JobKind::Thumb), None)
        .unwrap();
    let h = env
        .ingest
        .retry_processing(Some(JobKind::Hash), None)
        .unwrap();

    // Assert: 되돌린 수 == 집계, 정리한 자산 1(thumb)·4(hash)의 실패 행은 그대로
    assert_eq!((t.thumb as u64, h.hash as u64), (thumb, hash));
    assert_eq!(env.count("SELECT COUNT(*) FROM asset_derivatives WHERE kind = 'thumb' AND asset_id = 1 AND state = 'failed'"), 1);
    assert_eq!(
        jobs_of(&env, "thumb", "failed"),
        1,
        "정리한 자산의 실패 작업 행도 그대로"
    );
    assert_eq!(
        env.count("SELECT COUNT(*) FROM media_assets WHERE asset_id = 4 AND hash_state = 'failed'"),
        1
    );
    assert_eq!(
        env.count(
            "SELECT COUNT(*) FROM media_assets WHERE asset_id = 5 AND hash_state = 'pending'"
        ),
        1
    );
    assert_eq!(retryable(&env, JobKind::Thumb), 0);
}

#[test]
fn t_dismiss_10_asset_retry_clears_marks_and_reenqueues_cancelled_assets() {
    // Arrange: 1 = 썸네일 실패를 정리함 / 2 = 메타 대기를 지움 / 3 = 메타 대기를 지웠지만 이후 완료됨
    let env = failing_thumbs(1);
    (2..=3).for_each(|i| image(&env, i));
    job(&env, "meta", 2, "pending");
    job(&env, "meta", 3, "pending");
    dismiss(&env, JobKind::Thumb, &[1]);
    env.ingest.cancel_pending(JobKind::Meta).unwrap();
    sql(
        &env,
        "INSERT INTO asset_derivatives (asset_id, kind, state, updated_at) VALUES (3, 'meta', 'done', 0);",
    );
    let detail = |id| env.read(|c| asset_detail(c, id).unwrap());
    assert_eq!(detail(2).processing_cancelled, vec![ProcessingKind::Meta]);
    // 계약: camelCase 배열 (`AssetDetail.processingCancelled`)
    assert!(
        serde_json::to_string(&detail(2))
            .unwrap()
            .contains(r#""processingCancelled":["meta"]"#)
    );
    assert!(
        detail(3).processing_cancelled.is_empty(),
        "이후 처리가 끝났으면 배너에서 뺀다"
    );

    // Act: 상세 패널 [다시 시도·다시 처리] (`processing_retry_asset`)
    let r1 = env.ingest.retry_processing(None, Some(1)).unwrap();
    let r2 = env.ingest.retry_processing(None, Some(2)).unwrap();
    let r3 = env.ingest.retry_processing(None, Some(3)).unwrap();

    // Assert
    assert_eq!((r1.thumb, r2.meta, r3.meta), (1, 1, 0));
    assert_eq!(
        env.count("SELECT COUNT(*) FROM job_dismissals"),
        0,
        "자산 지정 재시도가 세 자산의 표시를 모두 푼다 (3 은 낡은 표시)"
    );
    assert_eq!(
        env.count(
            "SELECT COUNT(*) FROM jobs WHERE kind = 'thumb' AND asset_id = 1 AND status = 'pending'"
        ),
        1
    );
    assert_eq!(
        env.count(
            "SELECT COUNT(*) FROM jobs WHERE kind = 'meta' AND asset_id = 2 AND status = 'pending'"
        ),
        1
    );
    assert_eq!(
        env.count("SELECT COUNT(*) FROM jobs WHERE kind = 'meta' AND asset_id = 3"),
        0,
        "이미 처리된 자산은 다시 등록하지 않는다"
    );
    assert!(detail(2).processing_cancelled.is_empty());
}

#[test]
fn t_dismiss_12_a_new_asset_is_registered_without_marks() {
    // Arrange: 자산 1 은 메타 대기를 지움. 내용이 바뀌어 새 자산(2)이 생겼다
    let env = Env::new();
    seed_volumes(&env);
    image(&env, 1);
    job(&env, "meta", 1, "pending");
    env.ingest.cancel_pending(JobKind::Meta).unwrap();
    image(&env, 2);

    // Act: 재시작 백필
    let clock = env.clock.clone();
    backfill_jobs(&env.pool, move || mam_db::Clock::now_ms(&*clock)).unwrap();

    // Assert: 새 자산은 표시가 없어 등록되고 옛 자산은 건너뛴다
    assert_eq!(
        env.count("SELECT COUNT(*) FROM jobs WHERE kind = 'meta' AND asset_id = 2"),
        1
    );
    assert_eq!(
        env.count("SELECT COUNT(*) FROM jobs WHERE kind = 'meta' AND asset_id = 1"),
        0
    );
}
