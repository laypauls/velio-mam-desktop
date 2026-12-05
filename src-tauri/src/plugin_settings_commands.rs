//! 플러그인 설정 파일 command 2개 — `plugin_settings_status`(카드 상태)·`plugin_open_settings`([설정 열기]).
//! 도메인 로직은 `PluginRuntime::{settings_status, ensure_settings_file}` 에 있고, 여기서는 인자 검증·`spawn_blocking`·오류 변환만 한다.
//! 응답·오류 메시지에 설정 값·비밀·파서 메시지를 싣지 않는다(오류 종류·줄·열만). 열기 대상 경로는 `ensure_settings_file` 결과뿐이다.

use std::sync::Arc;

use mam_core::reuse::{Launcher, ShellLauncher};
use mam_plugin_runtime::{PluginRuntime, SettingsCmdError};
use tauri::State;

use crate::error::{CommandError, ErrorCode};
use crate::plugin_job_commands::id_arg;
use crate::plugin_settings_dto::{PluginSettingsOpenResult, PluginSettingsStatus};
use crate::plugin_settings_open::open_settings_file;

type Runtime<'a> = State<'a, Arc<PluginRuntime>>;

fn is_disk_full(e: &std::io::Error) -> bool {
    // ERROR_DISK_FULL(112), ERROR_HANDLE_DISK_FULL(39)
    e.kind() == std::io::ErrorKind::StorageFull || matches!(e.raw_os_error(), Some(112 | 39))
}

/// 설정 파일 오류 -> command 오류. 메시지는 정적이고 경로를 싣지 않는다 (`Io` 상세는 로그에만)
pub(crate) fn settings_error(e: SettingsCmdError) -> CommandError {
    match e {
        SettingsCmdError::NotInstalled => {
            CommandError::new(ErrorCode::NotFound, "plugin not installed")
        }
        SettingsCmdError::NotDeclared => {
            CommandError::new(ErrorCode::NotFound, "plugin settings are not declared")
        }
        SettingsCmdError::Unsafe => {
            CommandError::new(ErrorCode::Io, "settings file location is not safe")
        }
        SettingsCmdError::Io(io) => io_error(&io),
        SettingsCmdError::Db(p) => p.into(),
    }
}

fn io_error(io: &std::io::Error) -> CommandError {
    if is_disk_full(io) {
        CommandError::logged(
            ErrorCode::DiskFull,
            "not enough disk space",
            &io.kind_text(),
        )
    } else {
        CommandError::logged(ErrorCode::Io, "file operation failed", &io.kind_text())
    }
}

/// `io::Error` 의 Display 는 경로를 담을 수 있다 — 로그에도 종류·OS 코드만 남긴다
trait KindText {
    fn kind_text(&self) -> String;
}

impl KindText for std::io::Error {
    fn kind_text(&self) -> String {
        format!("{:?} (os error {:?})", self.kind(), self.raw_os_error())
    }
}

pub(crate) fn status_of(
    rt: &PluginRuntime,
    plugin_id: &str,
) -> Result<PluginSettingsStatus, CommandError> {
    id_arg(plugin_id)?;
    rt.settings_status(plugin_id)
        .map(Into::into)
        .map_err(settings_error)
}

pub(crate) fn open_of(
    rt: &PluginRuntime,
    launcher: &dyn Launcher,
    plugin_id: &str,
) -> Result<PluginSettingsOpenResult, CommandError> {
    id_arg(plugin_id)?;
    let path = rt.ensure_settings_file(plugin_id).map_err(settings_error)?;
    let action = open_settings_file(launcher, &path).map_err(|e| io_error(&e))?;
    Ok(PluginSettingsOpenResult {
        action,
        path: path.to_string_lossy().into_owned(),
    })
}

async fn blocking<T, F>(f: F) -> Result<T, CommandError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, CommandError> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| {
        tracing::error!(%e, "blocking task failed");
        CommandError::internal()
    })?
}

/// 카드 상태 — 선언 여부·경로·오류(종류·줄·열)·알 수 없는/형식 불일치 키·비밀 상태·변경 여부. 값은 오지 않는다
#[tauri::command]
pub async fn plugin_settings_status(
    runtime: Runtime<'_>,
    plugin_id: String,
) -> Result<PluginSettingsStatus, CommandError> {
    id_arg(&plugin_id)?;
    let rt = Arc::clone(&runtime);
    blocking(move || status_of(&rt, &plugin_id)).await
}

/// [설정 열기] — 파일이 없으면 템플릿 원문으로 만들고 OS 기본 편집기로 연다(실패하면 탐색기에서 위치 표시)
#[tauri::command]
pub async fn plugin_open_settings(
    runtime: Runtime<'_>,
    plugin_id: String,
) -> Result<PluginSettingsOpenResult, CommandError> {
    id_arg(&plugin_id)?;
    let rt = Arc::clone(&runtime);
    blocking(move || open_of(&rt, &ShellLauncher, &plugin_id)).await
}

#[cfg(test)]
#[path = "plugin_settings_commands_tests.rs"]
mod tests;
