//! SQLite -> 구간 색인 입력 (`transcripts`·`transcript_segments`). 읽기 전용.
//! 자산 색인과 같은 읽기 스냅샷 안에서 질의 1회로 읽는다 (N+1 없음).

use std::collections::HashMap;

use rusqlite::{Connection, Row, params};

use super::load::json_ids;
use crate::segments::SegmentRow;

/// 배치 질의: `?1` = asset_id JSON 배열. `json_each` 가 구동 테이블이 되도록 `CROSS JOIN` 으로 순서를 고정한다
/// (`transcripts.asset_id` UNIQUE 인덱스 -> `idx_transcript_segments_order`).
pub const SEGMENTS_BY_IDS_SQL: &str = "SELECT t.asset_id, s.seq, s.start_ms, s.end_ms, s.text
 FROM json_each(?1) j CROSS JOIN transcripts t ON t.asset_id = j.value
 JOIN transcript_segments s ON s.transcript_id = t.transcript_id
 ORDER BY j.key, s.seq";

/// 전체 재구축 스트림 (자산 id·seq 순): 활성 자산 + 활성 위치가 있는 전사의 구간. 열 0..=5 = asset_id, revision, seq, start, end, text.
pub const ALL_SEGMENTS_SQL: &str =
    "SELECT t.asset_id, a.revision, s.seq, s.start_ms, s.end_ms, s.text
 FROM transcripts t
 JOIN media_assets a ON a.asset_id = t.asset_id AND a.status = 'active'
 JOIN transcript_segments s ON s.transcript_id = t.transcript_id
 WHERE EXISTS (SELECT 1 FROM file_locations l WHERE l.asset_id = t.asset_id AND l.detached_at IS NULL)
 ORDER BY t.asset_id, s.seq";

/// 색인할 구간이 SQLite 에 하나라도 있는가 (`EXISTS` — 전체를 세지 않는다).
pub const ANY_SEGMENT_SQL: &str = "SELECT EXISTS (
   SELECT 1 FROM transcripts t
   JOIN media_assets a ON a.asset_id = t.asset_id AND a.status = 'active'
   JOIN transcript_segments s ON s.transcript_id = t.transcript_id
   WHERE trim(s.text) <> ''
     AND EXISTS (SELECT 1 FROM file_locations l WHERE l.asset_id = t.asset_id AND l.detached_at IS NULL))";

fn to_u64(v: i64) -> u64 {
    u64::try_from(v).unwrap_or(0)
}

pub(crate) fn row_of(r: &Row, first: usize) -> rusqlite::Result<SegmentRow> {
    Ok(SegmentRow {
        seq: to_u64(r.get(first)?),
        start_ms: to_u64(r.get(first + 1)?),
        end_ms: to_u64(r.get(first + 2)?),
        text: r.get(first + 3)?,
    })
}

/// 여러 자산의 구간을 질의 1회로 읽는다. 전사가 없는 자산은 결과에 없다.
pub fn load_segments(
    conn: &Connection,
    ids: &[u64],
) -> rusqlite::Result<HashMap<u64, Vec<SegmentRow>>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let mut stmt = conn.prepare_cached(SEGMENTS_BY_IDS_SQL)?;
    let rows = stmt.query_map(params![json_ids(ids)], |r| {
        Ok((to_u64(r.get(0)?), row_of(r, 1)?))
    })?;
    let mut out: HashMap<u64, Vec<SegmentRow>> = HashMap::new();
    for row in rows {
        let (asset_id, seg) = row?;
        out.entry(asset_id).or_default().push(seg);
    }
    Ok(out)
}

/// 색인할 구간이 있는가.
pub fn any_segment(conn: &Connection) -> rusqlite::Result<bool> {
    Ok(conn.query_row(ANY_SEGMENT_SQL, [], |r| r.get::<_, i64>(0))? == 1)
}
