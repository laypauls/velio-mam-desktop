//! manifest 에 선언된 값의 읽기 전용 조회 — 활성 여부와 무관한 선언(권한)과, 실행 가능한 플러그인의 구성 provider 목록.
//! TMDB IPC 가 "이 플러그인이 `meta.tmdb` 를 선언했는가"(꺼져 있어도 동의·키 확인은 켜기 전에 한다)와
//! 전송 범위 판정이 구성 provider 를 찾는 데 쓴다.

use super::PluginRuntime;
use crate::api::Permission;

impl PluginRuntime {
    /// 설치돼 있고 패키지를 읽을 수 있는 플러그인이 `perm` 을 manifest 에 선언했는가 (꺼져 있어도 참 — 허용 여부와 무관)
    pub fn declares_permission(&self, plugin: &str, perm: Permission) -> bool {
        self.entry(plugin)
            .and_then(|e| e.pkg.clone())
            .is_some_and(|p| p.manifest.permissions.contains(&perm))
    }

    /// 실행 가능한(상태 Ok·활성) 플러그인의 구성 provider id (선언 순). 아니면 비어 있다
    pub fn structure_provider_ids(&self, plugin: &str) -> Vec<String> {
        let Ok(entry) = self.runnable(plugin) else {
            return Vec::new();
        };
        entry.pkg.as_ref().map_or_else(Vec::new, |p| {
            p.manifest
                .contributes
                .providers
                .structure
                .iter()
                .map(|s| s.id.to_string())
                .collect()
        })
    }
}
