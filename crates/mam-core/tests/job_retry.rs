//! 실패한 처리의 수동 재시도 (T-jobretry-01 ~ 10, 16) — 도메인 상태(`asset_derivatives`·`hash_state`·`jobs`)가 실제로 바뀌고
//! 되돌린 자산의 작업만 등록되는지 확인한다.
//!
//! 분류: Happy (01, 02, 09) / Boundary (03) / Business rule (04, 05, 16) / Concurrency (06, 07, 08) / Validation (10).
//! 실제 SQLite(마이그레이션 적용) + 수동 시계. 16 만 실제 작업 실행기·임시 볼륨·실제 이미지 디코딩을 쓴다.

use crate::common;

use std::fs;

use common::env::{Env, snapshot};
use common::proc_env::{ProcEnv, no_tools, png_bytes};
use mam_core::jobs::{JobKind, JobOutcome, NewJob};
use mam_core::processing::RetryReport;
use mam_core::scan::IngestError;
use mam_db::Priority;

const ALL: [JobKind; JobKind::COUNT] = JobKind::ALL;

pub(crate) fn sql(env: &Env, statements: &str) {
    let s = statements.to_owned();
    env.pool
        .write(Priority::High, move |c| {
            c.execute_batch(&s)?;
            Ok(())
        })
        .unwrap();
}

/// 볼륨 1(온라인)·2(오프라인)
pub(crate) fn seed_volumes(env: &Env) {
    sql(
        env,
        "INSERT INTO volumes (volume_id, kind, volume_key, last_mount_point, availability, last_seen_at)
         VALUES (1, 'fixed', 'v1', 'C:\\media', 'online', 0), (2, 'removable', 'v2', 'E:\\', 'offline', 0);",
    );
}

/// 위치가 있는 자산 하나 (`volume` 1 = 온라인, 2 = 오프라인)
pub(crate) fn asset(env: &Env, id: i64, media_type: &str, status: &str, volume: i64) {
    sql(
        env,
        &format!(
            "INSERT INTO media_assets (asset_id, media_type, status, file_size, modified_at, created_at, updated_at)
               VALUES ({id}, '{media_type}', '{status}', 10, 0, 0, 0);
             INSERT INTO file_locations (asset_id, volume_id, rel_path, path_key, last_seen_at)
               VALUES ({id}, {volume}, 'a{id}.bin', 'a{id}.bin', 0);"
        ),
    );
}

pub(crate) fn image(env: &Env, id: i64) {
    asset(env, id, "image", "active", 1);
}

pub(crate) fn fail_deriv(env: &Env, id: i64, kind: &str) {
    sql(
        env,
        &format!(
            "INSERT INTO asset_derivatives (asset_id, kind, state, error, updated_at)
             VALUES ({id}, '{kind}', 'failed', 'image decode failed: bad', 0);"
        ),
    );
}

pub(crate) fn fail_hash(env: &Env, id: i64) {
    sql(
        env,
        &format!("UPDATE media_assets SET hash_state = 'failed' WHERE asset_id = {id};"),
    );
}

pub(crate) fn fail_job(env: &Env, kind: &str, id: i64) {
    sql(
        env,
        &format!(
            "INSERT INTO jobs (kind, asset_id, priority, status, attempts, not_before, last_error, created_at, updated_at)
             VALUES ('{kind}', {id}, 20, 'failed', 5, 999, 'boom', 0, 0);"
        ),
    );
}

fn retry(env: &Env, kind: Option<JobKind>, asset: Option<i64>) -> Result<RetryReport, IngestError> {
    env.ingest.retry_processing(kind, asset)
}

fn rep(meta: usize, thumb: usize, hash: usize) -> RetryReport {
    RetryReport { meta, thumb, hash }
}

#[test]
fn t_jobretry_01_thumb_retry_resets_only_thumb_failures_and_registers_only_those_assets() {
    // Arrange: 1 = 썸네일·메타 실패, 2 = 썸네일 실패, 3 = 정상
    let env = Env::new();
    seed_volumes(&env);
    (1..=3).for_each(|i| image(&env, i));
    fail_deriv(&env, 1, "thumb");
    fail_deriv(&env, 1, "meta");
    fail_deriv(&env, 2, "thumb");

    // Act
    let r = retry(&env, Some(JobKind::Thumb), None).unwrap();

    // Assert: 썸네일 실패 행만 사라지고(= pending), 메타 실패는 그대로, 작업은 되돌린 두 자산에만
    assert_eq!(r, rep(0, 2, 0));
    assert_eq!(
        env.count("SELECT COUNT(*) FROM asset_derivatives WHERE kind = 'thumb'"),
        0
    );
    assert_eq!(
        env.count(
            "SELECT COUNT(*) FROM asset_derivatives WHERE kind = 'meta' AND state = 'failed'"
        ),
        1
    );
    assert_eq!(
        env.count("SELECT COUNT(*) FROM jobs WHERE kind = 'thumb' AND status = 'pending' AND asset_id IN (1, 2)"),
        2
    );
    assert_eq!(
        env.count("SELECT COUNT(*) FROM jobs"),
        2,
        "meta 작업 없음, 자산 3 에는 작업 없음"
    );
}

