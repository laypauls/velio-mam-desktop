//! 처리 실패 코드 — 상세 패널에 **코드만** 내보낸다 (`asset_derivatives.error` 원문은 경로·stderr 가 섞여 미노출, V3 결정).
//!
//! 저장은 기존처럼 `MediaError` 의 `Display` 원문이다. 읽을 때 [`classify_stored`] 가 문구로 분류한다 (마이그레이션 없이
//! 기존 행에도 적용). 문구가 바뀌어 분류가 조용히 `other` 로 떨어지지 않게 [`code_of`] 가 `MediaError` 변종을 **전수 match**
//! (`_` 없음 — 변종이 늘면 컴파일 오류) 하고, 시험이 모든 변종에서 `classify_stored(e.to_string()) == code_of(e)` 를 잠근다.

use mam_media::MediaError;
use serde::Serialize;

/// 프론트 계약 `ProcessingFailureCode` (snake_case 문자열)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessingFailureCode {
    ToolMissing,
    Timeout,
    Unreadable,
    Corrupt,
    TooLarge,
    Unsupported,
    EncodeFailed,
    Other,
}

impl ProcessingFailureCode {
    /// 직렬화와 같은 snake_case 문자열 (`serde(rename_all = "snake_case")` 와 일치 — 시험이 잠근다)
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ToolMissing => "tool_missing",
            Self::Timeout => "timeout",
            Self::Unreadable => "unreadable",
            Self::Corrupt => "corrupt",
            Self::TooLarge => "too_large",
            Self::Unsupported => "unsupported",
            Self::EncodeFailed => "encode_failed",
            Self::Other => "other",
        }
    }
}

/// 메타 작업이 `Verdict::Unsupported(why)` 를 `failed` 로 기록할 때 쓰는 정적 문구 (`MediaError::Unsupported` 생성 지점 전수).
/// Display 가 아니라 `why` 그대로 저장된다.
pub const UNSUPPORTED_WHY: [&str; 5] = [
    "no video stream",
    "unknown duration",
    "audio has no thumbnail",
    "not a supported media file",
    "WIC is only available on Windows",
];

/// 변종 -> 코드 (전수 match).
pub fn code_of(e: &MediaError) -> ProcessingFailureCode {
    use ProcessingFailureCode as C;
    match e {
        MediaError::ToolNotFound { .. } => C::ToolMissing,
        MediaError::Timeout { .. } => C::Timeout,
        MediaError::ImageTooLarge { .. } | MediaError::OutputTooLarge { .. } => C::TooLarge,
        MediaError::ToolFailed { .. } | MediaError::InvalidOutput(_) | MediaError::Decode(_) => {
            C::Corrupt
        }
        MediaError::NoRawPreview | MediaError::Unsupported(_) => C::Unsupported,
        MediaError::Encode(_) => C::EncodeFailed,
        MediaError::Io { .. } => C::Unreadable,
        // 기록되지 않는 변종 (양보로 끝난다) — 와도 알 수 없는 오류로 둔다
        MediaError::Cancelled { .. } => C::Other,
    }
}

/// 도구 이름이 앞에 붙는 문구(`"ffmpeg timed out after …"`)의 도구 이름 뒤 부분
fn after_tool(s: &str) -> &str {
    s.split_once(' ').map_or("", |(_, rest)| rest)
}

/// 저장된 오류 원문 -> 코드. `None`·알 수 없는 문구는 `Other`.
/// 접두가 고정인 문구를 먼저, 도구 이름이 앞서는 문구는 도구 이름 뒤에서만 본다 (경로·stderr 안의 우연한 일치를 피한다).
pub fn classify_stored(text: Option<&str>) -> ProcessingFailureCode {
    use ProcessingFailureCode as C;
    let Some(s) = text.map(str::trim) else {
        return C::Other;
    };
    if s.starts_with("io error on ") {
        return C::Unreadable;
    }
    if s.starts_with("image too large:") {
        return C::TooLarge;
    }
    if s.starts_with("invalid probe output:") || s.starts_with("image decode failed:") {
        return C::Corrupt;
    }
    if s.starts_with("no embedded preview found")
        || s.starts_with("no thumbnail for this media:")
        || UNSUPPORTED_WHY.contains(&s)
    {
        return C::Unsupported;
    }
    if s.starts_with("thumbnail encode failed:") {
        return C::EncodeFailed;
    }
    let rest = after_tool(s);
    if rest.starts_with("executable not found") {
        C::ToolMissing
    } else if rest.starts_with("timed out after") {
        C::Timeout
    } else if rest.starts_with("output exceeded") {
        C::TooLarge
    } else if rest.starts_with("exited with code") {
        C::Corrupt
    } else {
        C::Other
    }
}
