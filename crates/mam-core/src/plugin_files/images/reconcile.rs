//! 고아 정리 — `images/` 폴더와 `plugin_images` 행을 맞춘다 (파일은 파생 데이터, 행이 권위).
//!
//! 지우는 것: `<32hex>.webp` 가 아닌 항목, 행 없는 파일, 파일 없는 행. 폴더는 최대 [`MAX_ENTRIES`] 항목까지만 훑는다 —
//! 넘으면 보이지 않은 파일이 있으므로 행 정리는 건너뛴다. 레지스트리 행이 없으면(쓴 적 없는 플러그인) 행 정리를 건너뛴다
//! (읽기 경로는 `ensure` 하지 않는다).
//!
//! 세 단계로 나뉜다 — ① 행 목록 읽기(읽기 연결) ② 폴더 훑기·파일 삭제(**DB 연결 없이**) ③ 파일 없는 행 삭제(짧은 쓰기 트랜잭션).
//! 훑기가 100,000 항목까지 걸릴 수 있어 단일 쓰기 연결을 쥔 채 하지 않는다 (`PluginImageStore::reconcile_once` 가 단계를 직접 부른다).
//!
//! 임시 파일(`.<image_id>.<pid>.<seq>.tmp`) 중 [`TMP_GRACE`] 보다 어린 것은 지우지 않는다 — 다른 스레드가 쓰는 중일 수 있다.
//! 같은 플러그인의 저장과 정리가 겹치지 않게 하는 것은 호출자(저장소의 플러그인별 잠금)다. 이 모듈의 공개 함수는 잠금이 없다.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::time::{Duration, SystemTime};

use rusqlite::Connection;

use super::ImageId;
use super::store::ImageError;
use crate::plugin_files::layout::{LayoutError, PluginDataLayout, remove_entry};

const MAX_ENTRIES: usize = 100_000;
/// 이보다 어린 임시 파일은 쓰는 중으로 보고 남긴다 (오래된 것은 크래시 잔여물)
pub const TMP_GRACE: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReconcileReport {
    pub removed_files: usize,
    pub removed_rows: usize,
}

/// ① 단계 결과 — 레지스트리 행(없으면 `None`)과 그 플러그인의 이미지 행 id
pub(crate) struct RowSnapshot {
    pub plugin_ref: Option<i64>,
    pub row_ids: HashSet<String>,
}

/// ② 단계 결과 — 폴더에 남은(행과 짝이 맞는) 파일, 훑기가 잘렸는지, 지운 파일 수
pub(crate) struct ScanOutcome {
    pub present: HashSet<String>,
    pub truncated: bool,
    pub removed_files: usize,
}

fn db(e: rusqlite::Error) -> ImageError {
    ImageError::Db(e.to_string())
}

/// 사슬(루트 포함)이 안전한지 확인한다 — 정션·심볼릭이면 `UnsafePath`
fn check_safe(layout: &PluginDataLayout, plugin_id: &str) -> Result<(), ImageError> {
    layout
        .plugin_dir(plugin_id)
        .map_err(|_| ImageError::UnsafePath)?;
    layout.check_chain(plugin_id, true).map_err(|e| match e {
        LayoutError::Io(e) => ImageError::Io(e),
        _ => ImageError::UnsafePath,
    })
}

/// ① 행 목록 — 읽기만 한다
pub(crate) fn load_rows(conn: &Connection, plugin_id: &str) -> Result<RowSnapshot, ImageError> {
    let plugin_ref = mam_db::plugin_registry::lookup(conn, plugin_id).map_err(db)?;
    let row_ids = match plugin_ref {
        Some(r) => mam_db::plugin_images::list_ids(conn, r)
            .map_err(db)?
            .into_iter()
            .collect(),
        None => HashSet::new(),
    };
    Ok(RowSnapshot {
        plugin_ref,
        row_ids,
    })
}

