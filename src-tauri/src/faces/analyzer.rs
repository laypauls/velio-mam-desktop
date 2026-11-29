//! 로컬 얼굴 분석 어댑터 — 원본 디코딩(`mam-media`, 읽기 전용, 긴 변 1280) -> 검출·임베딩(`mam-ai`) -> 얼굴 조각 WebP.
//!
//! 네트워크를 쓰지 않는다. 모델은 `MAMData/models/<id>/model.onnx` 이며 처음 쓸 때 읽어 메모리에 둔다 (끄면 내려놓는다).
//! 오류는 고정 코드로만 바꾼다 — 경로·파일 이름을 담지 않는다.

use std::sync::{Arc, Mutex};

use image::DynamicImage;
use mam_ai::local::face::{EngineConfig, FaceEngine, SFACE_DIM, SFACE_MODEL_ID};
use mam_ai::models::{ModelStatus, ModelStore, ids};
use mam_core::faces::{
    FaceAnalyzer, FaceFailure, FaceMedia, FaceRequest, FailureKind, FoundFace, ModelInfo,
};
use mam_media::analysis::decode_image_for_analysis;
use mam_media::thumbnail::encode_webp;
use mam_media::{MediaError, MediaTools};

/// 분석 입력의 긴 변 (P0: 이보다 작으면 작은 얼굴을 놓친다)
pub const INPUT_EDGE: u32 = 1280;
/// 벡터와 함께 기록하는 모델 조합 버전 — 검출기나 인식기가 바뀌면 올리고 새 벡터 파일을 쓴다
const MODEL_VERSION: &str = "yunet-2026may+sface-2021dec";
const THREADS: usize = 2;

pub struct LocalFaceAnalyzer {
    tools: Arc<MediaTools>,
    store: Arc<ModelStore>,
    engine: Mutex<Option<Arc<FaceEngine>>>,
}

impl LocalFaceAnalyzer {
    pub fn new(tools: Arc<MediaTools>, store: Arc<ModelStore>) -> Arc<Self> {
        Arc::new(Self {
            tools,
            store,
            engine: Mutex::new(None),
        })
    }

    /// 읽어 둔 모델을 내려놓는다 (얼굴 인식을 끌 때 — 다시 쓰면 다시 읽는다).
    pub fn unload(&self) {
        *self.engine.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    fn engine(&self) -> Result<Arc<FaceEngine>, FaceFailure> {
        let mut guard = self.engine.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(e) = guard.as_ref() {
            return Ok(Arc::clone(e));
        }
        let path = |id: &str| match self.store.status(id) {
            Ok(ModelStatus::Ready(p)) => {
                p.file("model.onnx").map(std::path::Path::to_path_buf).ok()
            }
            _ => None,
        };
        let (Some(det), Some(emb)) = (path(ids::FACE_DETECT), path(ids::FACE_EMBED)) else {
            return Err(FaceFailure::new(FailureKind::Skip, "model_missing"));
        };
        let engine = FaceEngine::load(&det, &emb, THREADS).map_err(|e| {
            tracing::warn!(%e, "cannot load the face models");
            FaceFailure::new(FailureKind::Retry, "model_load_failed")
        })?;
        let engine = Arc::new(engine);
        *guard = Some(Arc::clone(&engine));
        Ok(engine)
    }
}

/// 미디어 오류 -> 상태 코드. 일시적인 것(I/O·시간 초과)만 재시도한다.
fn classify(e: &MediaError) -> FaceFailure {
    match e {
        MediaError::Cancelled { .. } => FaceFailure::new(FailureKind::Cancelled, "cancelled"),
        MediaError::ToolNotFound { .. } => FaceFailure::new(FailureKind::Skip, "tool_missing"),
        MediaError::Io { .. } => FaceFailure::new(FailureKind::Retry, "io_transient"),
        MediaError::Timeout { .. } | MediaError::ToolFailed { .. } => {
            FaceFailure::new(FailureKind::Retry, "decode_transient")
        }
        _ => FaceFailure::new(FailureKind::Permanent, "decode_failed"),
    }
}

fn found(
    frame_ms: Option<i64>,
    hit: mam_ai::local::face::FaceHit,
) -> Result<FoundFace, FaceFailure> {
    let crop_webp = encode_webp(&DynamicImage::ImageRgb8(hit.crop))
        .map_err(|_| FaceFailure::new(FailureKind::Retry, "crop_encode_failed"))?;
    Ok(FoundFace {
        frame_ms,
        bbox: hit.bbox,
        det_score: hit.det_score,
        quality: hit.quality,
        embedding: hit.embedding,
        crop_webp,
    })
}

impl FaceAnalyzer for LocalFaceAnalyzer {
    fn model(&self) -> ModelInfo {
        ModelInfo {
            model_id: SFACE_MODEL_ID.into(),
            model_version: MODEL_VERSION.into(),
            dimension: SFACE_DIM,
        }
    }

