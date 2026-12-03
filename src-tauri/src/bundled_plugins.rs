//! 동봉(기본 제공) 플러그인 — 소스 폴더 위치와 시작 시 reconcile 실행. 로직은 `mam_plugin_runtime`(`install/bundled.rs`)에 있다.
//!
//! debug 빌드는 저장소의 `bundled-plugins/` 를 직접 읽는다(개발 중 수정이 바로 보이되, 버전을 올려야 자동 업그레이드된다).
//! release 빌드는 설치 리소스(`resource_dir()/bundled-plugins`) — `tauri.conf.json` `bundle.resources` 가 채운다.

use std::path::PathBuf;
use std::sync::Arc;

use mam_plugin_runtime::PluginRuntime;
use tauri::AppHandle;

/// 동봉 플러그인 루트. 리소스 폴더를 알 수 없으면 `None`
pub fn bundled_root(app: &AppHandle) -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    {
        let _ = app;
        Some(PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../bundled-plugins"
        )))
    }
    #[cfg(not(debug_assertions))]
    {
        use tauri::Manager;
        // 리소스 안의 폴더 이름 — `tauri.conf.json` `bundle.resources` 의 대상 경로와 같다
        app.path()
            .resource_dir()
            .ok()
            .map(|d| d.join("bundled-plugins"))
    }
}

/// 목록을 읽어 두고(제거 시 "제거함" 기록에 쓴다) 별도 스레드에서 reconcile 한다 — UI·시작을 막지 않고, 실패는 로그만 남긴다
pub fn spawn_reconcile(app: &AppHandle, runtime: Arc<PluginRuntime>) {
    let Some(root) = bundled_root(app) else {
        tracing::warn!("cannot resolve the resource dir; skipping bundled plugins");
        return;
    };
    runtime.set_bundled_root(&root);
    let spawned = std::thread::Builder::new()
        .name("mam-plugin-bundled".into())
        .spawn(move || {
            let changed = runtime.reconcile_bundled(&root);
            tracing::info!(changed, "bundled plugins reconciled");
        });
    if let Err(e) = spawned {
        tracing::warn!(%e, "cannot start the bundled plugin thread");
    }
}

#[cfg(test)]
mod tests {
    // 분류: Happy(개발 실행의 동봉 폴더에 series-mapper 가 있다)
    #[test]
    fn t_pbundled_20_the_repo_bundled_folder_has_a_valid_series_mapper_manifest() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../bundled-plugins");
        let text = std::fs::read_to_string(root.join("series-mapper").join("plugin.json")).unwrap();
        assert!(
            text.replace("\r\n", "\n")
                .contains("\"id\": \"app.velio.series-mapper\"")
        );
    }
}
