//! `jobs_retry_failed` 라우팅·계약 시험 — 가짜 `RetryOps` 로 순서·중단·오류 변환을, 공유 fixture 로 직렬화 계약을 잠근다.
//! 분류: T-jobretry-20 Happy(kind 별 라우팅) / 21 Validation / 22 External(중단·메시지 비노출) / 23 Business rule(계약 직렬화) /
//! 24 Business rule(`null` 순서·키 집합). 도메인 상태가 실제로 바뀌는지는 코어 시험(`mam-core/tests/job_retry.rs`)과
//! `search_maintenance_tests.rs`(index)가 실제 SQLite 로 확인한다 — AI·플러그인 서비스는 만들기 무거워 라우팅 호출만 본다.

use std::cell::RefCell;
use std::collections::BTreeMap;

use mam_core::ingest::{JobSummary, ScanProgressView};
use mam_core::jobs::{JobCounts, JobKind};
use mam_core::processing::RetryReport;
use mam_core::processing::failure_code::ProcessingFailureCode;
use mam_core::query::{ProcessingFailure, ProcessingKind};

use super::*;

const FIXTURE: &str = include_str!("job_retry_ipc_fixture.json");

fn summary() -> JobSummary {
    JobSummary {
        paused: false,
        paused_kinds: vec![JobKind::Thumb],
        counts: BTreeMap::from([
            (
                JobKind::Meta,
                JobCounts {
                    pending: 80,
                    running: 2,
                    failed: 0,
                },
            ),
            (
                JobKind::Thumb,
                JobCounts {
                    pending: 120,
                    running: 2,
                    failed: 0,
                },
            ),
        ]),
        scan: None::<ScanProgressView>,
        total_assets: 1200,
        scan_errors: 2,
        retryable: BTreeMap::from([
            (JobKind::Meta, 1),
            (JobKind::Thumb, 4),
            (JobKind::Hash, 0),
            (JobKind::Index, 27),
            (JobKind::Ai, 3),
            (JobKind::Scene, 0),
            (JobKind::Plugin, 0),
        ]),
    }
}

/// 호출 기록 + 지정한 경로에서 실패하는 가짜
struct Fake {
    calls: RefCell<Vec<String>>,
    fail_on: Option<&'static str>,
}

impl Fake {
    fn new(fail_on: Option<&'static str>) -> Self {
        Self {
            calls: RefCell::default(),
            fail_on,
        }
    }

    fn hit(&self, name: &str, n: u64) -> Result<u64, CommandError> {
        self.calls.borrow_mut().push(name.to_owned());
        if self.fail_on == Some(name) {
            // 경로·SQL 이 든 원인은 로그로만 가고 고정 문구만 나간다 (실제 변환기의 모양)
            return Err(CommandError::new(
                ErrorCode::Internal,
                "database operation failed",
            ));
        }
        Ok(n)
    }

    fn calls(&self) -> Vec<String> {
        self.calls.borrow().clone()
    }
}

impl RetryOps for Fake {
    fn processing(&self, kind: JobKind) -> Result<u64, CommandError> {
        self.hit(kind.as_str(), 2)
    }
    fn index(&self) -> Result<u64, CommandError> {
        self.hit("index", 5)
    }
    fn ai(&self) -> Result<u64, CommandError> {
        self.hit("ai", 3)
    }
    fn processing_assets(&self, kind: JobKind, ids: &[i64]) -> Result<(u64, u64), CommandError> {
        let n = self.hit(&format!("{}_assets", kind.as_str()), 0)?;
        Ok((ids.len() as u64 + n, 2))
    }
    fn ai_assets(&self, ids: &[i64]) -> Result<(u64, u64), CommandError> {
        let n = self.hit("ai_assets", 0)?;
        Ok((ids.len() as u64 + n, 1))
    }
    fn scene(&self) -> Result<u64, CommandError> {
        self.hit("scene", 0)
    }
    fn plugin(&self) -> Result<u64, CommandError> {
        self.hit("plugin", 7)
    }
    fn summary(&self) -> Result<JobSummary, CommandError> {
        self.calls.borrow_mut().push("summary".into());
        Ok(summary())
    }
}

