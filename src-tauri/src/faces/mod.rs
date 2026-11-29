//! 얼굴 인식 앱 연결 — 설정(기본 꺼짐)·모델 다운로드·작업 등록·편집·삭제·이벤트. 로직은 `mam_core::faces`, 여기는 앱 상태와 command 경계다.
//!
//! 규칙: 꺼져 있으면 모델을 받지 않고 작업도 등록하지 않는다. 인물 이름은 로그·이벤트에 싣지 않는다 (이벤트는 `reason`·개수만).
//! command 래퍼는 `faces_commands.rs`, 예약 루프는 [`runner`].

mod analyzer;
mod runner;
mod service;
mod types;

pub use analyzer::LocalFaceAnalyzer;
pub use runner::FaceRunner;
pub use service::{FaceService, FaceServiceDeps};
pub use types::*;

use crate::error::{CommandError, ErrorCode};
use mam_core::faces::FaceError;

impl From<FaceError> for CommandError {
    fn from(e: FaceError) -> Self {
        match e {
            FaceError::Invalid(what) => {
                Self::new(ErrorCode::InvalidInput, format!("invalid input: {what}"))
            }
            FaceError::NotFound => Self::new(ErrorCode::NotFound, "not found"),
            FaceError::Disabled => Self::new(ErrorCode::InvalidInput, "faces are disabled"),
            FaceError::Pool(e) => e.into(),
            // 원인은 로그에만 — 메시지에 인물 이름·경로가 없다
            other => Self::logged(ErrorCode::Internal, "face operation failed", &other),
        }
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_models;
