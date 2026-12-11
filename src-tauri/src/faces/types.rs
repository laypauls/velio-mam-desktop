//! 얼굴 인식 IPC 계약 타입 (camelCase). TS 쪽 정본은 `src/lib/ipc-contract-faces.ts` — 바꾸면 양쪽을 함께 고친다.

use mam_core::faces::FaceCounts;
use serde::{Deserialize, Serialize};

pub const PROGRESS_EVENT: &str = "faces://progress";
pub const CHANGED_EVENT: &str = "faces://changed";

/// 얼굴 모델 하나의 준비 상태
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FaceModelStatus {
    pub model_id: String,
    pub name: String,
    pub size_bytes: u64,
    /// `missing` | `downloading` | `ready` | `failed`
    pub state: String,
    /// 0..1 (받는 중일 때만)
    pub progress: Option<f64>,
    pub error_code: Option<String>,
}

/// `faces_get_status`
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FacesStatus {
    pub enabled: bool,
    /// 처음 켤 때의 안내를 확인했는가 (켜려면 먼저 true 여야 한다)
    pub notice_accepted: bool,
    /// 자동 묶기 임계값(코사인, 0.40~0.70, 0.01 단위) — 앞으로 묶는 얼굴에만 적용된다
    pub group_threshold: f64,
    pub detector: FaceModelStatus,
    pub embedder: FaceModelStatus,
    pub counts: FaceCounts,
    /// AI 작업 종류(`ai`)가 일시정지 상태인가 (얼굴 작업은 그 대기열을 쓴다 — 재개는 기존 작업 제어)
    pub paused: bool,
}

/// `faces://progress` — 처리 중일 때 주기적으로(최대 ~0.2Hz) 보낸다
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FacesProgress {
    pub counts: FaceCounts,
    pub paused: bool,
}

/// `faces://changed` — 인물·얼굴 목록이 바뀌었다 (편집·자동 묶기·삭제·설정). 프론트는 목록을 다시 읽는다.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FacesChanged {
    /// `edit` | `auto` | `delete` | `settings`
    pub reason: &'static str,
}

/// `faces_set_enabled` 인자
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetEnabledArgs {
    pub enabled: bool,
    /// 끌 때 인물 데이터도 지운다 (켤 때는 무시)
    #[serde(default)]
    pub delete_data: bool,
}

/// `faces_delete_all` 결과
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteAllResult {
    pub faces: usize,
    pub persons: usize,
}

/// `person_delete` 결과
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonDeleteResult {
    /// 미분류로 풀린 얼굴 수
    pub released_faces: usize,
    /// 인물 구성이 바뀌어 다시 색인하는 자산 수
    pub changed_assets: usize,
}

/// 편집 결과 (`persons_merge`·`faces_split`·`faces_move`·`face_reject`)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditResult {
    /// 병합·이동·거부 = 대상 인물, 분리 = 새로 만든 인물
    pub person_id: Option<i64>,
    pub faces: usize,
}
