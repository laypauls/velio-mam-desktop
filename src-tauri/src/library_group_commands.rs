//! 라이브러리 그룹 command 5개 (명세 §5.1) — 그룹 = 이름 + 관리 폴더 연결인 표시용 묶음. 본문은
//! `mam_core::library_groups::LibraryGroups` 에 있고 여기서는 인자 변환·`spawn_blocking`·오류 변환만 한다.
//! 계약 정본: 프론트 `ipc-contract-groups.ts`, 래퍼 `ipc-groups.ts`, 공유 fixture `library_groups_ipc_fixture.json`.
//!
//! 쓰기는 코어가 `Priority::High`·`Immediate` 트랜잭션으로 한다(outbox·revision 없음 — 검색 색인과 무관). 오류는 기존
//! `IngestError -> CommandError` 표(`ingest_commands.rs`)를 따른다: `invalid_input` 의 메시지는 `invalid input: <필드>`
//! (프론트 `GroupDialog` 가 필드명 포함 여부로 입력 칸을 고른다), 새 `ErrorCode` 는 없다. 원본 파일은 건드리지 않는다.

use std::sync::Arc;

use mam_core::library_groups::{LibraryGroupView, LibraryGroups};
use mam_core::plugin_struct::StructService;
use mam_core::scan::IngestError;
use tauri::State;

use crate::error::CommandError;
use crate::ingest_commands::run_blocking;
use crate::tmdb_scope::{
    ScopeNotifier, create_group_notifying, delete_group_notifying, update_group_notifying,
};

type Groups<'a> = State<'a, Arc<LibraryGroups>>;

/// 그룹 번호는 1 부터다 (`AUTOINCREMENT`) — 0·음수는 없는 그룹이 아니라 잘못된 인자
pub(crate) fn check_group_id(group_id: i64) -> Result<i64, IngestError> {
    if group_id < 1 {
        return Err(IngestError::InvalidInput("groupId"));
    }
    Ok(group_id)
}

/// 그룹 삭제 본문 — 연결만 지운 뒤 그 그룹의 구성 집계 캐시를 비운다(메모리 회수. 번호는 다시 쓰이지 않아 정확성과 무관)
pub(crate) fn delete_group(
    groups: &LibraryGroups,
    structs: &StructService,
    group_id: i64,
) -> Result<(), IngestError> {
    groups.delete(check_group_id(group_id)?)?;
    structs.forget_group(group_id);
    Ok(())
}

/// 그룹 목록 (`sortOrder`, `groupId` 순)
#[tauri::command]
pub async fn library_groups_list(
    groups: Groups<'_>,
) -> Result<Vec<LibraryGroupView>, CommandError> {
    run_blocking(Arc::clone(&groups), |g| g.list()).await
}

/// 그룹 만들기 — `folder_ids` 는 비어 있어도 된다. 이름 중복은 `already_registered`. 성공하면 TMDB 전송 범위를 다시 판정하게 알린다
#[tauri::command]
pub async fn library_group_create(
    groups: Groups<'_>,
    scope: State<'_, Arc<ScopeNotifier>>,
    name: String,
    folder_ids: Vec<i64>,
) -> Result<LibraryGroupView, CommandError> {
    let scope = Arc::clone(&scope);
    run_blocking(Arc::clone(&groups), move |g| {
        create_group_notifying(g, &scope, &name, &folder_ids)
    })
    .await
}

/// 수정 — 준 것만 바꾼다(폴더는 전체 교체). 둘 다 생략하면 현재 값을 돌려준다. 성공하면 TMDB 전송 범위를 다시 판정하게 알린다
#[tauri::command]
pub async fn library_group_update(
    groups: Groups<'_>,
    scope: State<'_, Arc<ScopeNotifier>>,
    group_id: i64,
    name: Option<String>,
    folder_ids: Option<Vec<i64>>,
) -> Result<LibraryGroupView, CommandError> {
    let scope = Arc::clone(&scope);
    run_blocking(Arc::clone(&groups), move |g| {
        update_group_notifying(g, &scope, group_id, name.as_deref(), folder_ids.as_deref())
    })
    .await
}

/// 그룹과 연결만 삭제 — 폴더·파일·분류는 그대로 (비밀번호 없음: 원본과 무관). 성공하면 TMDB 전송 범위를 다시 판정하게 알린다
#[tauri::command]
pub async fn library_group_delete(
    groups: Groups<'_>,
    structs: State<'_, Arc<StructService>>,
    scope: State<'_, Arc<ScopeNotifier>>,
    group_id: i64,
) -> Result<(), CommandError> {
    let (structs, scope) = (Arc::clone(&structs), Arc::clone(&scope));
    run_blocking(Arc::clone(&groups), move |g| {
        delete_group_notifying(g, &structs, &scope, group_id)
    })
    .await
}

/// 재정렬 — `group_ids` 는 현재 그룹 전체의 순열이어야 한다(아니면 `invalid_input("groupIds")`)
#[tauri::command]
pub async fn library_group_reorder(
    groups: Groups<'_>,
    group_ids: Vec<i64>,
) -> Result<(), CommandError> {
    run_blocking(Arc::clone(&groups), move |g| g.reorder(&group_ids)).await
}

#[cfg(test)]
#[path = "library_group_commands_tests.rs"]
mod tests;
