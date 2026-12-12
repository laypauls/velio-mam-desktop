//! 처리 실패의 읽기 쪽 계약 (T-jobretry-11 ~ 15) — 오류 코드 분류, 상세의 `processingFailures`, 작업 요약의 `scanErrors`·`retryable`.
//!
//! 분류: Business rule (11, 12, 15) / Happy·Boundary (13) / Boundary·Time (14: 같은 상태 번호·2초 이내는 DB 를 다시 읽지 않는다).
//! 실제 SQLite(마이그레이션 적용). 12 의 누출 가드: 실패 원문의 경로·계정명이 직렬화 JSON 에 없어야 한다.

use crate::common;
use crate::job_retry::{fail_deriv, fail_hash, fail_job, image, seed_volumes, sql};

use std::time::Duration;

use common::env::Env;
use mam_core::ingest::failure_queries;
use mam_core::jobs::JobKind;
use mam_core::processing::failure_code::{
    ProcessingFailureCode as C, UNSUPPORTED_WHY, classify_stored, code_of,
};
use mam_core::query::{ProcessingFailure, ProcessingKind, asset_detail};
use mam_core::scan::record_error;
use mam_media::MediaError;

fn every_media_error() -> Vec<MediaError> {
    vec![
        MediaError::ToolNotFound {
            tool: "ffmpeg",
            searched: r"C:\tools\bin".into(),
        },
        MediaError::Timeout {
            tool: "ffprobe",
            timeout: Duration::from_secs(30),
        },
        MediaError::Cancelled { tool: "ffmpeg" },
        MediaError::OutputTooLarge {
            tool: "ffmpeg",
            limit: 1 << 20,
        },
        MediaError::ToolFailed {
            tool: "ffmpeg",
            code: Some(1),
            stderr: "Invalid data found when processing input".into(),
        },
        MediaError::Io {
            path: r"D:\media\a.mp4".into(),
            source: std::io::Error::from(std::io::ErrorKind::PermissionDenied),
        },
        MediaError::InvalidOutput("no streams".into()),
        MediaError::Decode("bad header".into()),
        MediaError::ImageTooLarge {
            width: 100_000,
            height: 100_000,
            max_pixels: 1 << 28,
        },
        MediaError::NoRawPreview,
        MediaError::Unsupported("no video stream"),
        MediaError::Encode("webp".into()),
    ]
}

#[test]
fn t_jobretry_11_every_media_error_variant_classifies_to_its_code_from_the_stored_text() {
    // Arrange / Act / Assert: 저장된 원문(Display)에서 읽은 코드 == 변종의 코드 (문구가 바뀌면 여기서 깨진다)
    for e in every_media_error() {
        assert_eq!(classify_stored(Some(&e.to_string())), code_of(&e), "{e}");
    }
    // 코드 표 (명세 §3)
    let table = [
        (MediaError::NoRawPreview, C::Unsupported),
        (MediaError::Decode("x".into()), C::Corrupt),
        (MediaError::Encode("x".into()), C::EncodeFailed),
        (
            MediaError::Timeout {
                tool: "ffmpeg",
                timeout: Duration::from_secs(1),
            },
            C::Timeout,
        ),
    ];
    for (e, code) in table {
        assert_eq!(code_of(&e), code);
    }
    // 메타 작업이 `failed` 로 남기는 정적 문구 (Display 가 아니라 `why` 그대로) 는 전부 unsupported
    for why in UNSUPPORTED_WHY {
        assert_eq!(classify_stored(Some(why)), C::Unsupported, "{why}");
        assert_eq!(code_of(&MediaError::Unsupported(why)), C::Unsupported);
    }
    // 알 수 없음·없음·빈 문자열은 other
    for text in [None, Some(""), Some("something else entirely")] {
        assert_eq!(classify_stored(text), C::Other, "{text:?}");
    }
    // 500자에서 잘려 "..." 가 붙은 원문도 접두로 분류된다
    let long = format!("image decode failed: {}...", "x".repeat(500));
    assert_eq!(classify_stored(Some(&long)), C::Corrupt);
    // 경로·stderr 안의 우연한 문구가 분류를 바꾸지 않는다
    let tricky = MediaError::ToolFailed {
        tool: "ffmpeg",
        code: Some(1),
        stderr: "timed out after 5s; executable not found".into(),
    };
    assert_eq!(classify_stored(Some(&tricky.to_string())), C::Corrupt);
    let path = MediaError::Io {
        path: r"D:\exited with code 1\a.mp4".into(),
        source: std::io::Error::from(std::io::ErrorKind::PermissionDenied),
    };
    assert_eq!(classify_stored(Some(&path.to_string())), C::Unreadable);
}