/// 쓰는 중일 수 있는 임시 파일인가 — 저장소가 만드는 이름(`.…tmp`)이고 수정 시각이 [`TMP_GRACE`] 안
fn is_young_tmp(name: &str, meta: &fs::Metadata, now: SystemTime) -> bool {
    if !(name.starts_with('.') && name.ends_with(".tmp")) {
        return false;
    }
    match meta.modified() {
        // 미래 시각(시계 되감김)도 어린 것으로 본다
        Ok(m) => now.duration_since(m).map_or(true, |age| age < TMP_GRACE),
        Err(_) => true,
    }
}

/// ② 폴더 훑기 — 짝이 안 맞는 항목을 지운다. DB 연결을 쓰지 않는다
pub(crate) fn scan_and_remove_files(
    layout: &PluginDataLayout,
    plugin_id: &str,
    row_ids: &HashSet<String>,
    now: SystemTime,
) -> Result<ScanOutcome, ImageError> {
    check_safe(layout, plugin_id)?;
    let dir = layout
        .images_dir(plugin_id)
        .map_err(|_| ImageError::UnsafePath)?;
    let mut out = ScanOutcome {
        present: HashSet::new(),
        truncated: false,
        removed_files: 0,
    };
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(e.into()),
    };
    for (n, entry) in entries.enumerate() {
        if n >= MAX_ENTRIES {
            out.truncated = true;
            break;
        }
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue; // 그 사이 사라졌다
        };
        let keep_id = name
            .to_str()
            .and_then(|s| s.strip_suffix(".webp"))
            .and_then(ImageId::parse)
            .filter(|id| row_ids.contains(id.as_str()));
        let is_file = meta.is_file() && !crate::plugin_files::is_reparse_point(&meta);
        match keep_id {
            Some(id) if is_file => {
                out.present.insert(id.as_str().to_owned());
            }
            _ if name.to_str().is_some_and(|s| is_young_tmp(s, &meta, now)) => {}
            _ => match remove_entry(&path) {
                Ok(()) => out.removed_files += 1,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => {
                    tracing::warn!(plugin_id, kind = ?e.kind(), "orphan plugin image not removed");
                }
            },
        }
    }
    Ok(out)
}

/// ③ 파일 없는 행 삭제 — 파일 시스템은 건드리지 않는 짧은 쓰기. 훑기가 잘렸거나 레지스트리 행이 없으면 하지 않는다. 지운 행 수
pub(crate) fn delete_missing_rows(
    conn: &Connection,
    snapshot: &RowSnapshot,
    scan: &ScanOutcome,
) -> Result<usize, ImageError> {
    let (Some(plugin_ref), false) = (snapshot.plugin_ref, scan.truncated) else {
        return Ok(0);
    };
    let mut removed = 0;
    for id in snapshot.row_ids.difference(&scan.present) {
        if mam_db::plugin_images::delete(conn, plugin_ref, id).map_err(db)? {
            removed += 1;
        }
    }
    Ok(removed)
}

/// 세 단계를 한 연결에서 차례로 실행한다 — 복원 후처리처럼 호출자가 이미 연결을 가진 경로용(저장소와 동시에 돌지 않는 곳).
/// 저장소는 단계를 따로 불러 쓰기 연결을 훑는 동안 쥐지 않는다
pub fn reconcile_plugin_images(
    conn: &Connection,
    layout: &PluginDataLayout,
    plugin_id: &str,
) -> Result<ReconcileReport, ImageError> {
    check_safe(layout, plugin_id)?;
    let snapshot = load_rows(conn, plugin_id)?;
    let scan = scan_and_remove_files(layout, plugin_id, &snapshot.row_ids, SystemTime::now())?;
    let removed_rows = delete_missing_rows(conn, &snapshot, &scan)?;
    Ok(ReconcileReport {
        removed_files: scan.removed_files,
        removed_rows,
    })
}
