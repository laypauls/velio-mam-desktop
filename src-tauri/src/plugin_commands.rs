//! 플러그인 설치·관리 command 9개 (P6). 로직은 `mam_plugin_runtime::PluginRuntime` 에 있고 여기서는 인자 검증·로케일 읽기·
//! `spawn_blocking`·오류 변환(`plugin_errors.rs`)만 한다. 설치·제거·워커 호출은 블로킹이라 모든 본문이 `spawn_blocking` 에서 돈다.
//!
//! 오류 코드 표는 명세 §C3. 로케일은 command 가 설정 `language` 에서 읽는다(표시 언어 → `en` → id 순으로 번역을 찾는다).

use std::path::PathBuf;
use std::sync::Arc;

use mam_plugin_runtime::{
    BundledCopyResult, BundledPluginInfo, PluginCommandResult, PluginContributions, PluginInfo,
    PluginPreview, PluginRuntime, PluginScope,
};
use tauri::State;

use crate::error::{CommandError, ErrorCode};
use crate::storage_commands::Storage;

type Runtime<'a> = State<'a, Arc<PluginRuntime>>;
type Settings<'a> = State<'a, Arc<Storage>>;

/// 표시 언어 코드 — 설정을 읽지 못하면 `en`
pub(crate) fn language(storage: &Storage) -> String {
    storage
        .get_settings()
        .map_or_else(|_| "en".to_owned(), |v| v.settings.language)
}

