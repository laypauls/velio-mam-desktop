//! 구간 색인 스키마와 메타 파일 (`mam-segments.meta`).

use std::path::{Path, PathBuf};

use tantivy::schema::{
    FAST, Field, INDEXED, IndexRecordOption, STORED, Schema, TextFieldIndexing, TextOptions,
};

use crate::analyzer::KOREAN;
use crate::error::{Result, SearchError};
use crate::meta::{ANALYZER_VERSION, FORMAT_VERSION};
use crate::retry_dir::{RetryPolicy, retry_io};

/// 구간 스키마 버전 — 필드 구성이 바뀌면 올린다 (불일치 → 재구축).
pub const SEGMENTS_SCHEMA_VERSION: u32 = 2;

const FILE: &str = "mam-segments.meta";

#[derive(Clone, Copy, Debug)]
pub struct SegFields {
    pub asset_id: Field,
    pub seq: Field,
    pub start_ms: Field,
    pub end_ms: Field,
    pub text: Field,
    pub revision: Field,
}

pub fn build_schema() -> (Schema, SegFields) {
    let mut b = Schema::builder();
    let text = TextOptions::default()
        .set_indexing_options(
            TextFieldIndexing::default()
                .set_tokenizer(KOREAN)
                .set_index_option(IndexRecordOption::WithFreqs)
                .set_fieldnorms(true),
        )
        .set_stored();
    let fields = SegFields {
        asset_id: b.add_u64_field("asset_id", INDEXED | FAST | STORED),
        seq: b.add_u64_field("seq", FAST | STORED),
        start_ms: b.add_u64_field("start_ms", STORED),
        end_ms: b.add_u64_field("end_ms", STORED),
        text: b.add_text_field("text", text),
        revision: b.add_u64_field("revision", FAST),
    };
    (b.build(), fields)
}

fn render() -> String {
    format!(
        "format_version={FORMAT_VERSION}\nanalyzer_version={ANALYZER_VERSION}\nsegments_schema_version={SEGMENTS_SCHEMA_VERSION}\n"
    )
}

/// 메타 파일 경로 (시험·진단용).
pub fn meta_path(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

/// 메타가 있으면 대조하고, 새 디렉터리면 기록한다. 다르거나 읽을 수 없으면 `IndexMismatch`(→ 재구축).
pub(crate) fn check_or_write_meta(dir: &Path) -> Result<()> {
    let expected = render();
    let path = meta_path(dir);
    match std::fs::read_to_string(&path) {
        Ok(found) => {
            let found = found.replace("\r\n", "\n");
            if found != expected {
                return Err(SearchError::IndexMismatch(format!(
                    "segments meta found [{}] expected [{}]",
                    found.trim().replace('\n', ", "),
                    expected.trim().replace('\n', ", ")
                )));
            }
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if dir.join("meta.json").exists() {
                return Err(SearchError::IndexMismatch(format!(
                    "segments index exists without {FILE}"
                )));
            }
            let tmp = dir.join(format!("{FILE}.tmp"));
            let policy = RetryPolicy::default();
            retry_io(policy, || std::fs::write(&tmp, &expected))?;
            retry_io(policy, || std::fs::rename(&tmp, &path))?;
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => Err(SearchError::IndexMismatch(
            format!("{FILE} is not valid UTF-8: {e}"),
        )),
        Err(e) => Err(e.into()),
    }
}
