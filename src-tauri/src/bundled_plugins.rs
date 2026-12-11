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

    // 분류: Business rule(동봉 리소스 목록·은퇴 계약·버전) / Validation(manifest 필드) / Boundary(소스 폴더의 모든 설치 대상 파일이 리소스에 있다)
    #[test]
    fn t_pbundled_21_series_mapper_and_tmdb_ship_and_tmdb_mapper_is_retired_from_the_bundle() {
        // Arrange
        let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let bundled = manifest_dir.join("../bundled-plugins");
        let read =
            |p: std::path::PathBuf| std::fs::read_to_string(p).unwrap().replace("\r\n", "\n");
        let manifest = |name: &str| -> serde_json::Value {
            serde_json::from_str(&read(bundled.join(name).join("plugin.json"))).unwrap()
        };
        let conf_text = read(manifest_dir.join("tauri.conf.json"));
        let conf: serde_json::Value = serde_json::from_str(&conf_text).unwrap();
        let resources = conf["bundle"]["resources"].as_object().unwrap();
        let strs = |v: &serde_json::Value| -> Vec<String> {
            v.as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_str().unwrap().to_owned())
                .collect()
        };

        // Assert — series-mapper 4.0.0: 구성 전용(권한 2개·비밀 없음·`shape` 선언·보강 선언 없음)
        let sm = manifest("series-mapper");
        assert_eq!(sm["version"], "4.0.0");
        assert_eq!(
            strs(&sm["permissions"]),
            ["asset.read.metadata", "asset.read.location"]
        );
        assert!(
            sm.get("secrets").is_none(),
            "series-mapper no longer declares the TMDB secret"
        );
        assert_eq!(sm["settings"], "settings.json");
        let structure = sm["contributes"]["providers"]["structure"]
            .as_array()
            .unwrap();
        assert_eq!(structure.len(), 1);
        assert_eq!(structure[0]["shape"], "series");
        assert!(sm["contributes"]["providers"].get("enrichment").is_none());
        // Assert — tmdb 1.0.0: 보강 provider 하나(series·tmdb), 동의 전용 권한·비밀 선언
        let tm = manifest("tmdb");
        assert_eq!(
            (tm["id"].as_str(), tm["version"].as_str()),
            (Some("app.velio.tmdb"), Some("1.0.1"))
        );
        assert_eq!(strs(&tm["permissions"]), ["meta.tmdb"]);
        assert_eq!(strs(&tm["secrets"]), ["tmdbApiKey"]);
        assert_eq!(tm["settings"], "settings.json");
        let enrichment = tm["contributes"]["providers"]["enrichment"]
            .as_array()
            .unwrap();
        assert_eq!(enrichment.len(), 1);
        assert_eq!(
            (
                enrichment[0]["targetShape"].as_str(),
                enrichment[0]["source"].as_str()
            ),
            (Some("series"), Some("tmdb"))
        );
        // Assert — 이 앱 버전이 두 매니페스트의 `engines.mam` 을 만족한다 (개발 실행에서 Incompatible 이 되지 않는다)
        let app = semver::Version::parse(env!("CARGO_PKG_VERSION")).unwrap();
        assert_eq!(
            app.to_string(),
            conf["version"].as_str().unwrap(),
            "Cargo.toml and tauri.conf.json versions agree"
        );
        for m in [&sm, &tm] {
            let req = semver::VersionReq::parse(m["engines"]["mam"].as_str().unwrap()).unwrap();
            assert!(req.matches(&app), "app {app} must satisfy {req}");
        }
        // Assert — 설치에 필요한 파일(plugin.json·main.js·settings.json·plugin-api.d.ts·README.md·l10n/*)이 모두 같은 하위 경로로 리소스에 들어간다
        for plugin in ["series-mapper", "tmdb"] {
            let src = bundled.join(plugin);
            for name in [
                "plugin.json",
                "main.js",
                "settings.json",
                "README.md",
                "plugin-api.d.ts",
            ] {
                assert!(
                    src.join(name).is_file(),
                    "missing source file {plugin}/{name}"
                );
                assert_eq!(
                    resources
                        .get(&format!("../bundled-plugins/{plugin}/{name}"))
                        .and_then(|v| v.as_str()),
                    Some(format!("bundled-plugins/{plugin}/{name}").as_str()),
                    "bundle resources lack {plugin}/{name}"
                );
            }
            assert_eq!(
                resources
                    .get(&format!("../bundled-plugins/{plugin}/l10n/*.json"))
                    .and_then(|v| v.as_str()),
                Some(format!("bundled-plugins/{plugin}/l10n/").as_str())
            );
            assert!(src.join("l10n/ko.json").is_file() && src.join("l10n/en.json").is_file());
        }
        // Assert — 리소스에 없는 동봉 폴더가 없다 (동봉 폴더 = 번들 리소스의 플러그인 폴더)
        let mut folders: Vec<String> = std::fs::read_dir(&bundled)
            .unwrap()
            .flatten()
            .filter(|e| e.path().join("plugin.json").is_file())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        folders.sort();
        assert_eq!(folders, ["series-mapper", "tmdb"]);
        // Assert — tmdb-mapper 은퇴: 소스 폴더도 번들 리소스도 없다 (이미 설치된 사본은 호스트가 이관 뒤 끄고, 분리 이관까지 끝나면 시작 시 제거한다)
        assert!(
            !bundled.join("tmdb-mapper").exists(),
            "tmdb-mapper must not be bundled"
        );
        assert!(
            !conf_text.contains("tmdb-mapper"),
            "tauri.conf.json still lists tmdb-mapper"
        );
        assert!(
            mam_plugin_runtime::install::RETIRED_BUNDLED
                .iter()
                .any(|(from, into)| *from == "app.velio.tmdb-mapper"
                    && *into == "app.velio.series-mapper")
        );
    }
}