#[test]
fn t_jobretry_02_failed_hash_goes_back_to_pending_with_a_hash_job() {
    // Arrange
    let env = Env::new();
    seed_volumes(&env);
    (1..=2).for_each(|i| image(&env, i));
    fail_hash(&env, 1);

    // Act
    let r = retry(&env, Some(JobKind::Hash), None).unwrap();

    // Assert
    assert_eq!(r, rep(0, 0, 1));
    assert_eq!(
        env.count("SELECT COUNT(*) FROM media_assets WHERE hash_state = 'failed'"),
        0
    );
    assert_eq!(
        env.count(
            "SELECT COUNT(*) FROM jobs WHERE kind = 'hash' AND status = 'pending' AND asset_id = 1"
        ),
        1
    );
    assert_eq!(env.count("SELECT COUNT(*) FROM jobs"), 1);
}

#[test]
fn t_jobretry_03_no_failures_changes_nothing_and_never_runs_a_full_backfill() {
    // Arrange: 파생물 행이 없는 활성 자산 3개 — 이전 구현(끝에서 `backfill_jobs`)은 여기에 작업을 만들었다 (F2 회귀 가드)
    let env = Env::new();
    seed_volumes(&env);
    (1..=3).for_each(|i| image(&env, i));

    // Act
    let r = retry(&env, None, None).unwrap();

    // Assert
    assert_eq!(r, RetryReport::default());
    assert_eq!(env.count("SELECT COUNT(*) FROM jobs"), 0);
    assert_eq!(env.count("SELECT COUNT(*) FROM asset_derivatives"), 0);
}

#[test]
fn t_jobretry_04_audio_thumbs_and_inactive_assets_are_reset_but_get_no_job() {
    // Arrange: 1 = 음성, 2 = 대체된(superseded) 이미지, 3 = 영상 — 모두 썸네일 실패
    let env = Env::new();
    seed_volumes(&env);
    asset(&env, 1, "audio", "active", 1);
    asset(&env, 2, "image", "superseded", 1);
    asset(&env, 3, "video", "active", 1);
    (1..=3).for_each(|i| fail_deriv(&env, i, "thumb"));

    // Act
    let r = retry(&env, Some(JobKind::Thumb), None).unwrap();

    // Assert: 상태는 모두 되돌렸고 작업은 활성 비음성 자산(3)에만
    assert_eq!(r.thumb, 3);
    assert_eq!(
        env.count("SELECT COUNT(*) FROM asset_derivatives WHERE state = 'failed'"),
        0
    );
    assert_eq!(env.count("SELECT COUNT(*) FROM jobs"), 1);
    assert_eq!(
        env.count("SELECT asset_id FROM jobs WHERE kind = 'thumb'"),
        3
    );
}

#[test]
fn t_jobretry_05_failed_job_rows_are_reset_with_attempts_and_backoff_cleared() {
    // Arrange: meta·thumb·hash 의 failed 작업 행 + 처리와 무관한 scene 실패 행
    let env = Env::new();
    seed_volumes(&env);
    (1..=4).for_each(|i| image(&env, i));
    fail_job(&env, "meta", 1);
    fail_job(&env, "thumb", 2);
    fail_job(&env, "hash", 3);
    fail_job(&env, "scene", 4);

    // Act
    let r = retry(&env, None, None).unwrap();

    // Assert
    assert_eq!(r, rep(1, 1, 1));
    assert_eq!(
        env.count(
            "SELECT COUNT(*) FROM jobs WHERE kind IN ('meta','thumb','hash') AND status = 'pending' AND attempts = 0 AND not_before = 0"
        ),
        3
    );
    assert_eq!(
        env.count("SELECT COUNT(*) FROM jobs WHERE kind = 'scene' AND status = 'failed'"),
        1,
        "scene 은 이 경로의 대상이 아니다"
    );
}

