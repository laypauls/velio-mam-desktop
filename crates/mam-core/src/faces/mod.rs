//! 로컬 얼굴 인식 · 인물 묶기 (기본 꺼짐, 로컬 전용).
//!
//! - 얼굴 벡터 본문은 `MAMData/faces/<model_id>/raw.f16`, 위치·인물·사용자 판단은 SQLite (V32). 벡터는 `embeddings` 테이블에 섞지 않는다
//! - 작업 상태는 `face_task_state`, 대기열은 기존 `jobs.kind='ai'`(우선순위 55 = AI 분석 50 뒤) — [`FaceJobExecutor`] 가 AI 실행기를 감싼다
//! - 사용자 판단(`assign='user'`, `face_rejects`)은 자동 묶기가 덮어쓰지 않는다
//! - 인물 **이름은 SQLite 에만** 있다 — Tantivy 에는 person id 만 색인하고, 로그·오류·외부 AI 페이로드·플러그인 API 에 싣지 않는다
//! - 원본 미디어는 읽기만 한다 (얼굴 조각은 `cache/faces/` 에만 쓴다)

mod analyzer;
mod delete;
mod edit;
mod exec;
mod group;
mod hub;
mod outbox;
mod persist;
mod person;
mod query;
mod queue;
mod run;
mod settings;
mod store;
mod types;
mod verify;

pub use analyzer::{
    FaceAnalyzer, FaceFailure, FaceMedia, FaceRequest, FailureKind, FoundFace, ModelInfo,
};
pub use delete::DeleteReport;
pub use edit::EditOutcome;
pub use exec::FaceJobExecutor;
pub use group::{GROUP_BATCH, GROUP_MIN_QUALITY, GroupReport};
pub use hub::FaceHub;
pub use persist::Persisted;
pub use query::{
    AssetFace, COUNTS_SQL, FaceCounts, FacePage, FaceRow, MAX_PAGE, PERSONS_GET_SQL, PersonCursor,
    PersonPage, PersonRef, PersonRow,
};
pub use queue::{DISPATCH_BATCH, FaceScheduler};
pub use run::{FaceStep, StepOutcome};
pub use settings::{
    GROUP_THRESHOLD_DEFAULT, GROUP_THRESHOLD_MAX, GROUP_THRESHOLD_MIN, SETTING_ENABLED,
    SETTING_GROUP_THRESHOLD, SETTING_NOTICE, group_threshold, is_enabled, is_notice_accepted,
    normalize_group_threshold, set_enabled, set_group_threshold, set_notice_accepted,
};
pub use store::{crop_dir, crop_path, remove_crops, vectors_dir};
pub use types::{FaceError, MAX_FACE_IDS, MAX_NAME_CHARS, MAX_PERSON_IDS};
pub use verify::VerifyReport;

/// 얼굴 작업의 대기열 우선순위 — AI 분석(50)보다 늦다 (작을수록 먼저)
pub const FACE_JOB_PRIORITY: i64 = 55;
