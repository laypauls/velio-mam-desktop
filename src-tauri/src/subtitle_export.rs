//! 자막(전사) 내보내기 - 사용자가 고른 경로에 SRT/VTT 파일을 쓴다. 설계: moment-search-design §3 `export_subtitle`, 결정 §7-1.
//!
//! - **원본 미디어 파일은 열지 않는다.** 읽는 것은 SQLite 의 전사 구간뿐이고, 쓰는 것은 사용자가 고른 경로의 새 자막 파일뿐이다.
//! - 경로 모양 검사·원자적 쓰기는 플러그인 내보내기(`export_fs`)와 같은 코드를 쓴다: 같은 폴더 임시 파일 -> `sync_all` -> `rename`.
//! - MAMData·백업 폴더와 겹치면 거부. **관리 폴더 안**은 허용하되 `insideManagedFolder=true` 로 알리고, 같은 이름의 파일이 이미
//!   있으면 거부한다 (`exists_in_managed_folder` - 사용자 원본 폴더의 기존 파일을 덮어쓰지 않는다). 폴더 밖은 원자적 덮어쓰기.
//! - 오류 응답에는 경로를 싣지 않는다.

use std::cell::Cell;
use std::path::{Path, PathBuf};

use mam_core::ai_store::load_transcript;
use mam_core::query::{SubtitleExportFormat, SubtitleExportResult};
use mam_core::scan::load_all;
use mam_core::storage::paths_overlap;
use mam_core::subtitle::{Cue, to_srt, to_vtt};
use mam_db::DbPool;
use mam_plugin_runtime::jobs::ExportError;
use mam_plugin_runtime::jobs::export_fs::{
    check_overlap, check_shape, write_temp_new_only, write_temp_rename,
};

use crate::error::{CommandError, ErrorCode};
use crate::plugin_job_commands::export_error;

/// 관리 폴더 안에 같은 이름의 파일이 이미 있다 (사유 키 - 프론트가 안내 문구로 바꾼다).
pub(crate) const EXISTS_IN_MANAGED: &str = "exists_in_managed_folder";

fn not_found() -> CommandError {
    CommandError::new(ErrorCode::NotFound, "asset or transcript not found")
}

/// 큐 전처리: 줄 앞뒤 공백 제거, 빈 줄 접기, 텍스트가 빈 큐 제외.
pub(crate) fn clean_cues(segments: &[mam_core::ai_store::TranscriptSegment]) -> Vec<Cue> {
    segments
        .iter()
        .filter_map(|s| {
            let text = s
                .text
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            (!text.is_empty()).then(|| Cue {
                start_ms: i64::try_from(s.start_ms).unwrap_or(i64::MAX),
                end_ms: i64::try_from(s.end_ms).unwrap_or(i64::MAX),
                text,
            })
        })
        .collect()
}

/// `path` 에 자산의 전사를 `format` 으로 쓴다. `protected` = 쓰기를 금지하는 경로(MAMData·백업 폴더).
pub(crate) fn export_subtitle(
    pool: &DbPool,
    protected: &[PathBuf],
    asset_id: i64,
    format: SubtitleExportFormat,
    path: &str,
) -> Result<SubtitleExportResult, CommandError> {
    let (ext, render): (&str, fn(&[Cue]) -> String) = match format {
        SubtitleExportFormat::Srt => ("srt", to_srt),
        SubtitleExportFormat::Vtt => ("vtt", to_vtt),
    };
    // 1. 경로 모양 (절대·파일 이름·예약 장치 이름·확장자·부모 폴더) - 전사를 읽기 전에 거른다
    let dest = check_shape(path, ext).map_err(export_error)?;

    // 2. 전사 구간 + 관리 폴더 루트 (SQLite 읽기만)
    let (segments, roots) = pool
        .read(|c| {
            let active = c
                .query_row(
                    "SELECT status = 'active' FROM media_assets WHERE asset_id = ?1",
                    [asset_id],
                    |r| r.get::<_, bool>(0),
                )
                .unwrap_or(false);
            let transcript = if active {
                load_transcript(c, asset_id)
            } else {
                Ok(None)
            };
            Ok((transcript, load_all(c)))
        })
        .map_err(CommandError::from)?;
    let transcript = transcript_of(segments)?;
    let roots: Vec<PathBuf> = roots
        .map_err(|e| {
            CommandError::logged(ErrorCode::Internal, "cannot verify the destination", &e)
        })?
        .iter()
        .map(mam_core::scan::FolderRow::root_path)
        .collect();

    // 3. 겹침: MAMData·백업 폴더는 거부, 관리 폴더 안은 허용하되 새 파일만
    check_overlap(&dest, &[], protected).map_err(export_error)?;
    let inside = Cell::new(is_inside(&dest, &roots));
    if inside.get() && dest.exists() {
        return Err(export_error(ExportError::InvalidInput(EXISTS_IN_MANAGED)));
    }

    // 4. 원자적 쓰기 - 임시 파일을 만든 직후와 rename 직전에 실제 위치로 보호 경로·관리 폴더 규칙을 다시 확인한다 (TOCTOU)
    let bytes = render(&clean_cues(&transcript)).into_bytes();
    let check_real = |real: &Path| {
        check_overlap(real, &[], protected)?;
        if is_inside(real, &roots) {
            inside.set(true);
            if dest.exists() {
                return Err(ExportError::InvalidInput(EXISTS_IN_MANAGED));
            }
        }
        Ok(())
    };
    if inside.get() {
        // 관리 폴더 안은 새 파일만: 마지막 이동이 기존 파일을 바꾸지 않고 원자적으로 실패한다 (확인 뒤 같은 이름이 생긴 경쟁 포함)
        write_temp_new_only(&dest, &bytes, &check_real).map_err(new_only_error)?;
    } else {
        write_temp_rename(&dest, &bytes, &check_real).map_err(export_error)?;
    }

    Ok(SubtitleExportResult {
        bytes_written: i64::try_from(bytes.len()).unwrap_or(i64::MAX),
        inside_managed_folder: inside.get(),
    })
}

/// 새 파일 전용 쓰기의 오류: 이동 시점에 같은 이름이 이미 있으면(`AlreadyExists`) 사전 확인과 같은 사유로 응답한다.
pub(crate) fn new_only_error(e: ExportError) -> CommandError {
    match e {
        ExportError::Io(io) if io.kind() == std::io::ErrorKind::AlreadyExists => {
            export_error(ExportError::InvalidInput(EXISTS_IN_MANAGED))
        }
        other => export_error(other),
    }
}

fn is_inside(path: &Path, roots: &[PathBuf]) -> bool {
    roots.iter().any(|r| paths_overlap(path, r))
}

fn transcript_of(
    r: mam_core::ai_store::Result<Option<mam_core::ai_store::TranscriptView>>,
) -> Result<Vec<mam_core::ai_store::TranscriptSegment>, CommandError> {
    match r {
        Ok(Some(t)) => Ok(t.segments),
        Ok(None) => Err(not_found()),
        Err(e) => Err(CommandError::logged(
            ErrorCode::Internal,
            "cannot read the transcript",
            &e,
        )),
    }
}

#[cfg(test)]
#[path = "subtitle_export_tests.rs"]
mod tests;