#[test]
fn t_jobretry_05b_failed_row_with_a_pending_twin_is_dropped_not_left_failed_forever() {
    // Arrange: 같은 대상의 failed 행 + pending 행 (부분 UNIQUE 때문에 failed 를 pending 으로 올릴 수 없다)
    let env = Env::new();
    seed_volumes(&env);
    image(&env, 1);
    fail_job(&env, "thumb", 1);
    env.ingest
        .jobs()
        .enqueue(NewJob::for_asset(JobKind::Thumb, 1))
        .unwrap();

    // Act
    let r = retry(&env, Some(JobKind::Thumb), None).unwrap();

    // Assert: 실패 행이 사라지고 대기 행 하나만 남는다 — 실패 수가 영구히 남지 않는다
    assert_eq!(r.thumb, 0, "되돌린 행은 없다 (쌍둥이가 이미 일한다)");
    assert_eq!(
        env.count("SELECT COUNT(*) FROM jobs WHERE status = 'failed'"),
        0
    );
    assert_eq!(
        env.count("SELECT COUNT(*) FROM jobs WHERE status = 'pending'"),
        1
    );
}

#[test]
fn t_jobretry_06_second_call_is_a_noop_without_duplicate_pending_jobs() {
    // Arrange
    let env = Env::new();
    seed_volumes(&env);
    image(&env, 1);
    fail_deriv(&env, 1, "thumb");

    // Act
    let first = retry(&env, Some(JobKind::Thumb), None).unwrap();
    let second = retry(&env, Some(JobKind::Thumb), None).unwrap();

    // Assert
    assert_eq!(first, rep(0, 1, 0));
    assert_eq!(second, RetryReport::default());
    assert_eq!(
        env.count("SELECT COUNT(*) FROM jobs WHERE kind = 'thumb' AND asset_id = 1"),
        1
    );
}

#[test]
fn t_jobretry_07_retry_while_paused_queues_but_runs_only_after_resume() {
    // Arrange: 썸네일 종류 일시정지
    let env = Env::new();
    seed_volumes(&env);
    image(&env, 1);
    fail_deriv(&env, 1, "thumb");
    env.ingest.pause_jobs(Some(JobKind::Thumb)).unwrap();

    // Act
    retry(&env, Some(JobKind::Thumb), None).unwrap();
    let q = env.ingest.jobs();

    // Assert: 대기열에는 올라갔지만 일시정지 중에는 집지 않는다
    assert_eq!(
        env.count("SELECT COUNT(*) FROM jobs WHERE status = 'pending'"),
        1
    );
    assert!(q.claim_next(&ALL).unwrap().is_none());
    env.ingest.resume_jobs(Some(JobKind::Thumb)).unwrap();
    let job = q.claim_next(&ALL).unwrap().expect("resumed job is claimed");
    assert_eq!((job.kind, job.asset_id), (JobKind::Thumb, Some(1)));
    q.finish(&job, Ok(JobOutcome::Done)).unwrap();
    assert_eq!(env.count("SELECT COUNT(*) FROM jobs"), 0);
}

#[test]
fn t_jobretry_08_retry_while_the_same_asset_is_running_leaves_one_pending_twin() {
    // Arrange: 같은 자산의 썸네일 작업이 실행 중 + 그 자산의 썸네일 실패 기록
    let env = Env::new();
    seed_volumes(&env);
    image(&env, 1);
    let q = env.ingest.jobs();
    q.enqueue(NewJob::for_asset(JobKind::Thumb, 1)).unwrap();
    let running = q.claim_next(&ALL).unwrap().unwrap();
    fail_deriv(&env, 1, "thumb");

    // Act: 실행 중 부분 UNIQUE 는 running 을 막지 않으므로 대기 작업이 하나 더 생긴다 (오류 없음)
    let r = retry(&env, Some(JobKind::Thumb), None).unwrap();

    // Assert
    assert_eq!(r.thumb, 1);
    assert_eq!(
        env.count("SELECT COUNT(*) FROM jobs WHERE status = 'pending'"),
        1
    );
    assert_eq!(
        env.count("SELECT COUNT(*) FROM jobs WHERE status = 'running'"),
        1
    );
    // 실행 중이던 작업이 끝나도 대기 쌍둥이는 그대로 하나
    q.finish(&running, Ok(JobOutcome::Done)).unwrap();
    assert_eq!(
        env.count("SELECT COUNT(*) FROM jobs WHERE status = 'pending'"),
        1
    );
}

#[test]
fn t_jobretry_09_asset_retry_resets_only_that_asset() {
    // Arrange: 1 = 메타·썸네일·해시 실패, 2 = 썸네일·해시 실패
    let env = Env::new();
    seed_volumes(&env);
    (1..=2).for_each(|i| image(&env, i));
    fail_deriv(&env, 1, "meta");
    fail_deriv(&env, 1, "thumb");
    fail_hash(&env, 1);
    fail_deriv(&env, 2, "thumb");
    fail_hash(&env, 2);

    // Act
    let r = retry(&env, None, Some(1)).unwrap();

    // Assert
    assert_eq!(r, rep(1, 1, 1));
    assert_eq!(
        env.count("SELECT COUNT(*) FROM asset_derivatives WHERE asset_id = 2 AND state = 'failed'"),
        1
    );
    assert_eq!(
        env.count("SELECT hash_state = 'failed' FROM media_assets WHERE asset_id = 2"),
        1
    );
    assert_eq!(env.count("SELECT COUNT(*) FROM jobs WHERE asset_id = 2"), 0);
    assert_eq!(env.count("SELECT COUNT(*) FROM jobs WHERE asset_id = 1"), 3);
}