/// 사용자가 고른 폴더 경로 문자열 -> `PathBuf`. 비었거나 NUL 이 있으면 `invalid_input`
fn dir_arg(dir: String) -> Result<PathBuf, CommandError> {
    if dir.is_empty() || dir.contains('\0') {
        return Err(CommandError::new(ErrorCode::InvalidInput, "invalid path"));
    }
    Ok(PathBuf::from(dir))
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

#[tauri::command]
pub async fn plugin_list(
    runtime: Runtime<'_>,
    storage: Settings<'_>,
) -> Result<Vec<PluginInfo>, CommandError> {
    let (rt, st) = (Arc::clone(&runtime), Arc::clone(&storage));
    blocking(move || Ok(rt.list(&language(&st)))).await
}

/// 설치 전 미리보기 — 폴더는 읽기만 한다
#[tauri::command]
pub async fn plugin_inspect_dir(
    runtime: Runtime<'_>,
    storage: Settings<'_>,
    dir: String,
) -> Result<PluginPreview, CommandError> {
    let dir = dir_arg(dir)?;
    let (rt, st) = (Arc::clone(&runtime), Arc::clone(&storage));
    blocking(move || Ok(rt.inspect_dir(&dir, &language(&st))?)).await
}

/// 설치·업그레이드. `expected_*` 는 미리보기에서 사용자가 본 값 — 그 사이 폴더가 바뀌었으면 `invalid_input`
#[tauri::command]
pub async fn plugin_install(
    runtime: Runtime<'_>,
    storage: Settings<'_>,
    dir: String,
    expected_id: String,
    expected_version: String,
    granted_permissions: Vec<String>,
) -> Result<PluginInfo, CommandError> {
    let dir = dir_arg(dir)?;
    let (rt, st) = (Arc::clone(&runtime), Arc::clone(&storage));
    blocking(move || {
        Ok(rt.install(
            &dir,
            &expected_id,
            &expected_version,
            granted_permissions,
            &language(&st),
        )?)
    })
    .await
}

#[tauri::command]
pub async fn plugin_set_enabled(
    runtime: Runtime<'_>,
    storage: Settings<'_>,
    plugin_id: String,
    enabled: bool,
) -> Result<PluginInfo, CommandError> {
    let (rt, st) = (Arc::clone(&runtime), Arc::clone(&storage));
    blocking(move || Ok(rt.set_enabled(&plugin_id, enabled, &language(&st))?)).await
}

/// 자동 처리 범위(콘텐츠 전체 / 선택한 관리 폴더) 변경 - 수동 실행에는 적용되지 않는다. 빈 폴더 목록·알 수 없는 폴더는 `invalid_input`
#[tauri::command]
pub async fn plugin_set_scope(
    runtime: Runtime<'_>,
    storage: Settings<'_>,
    plugin_id: String,
    scope: PluginScope,
) -> Result<PluginInfo, CommandError> {
    let (rt, st) = (Arc::clone(&runtime), Arc::clone(&storage));
    blocking(move || Ok(rt.set_scope(&plugin_id, scope, &language(&st))?)).await
}

#[tauri::command]
pub async fn plugin_grant_permissions(
    runtime: Runtime<'_>,
    storage: Settings<'_>,
    plugin_id: String,
    permissions: Vec<String>,
) -> Result<PluginInfo, CommandError> {
    let (rt, st) = (Arc::clone(&runtime), Arc::clone(&storage));
    blocking(move || Ok(rt.grant_permissions(&plugin_id, permissions, &language(&st))?)).await
}

/// 제거. `keep_data=false` 면 그 플러그인의 KV·작업 행도 지운다(배치) — 원본 미디어는 건드리지 않는다
#[tauri::command]
pub async fn plugin_uninstall(
    runtime: Runtime<'_>,
    plugin_id: String,
    keep_data: bool,
) -> Result<(), CommandError> {
    let rt = Arc::clone(&runtime);
    blocking(move || Ok(rt.uninstall(&plugin_id, keep_data)?)).await
}

/// 동봉(기본 제공) 플러그인 목록 — 설치·제거 상태 포함
#[tauri::command]
pub async fn plugin_list_bundled(
    runtime: Runtime<'_>,
    storage: Settings<'_>,
) -> Result<Vec<BundledPluginInfo>, CommandError> {
    let (rt, st) = (Arc::clone(&runtime), Arc::clone(&storage));
    blocking(move || Ok(rt.list_bundled(&language(&st)))).await
}

/// 동봉본을 다시 설치한다 (제거 기록 삭제, 꺼진 채). 사용자 설치본을 동봉본으로 되돌리는 데도 쓴다
#[tauri::command]
pub async fn plugin_reinstall_bundled(
    runtime: Runtime<'_>,
    storage: Settings<'_>,
    plugin_id: String,
) -> Result<PluginInfo, CommandError> {
    let (rt, st) = (Arc::clone(&runtime), Arc::clone(&storage));
    blocking(move || Ok(rt.reinstall_bundled(&plugin_id, &language(&st))?)).await
}

/// 이관 안내를 닫는다 (은퇴한 플러그인에서 연결을 이관받은 플러그인의 카드 안내) — 멱등. 통합 대상이 아닌 id 는 `not_found`
#[tauri::command]
pub async fn plugin_dismiss_merge_notice(
    runtime: Runtime<'_>,
    storage: Settings<'_>,
    plugin_id: String,
) -> Result<PluginInfo, CommandError> {
    let (rt, st) = (Arc::clone(&runtime), Arc::clone(&storage));
    blocking(move || Ok(rt.dismiss_merge_notice(&plugin_id, &language(&st))?)).await
}

/// 동봉 소스를 `dest_dir/<폴더>` 로 복사한다 (편집용). 관리 폴더·MAMData·백업 폴더와 겹치거나 이미 있으면 `invalid_input`
#[tauri::command]
pub async fn plugin_copy_bundled_source(
    runtime: Runtime<'_>,
    storage: Settings<'_>,
    plugin_id: String,
    dest_dir: String,
) -> Result<BundledCopyResult, CommandError> {
    let dest = dir_arg(dest_dir)?;
    let (rt, st) = (Arc::clone(&runtime), Arc::clone(&storage));
    let root = st.paths.root().to_path_buf();
    let protected = crate::plugin_job_commands::plugin_protected_source(st, root);
    blocking(move || {
        let path = rt.copy_bundled_source(&plugin_id, &dest, &*protected)?;
        Ok(BundledCopyResult {
            path: path.to_string_lossy().into_owned(),
        })
    })
    .await
}

/// 메뉴 명령 실행 — 선택 자산 0..=10,000개(중복 제거). 결과는 사용자에게 보일 짧은 메시지 또는 `null`
#[tauri::command]
pub async fn plugin_run_command(
    runtime: Runtime<'_>,
    plugin_id: String,
    command_id: String,
    asset_ids: Vec<i64>,
) -> Result<PluginCommandResult, CommandError> {
    let rt = Arc::clone(&runtime);
    blocking(move || Ok(rt.run_command(&plugin_id, &command_id, asset_ids)?)).await
}

/// 활성 플러그인의 메뉴 항목·내보내기 provider (번역된 title, `when` 은 원문)
#[tauri::command]
pub async fn plugin_contributions(
    runtime: Runtime<'_>,
    storage: Settings<'_>,
) -> Result<PluginContributions, CommandError> {
    let (rt, st) = (Arc::clone(&runtime), Arc::clone(&storage));
    blocking(move || Ok(rt.contributions(&language(&st)))).await
}

#[cfg(test)]
mod tests {
    // Categories: Validation (경로 인자)
    use super::*;

    #[test]
    fn t_ipc_plugin_00_dir_arg_rejects_empty_and_nul_paths() {
        assert_eq!(
            dir_arg(String::new()).unwrap_err().code(),
            ErrorCode::InvalidInput
        );
        assert_eq!(
            dir_arg("C:\\x\0y".into()).unwrap_err().code(),
            ErrorCode::InvalidInput
        );
        assert_eq!(
            dir_arg("C:\\plugins\\demo".into()).unwrap(),
            PathBuf::from("C:\\plugins\\demo")
        );
    }
}

#[cfg(test)]
#[path = "plugin_commands_tests.rs"]
mod contract_tests;
