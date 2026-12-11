//! 그룹·폴더 변경 → TMDB 전송 범위 재판정 알림 (명세 §17.4 E4). 그룹 command(생성·수정·삭제)와 폴더 숨김·경로 이전 command 가
//! **성공했을 때만 정확히 1회** `TmdbService::scope_changed()` 를 부른다 — 실패하면 부르지 않는다. mam-core 의 그룹·수집 코드는 TMDB 를
//! 모른다(이 알림은 src-tauri 의 배선이다).
//!
//! command 본문(`*_notifying`)을 서비스 단위 함수로 둔 이유: Tauri `State` 없이 같은 코드를 시험하려는 것이다.

use std::sync::Arc;

use mam_core::ingest::{Ingest, RelocateOutcome};
use mam_core::library_groups::{LibraryGroupView, LibraryGroups};
use mam_core::plugin_struct::StructService;
use mam_core::scan::IngestError;
use mam_core::tmdb::TmdbService;

use crate::library_group_commands::{check_group_id, delete_group};

/// 성공한 변경을 TMDB 서비스에 알리는 배선 — 값 하나로 `State` 에 둔다
pub struct ScopeNotifier {
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl ScopeNotifier {
    /// 제품 구성 — `scope_changed()`(그룹 밖으로 미룬 요청을 지금 다시 판정 + 워커 깨움). 실패는 경고만 남긴다(10분 뒤 재판정이 있다)
    pub fn for_service(svc: Arc<TmdbService>) -> Self {
        Self::from_fn(Arc::new(move || {
            if let Err(e) = svc.scope_changed() {
                tracing::warn!(error = ?e, "tmdb scope wake failed; deferred requests are re-checked later");
            }
        }))
    }

    pub fn from_fn(wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self { wake }
    }

    pub fn changed(&self) {
        (self.wake)();
    }

    /// `Ok` 일 때만 한 번 알리고 결과를 그대로 돌려준다
    pub fn on_success<T, E>(&self, result: Result<T, E>) -> Result<T, E> {
        if result.is_ok() {
            self.changed();
        }
        result
    }
}

pub(crate) fn create_group_notifying(
    groups: &LibraryGroups,
    scope: &ScopeNotifier,
    name: &str,
    folder_ids: &[i64],
) -> Result<LibraryGroupView, IngestError> {
    scope.on_success(groups.create(name, folder_ids))
}

pub(crate) fn update_group_notifying(
    groups: &LibraryGroups,
    scope: &ScopeNotifier,
    group_id: i64,
    name: Option<&str>,
    folder_ids: Option<&[i64]>,
) -> Result<LibraryGroupView, IngestError> {
    let result = check_group_id(group_id).and_then(|id| groups.update(id, name, folder_ids));
    scope.on_success(result)
}

pub(crate) fn delete_group_notifying(
    groups: &LibraryGroups,
    structs: &StructService,
    scope: &ScopeNotifier,
    group_id: i64,
) -> Result<(), IngestError> {
    scope.on_success(delete_group(groups, structs, group_id))
}

pub(crate) fn set_folder_hidden_notifying(
    ingest: &Ingest,
    scope: &ScopeNotifier,
    folder_id: i64,
    hidden: bool,
) -> Result<(), IngestError> {
    scope.on_success(ingest.set_folder_hidden(folder_id, hidden))
}

pub(crate) fn relocate_folder_notifying(
    ingest: &Ingest,
    scope: &ScopeNotifier,
    folder_id: i64,
    new_path: &str,
) -> Result<RelocateOutcome, IngestError> {
    scope.on_success(ingest.relocate_folder(folder_id, new_path))
}

#[cfg(test)]
#[path = "tmdb_scope_tests.rs"]
mod tests;