#[test]
fn t_jobretry_10_asset_retry_rejects_missing_inactive_gone_and_offline_assets_without_changes() {
    // Arrange: 1 = 없는 id 9999 / 2 = 대체됨 / 3 = 파일 없음 / 4 = 오프라인 볼륨 / 5 = 정상
    let env = Env::new();
    seed_volumes(&env);
    asset(&env, 2, "image", "superseded", 1);
    image(&env, 3);
    sql(
        &env,
        "UPDATE file_locations SET presence = 'missing' WHERE asset_id = 3;",
    );
    asset(&env, 4, "image", "active", 2);
    image(&env, 5);
    for id in [2, 3, 4, 5] {
        fail_deriv(&env, id, "thumb");
    }

    // Act / Assert
    for id in [9999, 2, 3] {
        assert!(
            matches!(retry(&env, None, Some(id)), Err(IngestError::NotFound)),
            "asset {id}"
        );
    }
    assert!(matches!(
        retry(&env, None, Some(4)),
        Err(IngestError::Offline)
    ));
    // 거부된 호출은 아무것도 바꾸지 않았다
    assert_eq!(
        env.count("SELECT COUNT(*) FROM asset_derivatives WHERE state = 'failed'"),
        4
    );
    assert_eq!(env.count("SELECT COUNT(*) FROM jobs"), 0);
    // 정상 자산은 된다
    assert_eq!(retry(&env, None, Some(5)).unwrap(), rep(0, 1, 0));
    // 실패가 없는 정상 자산에 다시 눌러도 오류가 아니다 (더블클릭 멱등)
    assert_eq!(retry(&env, None, Some(5)).unwrap(), RetryReport::default());
}

#[test]
fn t_jobretry_16_retry_reruns_the_real_pipeline_without_touching_the_originals() {
    // Arrange: 손상 이미지 1 + 정상 이미지 1 (임시 볼륨 안 — 사용자 폴더 접근 없음). 도구가 없어 디코딩 실패의 FFmpeg 폴백도 실패한다
    let p = ProcEnv::new(no_tools());
    p.put("lib/bad.png", b"this is definitely not a png");
    p.put("lib/ok.png", &png_bytes(64, 64));
    p.env
        .ingest
        .add_folder(p.env.path("lib").to_str().unwrap())
        .unwrap();
    p.env.ingest.start().unwrap();
    assert!(p.wait_idle(), "jobs did not drain:\n{}", p.jobs_dump());
    let (bad, ok) = (p.asset_of("bad.png"), p.asset_of("ok.png"));
    assert_eq!(p.deriv(bad, "thumb").unwrap().0, "failed");
    assert_eq!(p.deriv(ok, "thumb").unwrap().0, "done");
    let before = snapshot(&p.env.path("lib"));
    let stamp = format!(
        "SELECT updated_at FROM asset_derivatives WHERE asset_id = {bad} AND kind = 'thumb'"
    );
    let failed_at = p.env.count(&stamp);
    p.env.clock.advance(60_000);

    // Act: 수동 재시도 — 실패 표시가 사라지고(pending) 작업이 다시 돈다
    let r = p.env.ingest.retry_processing(None, None).unwrap();
    assert!(r.thumb >= 1, "{r:?}");
    assert!(p.wait_idle(), "jobs did not drain:\n{}", p.jobs_dump());
    p.shutdown();

    // Assert: 같은 손상 파일이라 다시 실패로 끝나지만, 원본 바이트·수정 시각·폴더 구성은 그대로이고 정상 자산은 영향이 없다
    assert_eq!(p.deriv(bad, "thumb").unwrap().0, "failed");
    assert!(
        p.env.count(&stamp) > failed_at,
        "다시 실행됐다 (실패 기록 시각이 갱신)"
    );
    assert_eq!(p.deriv(ok, "thumb").unwrap().0, "done");
    assert_eq!(snapshot(&p.env.path("lib")), before);
    assert!(fs::read_dir(p.env.path("lib")).unwrap().count() == 2);
    // 산출물은 cache 디렉터리에만 있다
    assert!(p.cache.join("thumbnails").exists());
}