#[test]
fn t_jobretry_12_detail_exposes_failure_codes_only_never_the_raw_error_text() {
    // Arrange: 경로·계정명이 든 실패 원문 + 해시 실패
    let env = Env::new();
    seed_volumes(&env);
    image(&env, 1);
    image(&env, 2);
    sql(
        &env,
        r"INSERT INTO asset_derivatives (asset_id, kind, state, error, updated_at) VALUES
            (1, 'thumb', 'failed', 'image decode failed: C:\Users\bob\secret\photo.png', 0),
            (1, 'meta', 'failed', 'ffprobe executable not found (C:\Users\bob\tools)', 0),
            (1, 'strip', 'failed', 'io error on C:\Users\bob\strip', 0),
            (2, 'thumb', 'done', NULL, 0);",
    );
    fail_hash(&env, 1);

    // Act
    let (failing, clean) = env.read(|c| (asset_detail(c, 1).unwrap(), asset_detail(c, 2).unwrap()));

    // Assert: 메타 -> 썸네일 -> 해시 순, 스트립 실패는 대상 아님, 해시는 unreadable 고정
    assert_eq!(
        failing.processing_failures,
        vec![
            ProcessingFailure {
                kind: ProcessingKind::Meta,
                code: C::ToolMissing
            },
            ProcessingFailure {
                kind: ProcessingKind::Thumb,
                code: C::Corrupt
            },
            ProcessingFailure {
                kind: ProcessingKind::Hash,
                code: C::Unreadable
            },
        ]
    );
    assert!(clean.processing_failures.is_empty());
    // 누출 가드: 직렬화한 상세 어디에도 원문의 경로·계정명이 없다
    let json = serde_json::to_string(&failing).unwrap();
    for leak in ["bob", "secret", "photo.png", "tools", "decode failed"] {
        assert!(!json.contains(leak), "leaked {leak}");
    }
    assert!(json.contains(r#""processingFailures":[{"kind":"meta","code":"tool_missing"}"#));
}

fn add_scan_errors(env: &Env) -> i64 {
    std::fs::create_dir_all(env.path("lib")).unwrap();
    let folder = env
        .ingest
        .add_folder(env.path("lib").to_str().unwrap())
        .unwrap()
        .folder_id;
    env.pool
        .write(mam_db::Priority::High, move |c| {
            for rel in ["a", "b", "c"] {
                record_error(c, folder, rel, "io", "denied", 1).unwrap();
            }
            Ok(())
        })
        .unwrap();
    folder
}

#[test]
fn t_jobretry_13_summary_retryable_and_scan_errors_match_the_retry_and_list_baselines() {
    // Arrange: 메타 실패(파생물 2 + 같은 자산의 작업 실패 1 → 자산 2), 썸네일 1, 해시 실패(상태 + 작업, 같은 자산 → 1),
    //          ai 작업 실패 1, scene 실패 2, plugin 실패 1, 색인 실패(자산 2 에 이벤트 3)
    let env = Env::new();
    seed_volumes(&env);
    (1..=5).for_each(|i| image(&env, i));
    fail_deriv(&env, 1, "meta");
    fail_deriv(&env, 2, "meta");
    fail_job(&env, "meta", 2);
    fail_deriv(&env, 3, "thumb");
    fail_hash(&env, 4);
    fail_job(&env, "hash", 4);
    fail_job(&env, "ai", 5);
    fail_job(&env, "scene", 1);
    fail_job(&env, "scene", 2);
    fail_job(&env, "plugin", 3);
    sql(
        &env,
        "INSERT INTO search_outbox (asset_id, revision, event_type, status, created_at) VALUES
           (1, 1, 'upsert', 'failed', 0), (1, 2, 'upsert', 'failed', 0), (2, 1, 'upsert', 'failed', 0),
           (3, 1, 'upsert', 'done', 0);",
    );
    add_scan_errors(&env);
    env.ingest.jobs().notify();

    // Act
    let s = env.ingest.summary().unwrap();

    // Assert: 종류별 재시도 대상 수 (scan 키 없음, 0 도 키)
    let r = |k| s.retryable[&k];
    assert_eq!(r(JobKind::Meta), 2);
    assert_eq!(r(JobKind::Thumb), 1);
    assert_eq!(r(JobKind::Hash), 1);
    assert_eq!(r(JobKind::Index), 2, "자산 기준 (이벤트 3개, 자산 2개)");
    assert_eq!(r(JobKind::Ai), 1);
    assert_eq!(r(JobKind::Scene), 2);
    assert_eq!(r(JobKind::Plugin), 1);
    assert_eq!(s.retryable.len(), 7);
    assert!(!s.retryable.contains_key(&JobKind::Scan));
    // 상태 표시줄 오류 수 = 스캔 오류 목록의 total
    let (_, total, _) = env.ingest.list_scan_errors(None, 50).unwrap();
    assert_eq!((s.scan_errors, total), (3, 3));
    // 기존 `counts[].failed` 는 의미가 바뀌지 않았다 (`jobs` 표 기준)
    assert_eq!(s.counts[&JobKind::Meta].failed, 1);
    assert_eq!(s.counts[&JobKind::Thumb].failed, 0);

    // 해결 후 감소: 오류 하나 해결, 재시도로 처리 실패를 되돌리면 같은 합계가 줄어든다
    sql(
        &env,
        "UPDATE scan_errors SET resolved_at = 5 WHERE rel_path = 'a';",
    );
    env.ingest.retry_processing(None, None).unwrap();
    let after = env.ingest.summary().unwrap();
    let (_, total, _) = env.ingest.list_scan_errors(None, 50).unwrap();
    assert_eq!((after.scan_errors, total), (2, 2));
    assert_eq!(after.retryable[&JobKind::Meta], 0);
    assert_eq!(after.retryable[&JobKind::Thumb], 0);
    assert_eq!(after.retryable[&JobKind::Hash], 0);
    assert_eq!(
        after.retryable[&JobKind::Index],
        2,
        "색인은 이 경로 대상이 아니다"
    );
}

#[test]
fn t_jobretry_14_failure_counts_refresh_by_ttl_or_explicit_invalidation_not_by_generation() {
    // Arrange: 처음 요약 (캐시 채움) — 주입 시계 사용
    let env = Env::new();
    seed_volumes(&env);
    (1..=2).for_each(|i| image(&env, i));
    let thumbs = |env: &Env| env.ingest.summary().unwrap().retryable[&JobKind::Thumb];
    assert_eq!(thumbs(&env), 0);

    // Act / Assert: 작업 완료·실패가 올리는 상태 번호는 TTL 을 우회하지 않는다 (처리 중 4Hz 로 다시 세지 않는다)
    fail_deriv(&env, 1, "thumb");
    env.ingest.jobs().notify();
    assert_eq!(thumbs(&env), 0, "같은 시계 시각 — 다시 읽지 않는다");
    env.clock.advance(1_999);
    env.ingest.jobs().notify();
    assert_eq!(thumbs(&env), 0, "2초 이내");

    // 명시적 무효화는 다음 읽기를 즉시 갱신한다
    env.ingest.invalidate_failure_counts();
    assert_eq!(thumbs(&env), 1);

    // 2초가 지나면 다시 센다
    fail_deriv(&env, 2, "thumb");
    env.clock.advance(1_999);
    assert_eq!(thumbs(&env), 1);
    env.clock.advance(1);
    assert_eq!(thumbs(&env), 2);

    // 수동 재시도 경로는 스스로 무효화한다
    env.ingest.retry_processing(None, None).unwrap();
    assert_eq!(thumbs(&env), 0);
}

#[test]
fn t_jobretry_15_summary_queries_use_failed_row_indexes_never_full_scans() {
    // Arrange: 마이그레이션이 적용된 실제 DB
    let env = Env::new();
    let want = [
        ("scanErrors", "idx_scan_errors_open"),
        ("meta", "idx_asset_derivatives_failed"),
        ("thumb", "idx_asset_derivatives_failed"),
        ("hash", "idx_media_assets_hash_failed"),
        ("ai", "idx_ai_task_state_kind_state"),
        ("index", "idx_search_outbox_pending"),
    ];
    let queries = failure_queries();
    assert_eq!(queries.len(), want.len());

    for ((name, sql), (want_name, index)) in queries.iter().zip(want) {
        assert_eq!(*name, want_name);

        // Act
        let plan: Vec<String> = env.read(|c| {
            let mut stmt = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
            stmt.query_map([], |r| r.get::<_, String>(3))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        });

        // Assert: 명시한 인덱스를 쓰고, 큰 표를 인덱스 없이 훑지 않는다 (`SCAN <표>` 단독 줄 금지)
        let joined = plan.join("\n");
        assert!(joined.contains(index), "{name}\n{joined}");
        for line in &plan {
            for table in [
                "media_assets",
                "asset_derivatives",
                "jobs",
                "ai_task_state",
                "search_outbox",
                "scan_errors",
            ] {
                assert_ne!(
                    line,
                    &format!("SCAN {table}"),
                    "{name} scans {table}\n{joined}"
                );
            }
        }
    }
}
