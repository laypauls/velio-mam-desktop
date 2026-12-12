//! 5단계 command 라우팅·계약 시험 — 가짜 `DismissOps` 로 호출 순서·검증·오류 중단을, 공유 fixture 로 직렬화 계약을 잠근다.
//! 분류: T-ipc-dismiss-01 Business rule(계약 직렬화) / 02 Business rule(쓰기 뒤 요약 순서) / 03 Validation(목록 인자) /
//! 04 Validation·External(정리 인자·오류 중단). 도메인 상태 변화는 코어 시험(`mam-core/tests/job_dismiss*.rs`)이 실제 SQLite 로 확인한다.

use std::cell::RefCell;
use std::collections::BTreeMap;

use mam_core::ingest::{JobSummary, ScanProgressView};
use mam_core::jobs::dismiss::{FailedJobRow, FailedListPage};
use mam_core::jobs::{JobCounts, JobKind};

use super::*;
use crate::error::ErrorCode;

const FIXTURE: &str = include_str!("job_dismiss_ipc_fixture.json");

fn counts(thumb_pending: u64) -> BTreeMap<JobKind, JobCounts> {
    let c = |pending, running| JobCounts {
        pending,
        running,
        failed: 0,
    };
    BTreeMap::from([
        (JobKind::Meta, c(80, 2)),
        (JobKind::Thumb, c(thumb_pending, 2)),
    ])
}

