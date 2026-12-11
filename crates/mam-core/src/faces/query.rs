//! 조회 — 인물 목록·인물의 얼굴·자산의 얼굴·진행 현황. 모두 페이지(keyset) 단위이고 N+1 이 없다 (상세 값은 한 질의 조인).

use std::sync::Arc;

use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

use super::hub::FaceHub;
use super::types::{MAX_PERSON_IDS, Result};

/// 페이지 크기 상한
pub const MAX_PAGE: usize = 200;

/// 인물 목록의 keyset 커서 — `(asset_count, person_id)` 내림차순의 마지막 항목
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonCursor {
    pub asset_count: i64,
    pub person_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonRow {
    pub person_id: i64,
    pub name: Option<String>,
    pub cover_face_id: Option<i64>,
    /// 대표 얼굴이 속한 자산 (조각 URL = `/<assetId>/face-<coverFaceId>`)
    pub cover_asset_id: Option<i64>,
    pub face_count: i64,
    pub asset_count: i64,
}

/// `persons_get` 한 항목 — id 로 이름을 찾는다 (필터 칩 등)
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonRef {
    pub person_id: i64,
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonPage {
    pub items: Vec<PersonRow>,
    /// 다음 페이지가 있으면 그 시작 커서
    pub next_cursor: Option<PersonCursor>,
    /// 인물이 없는 얼굴 수 (첫 페이지에서만 센다 — 다음 페이지는 `null`)
    pub unassigned_faces: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FaceRow {
    pub face_id: i64,
    pub asset_id: i64,
    pub frame_ms: Option<i64>,
    /// 0..1 정규화 (x, y, w, h)
    pub bbox: [f64; 4],
    pub person_id: Option<i64>,
    /// `auto` | `user`
    pub assign: String,
    pub quality: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FacePage {
    pub items: Vec<FaceRow>,
    /// 다음 페이지를 읽을 `afterFaceId` (마지막 페이지면 `null`)
    pub next_after: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetFace {
    #[serde(flatten)]
    pub face: FaceRow,
    pub person_name: Option<String>,
}

/// 진행 현황 (`face_task_state` 기준)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FaceCounts {
    pub done: i64,
    /// 대기 + 실행 중
    pub queued: i64,
    pub failed: i64,
    /// 건너뜀 (오프라인·모델 없음 등 — 조건이 돌아오면 다시 대기)
    pub skipped: i64,
    pub faces: i64,
    pub persons: i64,
}

fn clamp_limit(limit: usize) -> usize {
    limit.clamp(1, MAX_PAGE)
}

/// LIKE 패턴용 이스케이프 (`%`·`_`·`\`)
fn like_pattern(q: &str) -> String {
    let mut out = String::from("%");
    for ch in q.chars() {
        if matches!(ch, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('%');
    out
}

/// [`FaceHub::counts`] 의 질의 (인덱스 사용은 시험이 EXPLAIN 으로 확인한다)
pub const COUNTS_SQL: &str = "SELECT
    (SELECT COUNT(*) FROM face_task_state),
    (SELECT COUNT(*) FROM face_task_state WHERE state IN ('queued', 'running')),
    (SELECT COUNT(*) FROM face_task_state WHERE state = 'failed'),
    (SELECT COUNT(*) FROM face_task_state WHERE state = 'skipped'),
    (SELECT COUNT(*) FROM faces),
    (SELECT COUNT(*) FROM persons)";

/// [`FaceHub::persons_get`] 의 질의 — `json_each` 가 구동 테이블이고 `persons` 는 기본키로 찾는다
pub const PERSONS_GET_SQL: &str =
    "SELECT p.person_id, p.name FROM (SELECT DISTINCT value AS id FROM json_each(?1)) j
     CROSS JOIN persons p ON p.person_id = j.id ORDER BY p.person_id";

const FACE_COLS: &str = "f.face_id, f.asset_id, f.frame_ms, f.bbox_x, f.bbox_y, f.bbox_w, f.bbox_h,
    f.person_id, f.assign, f.quality";

fn face_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<FaceRow> {
    Ok(FaceRow {
        face_id: r.get(0)?,
        asset_id: r.get(1)?,
        frame_ms: r.get(2)?,
        bbox: [r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?],
        person_id: r.get(7)?,
        assign: r.get(8)?,
        quality: r.get(9)?,
    })
}

impl FaceHub {
    /// 인물 목록 — 자산 수 많은 순(같으면 id 큰 순). `query` 는 이름 부분 일치.
    pub fn list_persons(
        self: &Arc<Self>,
        query: Option<&str>,
        cursor: Option<PersonCursor>,
        limit: usize,
    ) -> Result<PersonPage> {
        let limit = clamp_limit(limit);
        let pattern = query
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .map(like_pattern);
        self.read(move |c| {
            let (ca, cp) = cursor.map_or((i64::MAX, i64::MAX), |k| (k.asset_count, k.person_id));
            let mut stmt = c.prepare_cached(
                "SELECT p.person_id, p.name, p.cover_face_id, f.asset_id, p.face_count, p.asset_count
                 FROM persons p LEFT JOIN faces f ON f.face_id = p.cover_face_id
                 WHERE (p.asset_count, p.person_id) < (?1, ?2) AND p.face_count > 0
                   AND (?3 IS NULL OR p.name LIKE ?3 ESCAPE '\\')
                 ORDER BY p.asset_count DESC, p.person_id DESC LIMIT ?4",
            )?;
            let mut items: Vec<PersonRow> = stmt
                .query_map(params![ca, cp, pattern, limit as i64 + 1], |r| {
                    Ok(PersonRow {
                        person_id: r.get(0)?,
                        name: r.get(1)?,
                        cover_face_id: r.get(2)?,
                        cover_asset_id: r.get(3)?,
                        face_count: r.get(4)?,
                        asset_count: r.get(5)?,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?;
            let more = items.len() > limit;
            items.truncate(limit);
            let next_cursor = more.then(|| items.last()).flatten().map(|p| PersonCursor {
                asset_count: p.asset_count,
                person_id: p.person_id,
            });
            let unassigned_faces = if cursor.is_none() {
                Some(count_unassigned(c)?)
            } else {
                None
            };
            Ok(PersonPage {
                items,
                next_cursor,
                unassigned_faces,
            })
        })
    }

    /// id 로 인물을 찾는다 — 없는 id 는 결과에서 빠진다 (오류 아님). 한 질의(기본키 조회), 최대 [`MAX_PERSON_IDS`] 개, 비면 빈 목록.
    pub fn persons_get(self: &Arc<Self>, ids: &[i64]) -> Result<Vec<PersonRef>> {
        if ids.len() > MAX_PERSON_IDS {
            return Err(super::FaceError::Invalid("personIds"));
        }
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let json =
            serde_json::to_string(ids).map_err(|_| super::FaceError::Invalid("personIds"))?;
        self.read(move |c| {
            let mut stmt = c.prepare_cached(PERSONS_GET_SQL)?;
            let rows = stmt.query_map([&json], |r| {
                Ok(PersonRef {
                    person_id: r.get(0)?,
                    name: r.get(1)?,
                })
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// 인물의 얼굴 (`person_id = None` → 미분류). `face_id` 오름차순 keyset.
    pub fn person_faces(
        self: &Arc<Self>,
        person_id: Option<i64>,
        after_face_id: Option<i64>,
        limit: usize,
    ) -> Result<FacePage> {
        let limit = clamp_limit(limit);
        let after = after_face_id.unwrap_or(0);
        self.read(move |c| {
            let sql = format!(
                "SELECT {FACE_COLS} FROM faces f
                 WHERE f.person_id IS ?1 AND f.face_id > ?2 ORDER BY f.face_id LIMIT ?3"
            );
            let mut stmt = c.prepare_cached(&sql)?;
            let mut items: Vec<FaceRow> = stmt
                .query_map(params![person_id, after, limit as i64 + 1], face_row)?
                .collect::<rusqlite::Result<_>>()?;
            let more = items.len() > limit;
            items.truncate(limit);
            let next_after = more.then(|| items.last().map(|f| f.face_id)).flatten();
            Ok(FacePage { items, next_after })
        })
    }

    /// 자산 한 개의 얼굴 (상세 패널) — 인물 이름을 같은 질의에서 가져온다.
    pub fn asset_faces(self: &Arc<Self>, asset_id: i64) -> Result<Vec<AssetFace>> {
        self.read(move |c| {
            let sql = format!(
                "SELECT {FACE_COLS}, p.name FROM faces f LEFT JOIN persons p ON p.person_id = f.person_id
                 WHERE f.asset_id = ?1 ORDER BY f.frame_ms, f.face_id LIMIT 500"
            );
            let mut stmt = c.prepare_cached(&sql)?;
            let rows = stmt.query_map([asset_id], |r| {
                Ok(AssetFace {
                    face: face_row(r)?,
                    person_name: r.get(10)?,
                })
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// 진행 현황 — 한 문장(한 스냅샷). `done` 은 세지 않고 **전체 − (대기+실행·실패·건너뜀)** 으로 구한다: 세 값은 부분 인덱스
    /// (`idx_face_task_queued`·`idx_face_task_failed`·`idx_face_task_waiting`)만 훑고, 전체는 `COUNT(*)` 의 페이지 수 세기라 행을 읽지 않는다.
    pub fn counts(self: &Arc<Self>) -> Result<FaceCounts> {
        self.read(|c| {
            c.prepare_cached(COUNTS_SQL)?
                .query_row([], |r| {
                    let (total, queued, failed, skipped): (i64, i64, i64, i64) =
                        (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?);
                    Ok(FaceCounts {
                        done: (total - queued - failed - skipped).max(0),
                        queued,
                        failed,
                        skipped,
                        faces: r.get(4)?,
                        persons: r.get(5)?,
                    })
                })
                .map_err(Into::into)
        })
    }

    /// 사용자가 보는 값이 바뀔 수 있는 최소 질의 — 설정 화면이 대기 수만 갱신할 때 (인덱스 스캔)
    pub fn queued_count(self: &Arc<Self>) -> Result<i64> {
        self.read(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM face_task_state WHERE state IN ('queued', 'running')",
                [],
                |r| r.get(0),
            )?)
        })
    }
}

fn count_unassigned(c: &Connection) -> Result<i64> {
    Ok(c.query_row(
        "SELECT COUNT(*) FROM faces WHERE person_id IS NULL",
        [],
        |r| r.get(0),
    )?)
}