    fn ready(&self) -> bool {
        [ids::FACE_DETECT, ids::FACE_EMBED]
            .iter()
            .all(|id| matches!(self.store.status(id), Ok(ModelStatus::Ready(_))))
    }

    fn analyze(
        &self,
        req: &FaceRequest,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Vec<FoundFace>, FaceFailure> {
        if cancel() {
            return Err(FaceFailure::new(FailureKind::Cancelled, "cancelled"));
        }
        let engine = self.engine()?;
        let cfg = EngineConfig::default();
        let run = |img: &image::RgbImage| -> Result<Vec<FoundFace>, FaceFailure> {
            let (hits, rejected) = engine.analyze_detailed(img, &cfg).map_err(|e| {
                tracing::warn!(%e, "face inference failed");
                FaceFailure::new(FailureKind::Retry, "inference_failed")
            })?;
            if rejected.total() > 0 {
                // 관문이 거른 얼굴 수만 남긴다 (얼굴 내용·경로 없음)
                tracing::debug!(
                    small = rejected.too_small,
                    low_score = rejected.low_score,
                    not_frontal = rejected.not_frontal,
                    blurry = rejected.blurry,
                    bad_light = rejected.bad_light,
                    "face quality gate rejected detections"
                );
            }
            hits.into_iter().map(|h| found(None, h)).collect()
        };
        match req.media {
            FaceMedia::Image => {
                let img = decode_image_for_analysis(&self.tools, &req.path, INPUT_EDGE)
                    .map_err(|e| classify(&e))?;
                run(&img)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    //! 분류: External failure (미디어 오류 -> 상태 코드) / Boundary (취소는 실패가 아니다)
    use std::time::Duration;

    use super::*;

    #[test]
    fn t_face_102_media_errors_map_to_retry_skip_permanent_or_cancel_without_paths() {
        // Arrange
        let io = MediaError::Io {
            path: std::path::PathBuf::from(r"D:\secret\folder\a.mp4"),
            source: std::io::Error::other("locked"),
        };
        let cases: Vec<(MediaError, FailureKind, &str)> = vec![
            (io, FailureKind::Retry, "io_transient"),
            (
                MediaError::Timeout {
                    tool: "ffmpeg",
                    timeout: Duration::from_secs(30),
                },
                FailureKind::Retry,
                "decode_transient",
            ),
            (
                MediaError::ToolNotFound {
                    tool: "ffmpeg",
                    searched: "x".into(),
                },
                FailureKind::Skip,
                "tool_missing",
            ),
            (
                MediaError::Cancelled { tool: "ffmpeg" },
                FailureKind::Cancelled,
                "cancelled",
            ),
            (
                MediaError::Decode("broken".into()),
                FailureKind::Permanent,
                "decode_failed",
            ),
            (
                MediaError::ImageTooLarge {
                    width: 1,
                    height: 1,
                    max_pixels: 0,
                },
                FailureKind::Permanent,
                "decode_failed",
            ),
        ];

        // Act / Assert: 코드는 고정 문자열이라 경로·파일명이 상태 행에 들어갈 수 없다
        for (err, kind, code) in cases {
            let f = classify(&err);
            assert_eq!((f.kind, f.code), (kind, code), "{err}");
            assert!(!f.code.contains("secret"));
        }
    }
}
