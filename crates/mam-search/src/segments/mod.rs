//! 자막 구간(`transcript_segments`) 색인 — 장면 검색용 별도 Tantivy 색인 (설계: moment-search ADR-1).
//!
//! 자산 색인(`indexes/tantivy`)은 "문서 1개 = 자산 1개" 전제라 구간 문서를 섞지 않고, 그 **형제 폴더**
//! `indexes/segments` 에 구간당 문서 1개로 둔다. SQLite(`transcripts`·`transcript_segments`)로 언제든
//! 재구축할 수 있는 **파생 데이터**다 — 이 색인에만 있는 정보는 없다. 갱신은 자산 색인 워커가 같은 Outbox
//! 이벤트로 한다 (`sync::SegmentSync`).

mod handle;
mod highlight;
mod index;
mod schema;
mod search;

pub use handle::SegmentHandle;
pub use highlight::highlight_ranges;
pub use index::{SegmentIndex, SegmentOptions, SegmentUpsert};
pub use schema::{SEGMENTS_SCHEMA_VERSION, meta_path};
pub use search::{TopSegments, query_token_set};

/// 구간 텍스트 최대 글자 수 (넘으면 잘라서 색인한다).
pub const MAX_SEGMENT_CHARS: usize = 2_000;
/// 한 질의가 가져오는 상위 구간 수.
pub const TOP_N: usize = 1_000;

/// 색인할 구간 한 개 (SQLite 행).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SegmentRow {
    pub seq: u64,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

/// 검색 적중 구간 (`text` 는 저장된 원문 — 정규화는 호출자가 한다).
#[derive(Clone, Debug, PartialEq)]
pub struct SegmentHit {
    pub asset_id: u64,
    pub seq: u64,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub score: f32,
}

/// 색인용 텍스트 — trim 후 비면 `None`, 길면 `MAX_SEGMENT_CHARS` 글자에서 자른다.
pub fn clean_text(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() {
        return None;
    }
    Some(match t.char_indices().nth(MAX_SEGMENT_CHARS) {
        Some((i, _)) => t[..i].to_string(),
        None => t.to_string(),
    })
}