#[test]
fn t_jobretry_20_each_kind_routes_to_exactly_its_domain_retry() {
    // Arrange / Act / Assert: 종류 하나만 요청하면 그 경로 + 요약만 호출되고 reset 에 그 키만 있다
    for (kind, route) in [
        (JobKind::Meta, "meta"),
        (JobKind::Thumb, "thumb"),
        (JobKind::Hash, "hash"),
        (JobKind::Index, "index"),
        (JobKind::Ai, "ai"),
        (JobKind::Scene, "scene"),
        (JobKind::Plugin, "plugin"),
    ] {
        let ops = Fake::new(None);
        let r = retry_failed(&ops, Some(kind), None).unwrap();
        assert_eq!(ops.calls(), vec![route.to_owned(), "summary".to_owned()]);
        assert_eq!(r.reset.keys().copied().collect::<Vec<_>>(), vec![kind]);
    }
}

#[test]
fn t_jobretry_21_scan_is_invalid_input_and_unknown_kinds_do_not_deserialize() {
    // Arrange
    let ops = Fake::new(None);

    // Act
    let e = retry_failed(&ops, Some(JobKind::Scan), None).unwrap_err();

    // Assert: 어떤 경로도 실행되지 않는다
    assert_eq!(e.code(), ErrorCode::InvalidInput);
    assert!(ops.calls().is_empty());
    // 알 수 없는 문자열·대소문자 다른 값은 역직렬화 단계에서 거부된다 (command 인자 `Option<JobKind>`)
    assert!(serde_json::from_str::<Option<JobKind>>("\"bogus\"").is_err());
    assert!(serde_json::from_str::<Option<JobKind>>("\"Thumb\"").is_err());
    assert_eq!(
        serde_json::from_str::<Option<JobKind>>("null").unwrap(),
        None
    );
    assert_eq!(
        serde_json::from_str::<Option<JobKind>>("\"thumb\"").unwrap(),
        Some(JobKind::Thumb)
    );
}

#[test]
fn t_jobretry_22_first_error_stops_later_kinds_and_message_has_no_path_or_sql() {
    // Arrange: index 에서 실패
    let ops = Fake::new(Some("index"));

    // Act
    let e = retry_failed(&ops, None, None).unwrap_err();

    // Assert: 앞 종류는 실행됐고(멱등이라 그대로 둔다) 뒤 종류·요약은 실행되지 않았다
    assert_eq!(ops.calls(), vec!["meta", "thumb", "hash", "index"]);
    assert_eq!(e.code(), ErrorCode::Internal);
    let json = serde_json::to_string(&e).unwrap();
    for leak in ["\\\\", ".db", "SELECT", "search_outbox", "C:"] {
        assert!(!json.contains(leak), "leaked {leak} in {json}");
    }
}

#[test]
fn t_jobretry_23_results_serialize_to_the_shared_ipc_fixture() {
    // Arrange: 공유 fixture (프론트 `ipc.test.ts` 가 같은 파일을 읽는다)
    let fixture: serde_json::Value = serde_json::from_str(FIXTURE).unwrap();
    assert_eq!(fixture.as_object().unwrap().len(), 3);

    // Act
    let result = RetryFailedResult {
        reset: BTreeMap::from([
            (JobKind::Meta, 0),
            (JobKind::Thumb, 4),
            (JobKind::Index, 27),
        ]),
        skipped: Some(2),
        summary: summary(),
    };
    let processing = ProcessingRetryResult {
        meta: false,
        thumb: true,
        hash: false,
    };
    let failures = [
        ProcessingFailure {
            kind: ProcessingKind::Meta,
            code: ProcessingFailureCode::ToolMissing,
        },
        ProcessingFailure {
            kind: ProcessingKind::Thumb,
            code: ProcessingFailureCode::Corrupt,
        },
        ProcessingFailure {
            kind: ProcessingKind::Hash,
            code: ProcessingFailureCode::Unreadable,
        },
    ];

    // Assert: 필드명 camelCase · 누락·추가 필드 없음 (JSON 값 동일)
    assert_eq!(
        serde_json::to_value(&result).unwrap(),
        fixture["retryFailedResult"]
    );
    assert_eq!(
        serde_json::to_value(processing).unwrap(),
        fixture["processingRetryResult"]
    );
    assert_eq!(
        serde_json::to_value(failures).unwrap(),
        fixture["processingFailures"]
    );
}

