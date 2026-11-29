//! 얼굴 인식 command — 계약 정본 `src/lib/ipc-contract-faces.ts`. 로직은 `faces::FaceService` 에 있고 여기서는 `spawn_blocking`·인자 변환만 한다.
//! 인물 이름은 인자·결과로만 오가고 로그에 남기지 않는다. 일시정지·재개는 기존 `pause_jobs`/`resume_jobs`(kind `ai`)를 쓴다.

use std::sync::Arc;

use mam_core::faces::{AssetFace, FacePage, PersonCursor, PersonPage, PersonRef};
use tauri::State;

use crate::error::CommandError;
use crate::faces::{
    DeleteAllResult, EditResult, FaceService, FacesStatus, PersonDeleteResult, SetEnabledArgs,
};

type Svc<'a> = State<'a, Arc<FaceService>>;

async fn blocking<T, F>(svc: &Svc<'_>, f: F) -> Result<T, CommandError>
where
    T: Send + 'static,
    F: FnOnce(&Arc<FaceService>) -> Result<T, CommandError> + Send + 'static,
{
    let svc = Arc::clone(svc);
    tauri::async_runtime::spawn_blocking(move || f(&svc))
        .await
        .map_err(|e| {
            tracing::error!(%e, "blocking task failed");
            CommandError::internal()
        })?
}

/// 페이지 크기 기본값 (상한은 코어가 보정한다)
const DEFAULT_LIMIT: usize = 60;

#[tauri::command]
pub async fn faces_get_status(svc: Svc<'_>) -> Result<FacesStatus, CommandError> {
    blocking(&svc, |s| s.status()).await
}

/// 켜려면 먼저 `faces_set_notice_accepted(true)` 가 필요하다 (아니면 `invalid_input`).
#[tauri::command]
pub async fn faces_set_enabled(
    svc: Svc<'_>,
    enabled: bool,
    delete_data: Option<bool>,
) -> Result<FacesStatus, CommandError> {
    let args = SetEnabledArgs {
        enabled,
        delete_data: delete_data.unwrap_or(false),
    };
    blocking(&svc, move |s| s.set_enabled(args)).await
}

/// `value` 는 0.40~0.70 (밖이거나 NaN 이면 `invalid_input`). 앞으로 묶는 얼굴에만 적용된다.
#[tauri::command]
pub async fn faces_set_group_threshold(
    svc: Svc<'_>,
    value: f64,
) -> Result<FacesStatus, CommandError> {
    blocking(&svc, move |s| s.set_group_threshold(value)).await
}

#[tauri::command]
pub async fn faces_set_notice_accepted(
    svc: Svc<'_>,
    accepted: bool,
) -> Result<FacesStatus, CommandError> {
    blocking(&svc, move |s| s.set_notice_accepted(accepted)).await
}

/// 실패한 얼굴 작업을 다시 대기시킨다. 다시 대기시킨 자산 수.
#[tauri::command]
pub async fn faces_retry_failed(svc: Svc<'_>) -> Result<usize, CommandError> {
    blocking(&svc, |s| s.retry_failed()).await
}

#[tauri::command]
pub async fn persons_list(
    svc: Svc<'_>,
    query: Option<String>,
    cursor: Option<PersonCursor>,
    limit: Option<usize>,
) -> Result<PersonPage, CommandError> {
    blocking(&svc, move |s| {
        s.persons(query, cursor, limit.unwrap_or(DEFAULT_LIMIT))
    })
    .await
}

/// id 로 인물 이름 조회 — 없는 id 는 빠지고, 100개 초과는 `invalid_input`
#[tauri::command]
pub async fn persons_get(
    svc: Svc<'_>,
    person_ids: Vec<i64>,
) -> Result<Vec<PersonRef>, CommandError> {
    blocking(&svc, move |s| s.persons_get(&person_ids)).await
}

/// `person_id = null` 은 미분류 얼굴
#[tauri::command]
pub async fn person_faces(
    svc: Svc<'_>,
    person_id: Option<i64>,
    after_face_id: Option<i64>,
    limit: Option<usize>,
) -> Result<FacePage, CommandError> {
    blocking(&svc, move |s| {
        s.person_faces(person_id, after_face_id, limit.unwrap_or(DEFAULT_LIMIT))
    })
    .await
}

#[tauri::command]
pub async fn asset_faces(svc: Svc<'_>, asset_id: i64) -> Result<Vec<AssetFace>, CommandError> {
    blocking(&svc, move |s| s.asset_faces(asset_id)).await
}

/// `name = null` 또는 빈 문자열이면 이름을 지운다
#[tauri::command]
pub async fn person_rename(
    svc: Svc<'_>,
    person_id: i64,
    name: Option<String>,
) -> Result<(), CommandError> {
    blocking(&svc, move |s| s.rename(person_id, name)).await
}

/// 인물 행만 삭제 — 얼굴은 미분류로 풀린다 (원본·얼굴 데이터는 유지)
#[tauri::command]
pub async fn person_delete(
    svc: Svc<'_>,
    person_id: i64,
) -> Result<PersonDeleteResult, CommandError> {
    blocking(&svc, move |s| s.delete_person(person_id)).await
}

#[tauri::command]
pub async fn persons_merge(
    svc: Svc<'_>,
    target_id: i64,
    source_ids: Vec<i64>,
) -> Result<EditResult, CommandError> {
    blocking(&svc, move |s| s.merge(target_id, &source_ids)).await
}

#[tauri::command]
pub async fn faces_split(svc: Svc<'_>, face_ids: Vec<i64>) -> Result<EditResult, CommandError> {
    blocking(&svc, move |s| s.split(&face_ids)).await
}

#[tauri::command]
pub async fn faces_move(
    svc: Svc<'_>,
    face_ids: Vec<i64>,
    person_id: i64,
) -> Result<EditResult, CommandError> {
    blocking(&svc, move |s| s.move_faces(&face_ids, person_id)).await
}

#[tauri::command]
pub async fn face_reject(
    svc: Svc<'_>,
    face_ids: Vec<i64>,
    person_id: i64,
) -> Result<EditResult, CommandError> {
    blocking(&svc, move |s| s.reject(&face_ids, person_id)).await
}

/// 인물 데이터 모두 삭제 + 기능 끄기 (원본·이전 백업은 그대로)
#[tauri::command]
pub async fn faces_delete_all(svc: Svc<'_>) -> Result<DeleteAllResult, CommandError> {
    blocking(&svc, |s| {
        let r = s.delete_all()?;
        Ok(DeleteAllResult {
            faces: r.faces,
            persons: r.persons,
        })
    })
    .await
}
