//! 설정 파일 열기 — 경로는 오직 `PluginRuntime::ensure_settings_file` 결과다(프론트가 경로를 줄 수 없다).
//! `ai/cli_open.rs`(https 전용 `UrlOpener`)와 공유하지 않는다 — 여기는 로컬 파일만 연다.
//!
//! `ShellExecute` 는 "연결 프로그램 없음" 을 다른 실패와 구분해 주지 않으므로 열기 실패는 모두 탐색기 위치 표시로 대체한다.

use std::io;
use std::path::Path;

use mam_core::plugin_files::is_reparse_point;
use mam_core::reuse::Launcher;

use crate::plugin_settings_dto::OpenAction;

/// 열기 직전에 일반 파일이고 재분석 지점(심볼릭 링크·정션)이 아님을 다시 확인한다 — 아니면 `InvalidInput`.
/// `open` 성공 → `Opened`, 실패 → `reveal` 성공 시 `Revealed`, 이것도 실패하면 그 오류.
pub fn open_settings_file(launcher: &dyn Launcher, path: &Path) -> io::Result<OpenAction> {
    let meta = std::fs::symlink_metadata(path)?;
    if !meta.is_file() || is_reparse_point(&meta) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "settings path is not a regular file",
        ));
    }
    match launcher.open(path) {
        Ok(()) => Ok(OpenAction::Opened),
        Err(open_err) => {
            tracing::info!(kind = ?open_err.kind(), "opening settings file failed, revealing instead");
            launcher.reveal(path).map(|()| OpenAction::Revealed)
        }
    }
}
