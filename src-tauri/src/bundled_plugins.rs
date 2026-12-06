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

    // 분류: Business rule(동봉 리소스 목록·은퇴 계약) / Validation(manifest 필드) / Boundary(소스 폴더의 모든 설치 대상 파일이 리소스에 있다)
    #[test]
    fn t_pbundled_21_series_mapper_carries_tmdb_and_tmdb_mapper_is_retired_from_the_bundle() {
        // Arrange
        let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let bundled = manifest_dir.join("../bundled-plugins");
        let src = bundled.join("series-mapper");
        let read = |p: std::path::PathBuf| std::fs::read_to_string(p).unwrap().replace("\r\n", "\n");
        let plugin: serde_json::Value = serde_json::from_str(&read(src.join("plugin.json"))).unwrap();
        let conf_text = read(manifest_dir.join("tauri.conf.json"));
        let conf: serde_json::Value = serde_json::from_str(&conf_text).unwrap();
        let resources = conf["bundle"]["resources"].as_object().unwrap();

        // Act
        let listed: Vec<(&str, &str)> = resources
            .iter()
            .filter(|(k, _)| k.contains("bundled-plugins/series-mapper/"))
            .map(|(k, v)| (k.as_str(), v.as_str().unwrap()))
            .collect();

        // Assert — 3.0.0 manifest: TMDB 권한·비밀·설정 템플릿, 구성은 `series` 하나
        let perms: Vec<&str> = plugin["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert!(perms.contains(&"meta.tmdb"));
        assert_eq!(plugin["secrets"], serde_json::json!(["tmdbApiKey"]));
        assert_eq!(plugin["settings"], "settings.json");
        assert_eq!(plugin["contributes"]["providers"]["structure"].as_array().unwrap().len(), 1);
        // Assert — 설치에 필요한 파일(plugin.json·main.js·settings.json·plugin-api.d.ts·README.md·l10n/*)이 모두 같은 하위 경로로 리소스에 들어간다
        for name in ["plugin.json", "main.js", "settings.json", "README.md", "plugin-api.d.ts"] {
            assert!(src.join(name).is_file(), "missing source file {name}");
            assert!(
                listed.contains(&(
                    format!("../bundled-plugins/series-mapper/{name}").as_str(),
                    format!("bundled-plugins/series-mapper/{name}").as_str()
                )),
                "bundle resources lack {name}"
            );
        }
        assert!(listed.contains(&(
            "../bundled-plugins/series-mapper/l10n/*.json",
            "bundled-plugins/series-mapper/l10n/"
        )));
        assert!(src.join("l10n/ko.json").is_file() && src.join("l10n/en.json").is_file());
        // Assert — tmdb-mapper 은퇴: 소스 폴더도 번들 리소스도 없다 (설치본은 호스트가 끄기만 한다)
        assert!(!bundled.join("tmdb-mapper").exists(), "tmdb-mapper must not be bundled");
        assert!(!conf_text.contains("tmdb-mapper"), "tauri.conf.json still lists tmdb-mapper");
        assert!(
            mam_plugin_runtime::install::RETIRED_BUNDLED
                .iter()
                .any(|(from, into)| *from == "app.velio.tmdb-mapper" && *into == "app.velio.series-mapper")
        );
    }
}