fn summary(thumb_pending: u64, paused_kinds: Vec<JobKind>, thumb_retryable: u64) -> JobSummary {
    JobSummary {
        paused: false,
        paused_kinds,
        counts: counts(thumb_pending),
        scan: None::<ScanProgressView>,
        total_assets: 1200,
        scan_errors: 2,
        retryable: BTreeMap::from([
            (JobKind::Meta, 1),
            (JobKind::Thumb, thumb_retryable),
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
    fail_on: Option<(&'static str, ErrorCode)>,
}

impl Fake {
    fn new(fail_on: Option<(&'static str, ErrorCode)>) -> Self {
        Self {
            calls: RefCell::default(),
            fail_on,
        }
    }

    fn hit(&self, name: String) -> Result<(), CommandError> {
        let base = name.split(':').next().unwrap_or("").to_owned();
        self.calls.borrow_mut().push(name);
        match self.fail_on {
            Some((n, code)) if n == base => Err(CommandError::new(code, "failed")),
            _ => Ok(()),
        }
    }

    fn calls(&self) -> Vec<String> {
        self.calls.borrow().clone()
    }
}

impl DismissOps for Fake {
    fn cancel(&self, kind: JobKind) -> Result<u64, CommandError> {
        self.hit(format!("cancel:{}", kind.as_str()))?;
        Ok(120)
    }
    fn list(
        &self,
        kind: JobKind,
        cursor: Option<i64>,
        limit: u32,
    ) -> Result<FailedListPage, CommandError> {
        self.hit(format!("list:{}:{cursor:?}:{limit}", kind.as_str()))?;
        Ok(FailedListPage {
            items: Vec::new(),
            next_cursor: None,
            total: 0,
        })
    }
    fn dismiss(&self, kind: JobKind, ids: Option<&[i64]>) -> Result<(u64, u64), CommandError> {
        self.hit(format!("dismiss:{}:{ids:?}", kind.as_str()))?;
        Ok((2, 1))
    }
    fn summary(&self) -> Result<JobSummary, CommandError> {
        self.hit("summary".into())?;
        Ok(summary(0, vec![], 2))
    }
}

#[test]
fn t_ipc_dismiss_01_results_serialize_to_the_shared_ipc_fixture() {
    // Arrange: 공유 fixture (프론트 `ipc.test.ts` 가 같은 파일을 읽는다)
    let fixture: serde_json::Value = serde_json::from_str(FIXTURE).unwrap();
    assert_eq!(fixture.as_object().unwrap().len(), 3);
    let row = |asset_id, file_name: Option<&str>, code: &str, failed_at, offline| FailedJobRow {
        asset_id,
        file_name: file_name.map(str::to_owned),
        code: code.to_owned(),
        failed_at,
        offline,
    };

    // Act
    let cancel = CancelPendingResult {
        removed: 120,
        summary: summary(0, vec![JobKind::Thumb], 4),
    };
    let page = FailedListPage {
        items: vec![
            row(
                12,
                Some("clip_001.mov"),
                "unsupported",
                1_796_000_000_000,
                false,
            ),
            row(
                31,
                Some("IMG_2231.heic"),
                "corrupt",
                1_796_000_060_000,
                false,
            ),
            row(57, None, "unreadable", 1_796_000_120_000, true),
        ],
        next_cursor: Some(57),
        total: 51,
    };
    let dismiss = DismissFailedResult {
        dismissed: 2,
        skipped: 1,
        summary: summary(120, vec![], 2),
    };

    // Assert: 필드명 camelCase · 누락·추가 필드 없음 (JSON 값 동일)
    assert_eq!(
        serde_json::to_value(&cancel).unwrap(),
        fixture["cancelPendingResult"]
    );
    assert_eq!(
        serde_json::to_value(&page).unwrap(),
        fixture["failedListPage"]
    );
    assert_eq!(
        serde_json::to_value(&dismiss).unwrap(),
        fixture["dismissFailedResult"]
    );
}

#[test]
fn t_ipc_dismiss_02_cancel_runs_the_domain_call_then_summary_and_rejects_scan_and_index() {
    // Arrange / Act
    let ops = Fake::new(None);
    let r = cancel_pending(&ops, JobKind::Thumb).unwrap();

    // Assert: 쓰기 -> 요약 순서
    assert_eq!(ops.calls(), vec!["cancel:thumb", "summary"]);
    assert_eq!(r.removed, 120);
    // scan·index 는 어떤 호출도 없이 invalid_input
    for kind in [JobKind::Scan, JobKind::Index] {
        let ops = Fake::new(None);
        let e = cancel_pending(&ops, kind).unwrap_err();
        assert_eq!(e.code(), ErrorCode::InvalidInput);
        assert!(ops.calls().is_empty());
    }
    // 도메인 오류는 요약 호출 없이 전파된다
    let ops = Fake::new(Some(("cancel", ErrorCode::Internal)));
    assert_eq!(
        cancel_pending(&ops, JobKind::Ai).unwrap_err().code(),
        ErrorCode::Internal
    );
    assert_eq!(ops.calls(), vec!["cancel:ai"]);
}

#[test]
fn t_ipc_dismiss_03_list_arguments_are_validated_before_any_call() {
    // Arrange: (kind, cursor, limit) — 모두 거부돼야 한다
    let bad = [
        (JobKind::Scan, None, 10),
        (JobKind::Index, None, 10),
        (JobKind::Scene, None, 10),
        (JobKind::Plugin, None, 10),
        (JobKind::Meta, None, 0),
        (JobKind::Meta, None, 501),
        (JobKind::Meta, Some(0), 10),
        (JobKind::Meta, Some(-3), 10),
    ];
    for (kind, cursor, limit) in bad {
        // Act
        let ops = Fake::new(None);
        let e = failed_list(&ops, kind, cursor, limit).unwrap_err();

        // Assert
        assert_eq!(
            e.code(),
            ErrorCode::InvalidInput,
            "{kind:?} {cursor:?} {limit}"
        );
        assert!(ops.calls().is_empty());
    }
    // 경계값은 통과한다
    let ops = Fake::new(None);
    failed_list(&ops, JobKind::Ai, Some(1), 500).unwrap();
    failed_list(&ops, JobKind::Hash, None, 1).unwrap();
    assert_eq!(ops.calls(), vec!["list:ai:Some(1):500", "list:hash:None:1"]);
}

#[test]
fn t_ipc_dismiss_04_dismiss_arguments_and_error_stop() {
    // Arrange: 거부 대상 — 종류 4종 외, 빈 배열, 0 이하 id, 10,001 개
    let too_many: Vec<i64> = (1..=10_001).collect();
    let cases: Vec<(JobKind, Option<&[i64]>)> = vec![
        (JobKind::Scan, None),
        (JobKind::Index, None),
        (JobKind::Scene, None),
        (JobKind::Meta, Some(&[])),
        (JobKind::Meta, Some(&[1, 0])),
        (JobKind::Meta, Some(&[-1])),
        (JobKind::Meta, Some(&too_many)),
    ];
    for (kind, ids) in cases {
        // Act
        let ops = Fake::new(None);
        let e = dismiss_failed(&ops, kind, ids).unwrap_err();

        // Assert
        assert_eq!(e.code(), ErrorCode::InvalidInput);
        assert!(ops.calls().is_empty());
    }
    // 정상: 중복·순서는 정리돼 도메인에 전달된다. null = 종류 전체
    let ops = Fake::new(None);
    let r = dismiss_failed(&ops, JobKind::Thumb, Some(&[5, 3, 5])).unwrap();
    dismiss_failed(&ops, JobKind::Hash, None).unwrap();
    assert_eq!((r.dismissed, r.skipped), (2, 1));
    assert_eq!(
        ops.calls(),
        vec![
            "dismiss:thumb:Some([3, 5])",
            "summary",
            "dismiss:hash:None",
            "summary"
        ]
    );
    // 없는 id(not_found)는 요약 없이 전파된다
    let ops = Fake::new(Some(("dismiss", ErrorCode::NotFound)));
    let e = dismiss_failed(&ops, JobKind::Meta, Some(&[9])).unwrap_err();
    assert_eq!(e.code(), ErrorCode::NotFound);
    assert_eq!(ops.calls(), vec!["dismiss:meta:Some([9])"]);
}
