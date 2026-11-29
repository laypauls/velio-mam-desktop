//! 얼굴 분석 어댑터 — 코어는 `mam-ai` 에 의존하지 않으므로 앱이 이 trait 를 구현한다 (디코딩·검출·임베딩·조각 인코딩).

use std::path::PathBuf;

/// 처리 대상 미디어 종류
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaceMedia {
    Image,
}

/// 분석 요청 — 경로는 원본(읽기 전용)이다. 대상은 이미지뿐이다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FaceRequest {
    pub asset_id: i64,
    pub media: FaceMedia,
    pub path: PathBuf,
}

/// 얼굴 하나. 상자는 입력 프레임 기준 0..1 (x, y, w, h), 벡터는 단위 길이.
#[derive(Debug, Clone, PartialEq)]
pub struct FoundFace {
    pub frame_ms: Option<i64>,
    pub bbox: [f32; 4],
    pub det_score: f32,
    pub quality: f32,
    pub embedding: Vec<f32>,
    /// 얼굴 조각 WebP (~128px)
    pub crop_webp: Vec<u8>,
}

/// 실패 분류 — 실행기가 상태·재시도를 정한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    /// 일시적 (I/O·시간 초과·사이드카) — 백오프 재시도, 한도 뒤 `failed`
    Retry,
    /// 지금은 할 수 없다 (모델 없음·형식 미지원) — `skipped`, 조건이 바뀌면 다시 대기
    Skip,
    /// 영구 실패 (손상 파일) — `failed`, 수동 재시도
    Permanent,
    /// 일시정지·종료로 중단 — 상태를 바꾸지 않고 양보
    Cancelled,
}

/// 실패. `code` 는 고정 문자열(`model_missing`·`decode_failed` 등)이며 경로·이름을 담지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FaceFailure {
    pub kind: FailureKind,
    pub code: &'static str,
}

impl FaceFailure {
    pub const fn new(kind: FailureKind, code: &'static str) -> Self {
        Self { kind, code }
    }
}

/// 이 분석기가 만드는 벡터의 모델 식별 (벡터 파일 경로·`faces` 행에 기록한다)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelInfo {
    pub model_id: String,
    pub model_version: String,
    pub dimension: usize,
}

pub trait FaceAnalyzer: Send + Sync {
    fn model(&self) -> ModelInfo;
    /// 모델 파일이 준비돼 있는가 (다운로드는 하지 않는다)
    fn ready(&self) -> bool;
    /// `cancel()` 이 true 가 되면 가능한 빨리 `Cancelled` 로 끝낸다. 얼굴이 없으면 빈 목록(성공).
    fn analyze(
        &self,
        req: &FaceRequest,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Vec<FoundFace>, FaceFailure>;
}