#[test]
fn t_jobretry_23b_processing_result_reports_only_kinds_that_were_reset() {
    // Arrange
    let report = RetryReport {
        meta: 0,
        thumb: 3,
        hash: 1,
    };

    // Act / Assert
    assert_eq!(
        ProcessingRetryResult::from(report),
        ProcessingRetryResult {
            meta: false,
            thumb: true,
            hash: true
        }
    );
    assert_eq!(
        ProcessingRetryResult::from(RetryReport::default()),
        ProcessingRetryResult::default()
    );
}

#[test]
fn t_jobretry_24_null_kind_runs_in_order_and_reset_has_no_scan_key() {
    // Arrange
    let ops = Fake::new(None);

    // Act
    let r = retry_failed(&ops, None, None).unwrap();

    // Assert
    assert_eq!(
        ops.calls(),
        vec![
            "meta", "thumb", "hash", "index", "ai", "scene", "plugin", "summary"
        ]
    );
    assert_eq!(r.reset.len(), 7);
    assert!(!r.reset.contains_key(&JobKind::Scan));
    assert_eq!(r.reset[&JobKind::Scene], 0, "0 도 키로 싣는다");
    assert_eq!(r.reset[&JobKind::Plugin], 7);
}

#[test]
fn t_jobretry_25_asset_ids_route_to_the_asset_paths_and_report_skipped() {
    // Arrange / Act: 종류별 자산 지정 경로 (중복·순서는 정리돼 전달된다)
    for (kind, route) in [
        (JobKind::Meta, "meta_assets"),
        (JobKind::Thumb, "thumb_assets"),
        (JobKind::Hash, "hash_assets"),
        (JobKind::Ai, "ai_assets"),
    ] {
        let ops = Fake::new(None);
        let r = retry_failed(&ops, Some(kind), Some(&[7, 3, 7])).unwrap();

        // Assert: 종류 일괄 경로(`meta` 등)는 부르지 않고, reset 키는 그 종류만, skipped 를 싣는다
        assert_eq!(ops.calls(), vec![route.to_owned(), "summary".to_owned()]);
        assert_eq!(r.reset, BTreeMap::from([(kind, 2)]));
        assert!(r.skipped.is_some());
    }
}

#[test]
fn t_jobretry_26_asset_ids_with_unsupported_kind_or_bad_ids_are_invalid_input() {
    // Arrange: kind 없음·4종 외·빈 배열·0 이하·10,001 개
    let too_many: Vec<i64> = (1..=10_001).collect();
    let cases: Vec<(Option<JobKind>, &[i64])> = vec![
        (None, &[1]),
        (Some(JobKind::Scan), &[1]),
        (Some(JobKind::Index), &[1]),
        (Some(JobKind::Scene), &[1]),
        (Some(JobKind::Plugin), &[1]),
        (Some(JobKind::Meta), &[]),
        (Some(JobKind::Meta), &[1, 0]),
        (Some(JobKind::Ai), &[-5]),
        (Some(JobKind::Thumb), &too_many),
    ];
    for (kind, ids) in cases {
        // Act
        let ops = Fake::new(None);
        let e = retry_failed(&ops, kind, Some(ids)).unwrap_err();

        // Assert: 어떤 경로도 실행되지 않는다
        assert_eq!(e.code(), ErrorCode::InvalidInput, "{kind:?}");
        assert!(ops.calls().is_empty());
    }
}
