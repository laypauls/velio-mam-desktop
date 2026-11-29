//! 오류 타입과 입력 상한.

use mam_db::PoolError;

/// 한 번에 편집할 수 있는 얼굴 수 상한
pub const MAX_FACE_IDS: usize = 10_000;
/// 한 번에 다루는 인물 수 상한 (병합 원본·검색 필터)
pub const MAX_PERSON_IDS: usize = 100;
/// 인물 이름 최대 글자 수
pub const MAX_NAME_CHARS: usize = 100;

/// 얼굴 기능 오류. 메시지에 인물 이름·파일 경로를 싣지 않는다 (command 경계에서 고정 코드로 바뀐다).
#[derive(Debug, thiserror::Error)]
pub enum FaceError {
    #[error(transparent)]
    Pool(#[from] PoolError),
    #[error("database error: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("face store I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("face vector store error: {0}")]
    Vector(String),
    /// 잘못된 입력 (필드 이름만)
    #[error("invalid input: {0}")]
    Invalid(&'static str),
    #[error("not found")]
    NotFound,
    /// 얼굴 기능이 꺼져 있다
    #[error("faces are disabled")]
    Disabled,
    #[error(transparent)]
    Queue(#[from] crate::jobs::JobsError),
    /// 원본 위치 해석 실패 (경로를 메시지에 싣지 않는다)
    #[error("source lookup failed")]
    Source,
}

impl From<crate::error::CoreError> for FaceError {
    fn from(_: crate::error::CoreError) -> Self {
        Self::Source
    }
}

impl From<mam_vector::VectorError> for FaceError {
    fn from(e: mam_vector::VectorError) -> Self {
        Self::Vector(e.to_string())
    }
}

impl From<mam_db::DbError> for FaceError {
    fn from(e: mam_db::DbError) -> Self {
        match e {
            mam_db::DbError::Sqlite(s) => Self::Sql(s),
            other => Self::Vector(other.to_string()),
        }
    }
}

pub type Result<T> = std::result::Result<T, FaceError>;
