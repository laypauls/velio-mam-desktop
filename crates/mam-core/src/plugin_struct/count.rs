//! 필터 반영 건수 — 갤러리 `total` 이 실제 목록 길이와 어긋나지 않게 한다 (구성 보기 O1: `mediaTypes`·`includeOffline`·`includeMissing`).
//!
//! 세 필터가 모두 기본값(manifest 종류 전체·오프라인 포함·파일 없음 제외)이면 집계([`Census`]) 값이 곧 목록 길이라 그대로 쓴다.
//! 아니면 페이지 질의와 같은 조각에서 만든 `COUNT(*)` 질의([`placement::NODE_COUNT_SQL`]·[`placement::virtual_count_sql`])로 센다.
//! 결과는 `StructService` 가 `(지문, 필터)` 키로 캐시한다.

use rusqlite::{Connection, ToSql};

use super::StructParams;
use super::census::Census;
use super::exclude;
use super::gallery::{NodeSel, PageRequest, ids_json, kinds_json};
use super::placement::{NODE_COUNT_GROUP_SQL, NODE_COUNT_SQL, virtual_count_sql};
use crate::scan::IngestError;

/// 선택 노드가 표시 노드인지 확인하고 집계 기준 건수를 돌려준다 — 아니면 `NotFound`
pub(super) fn census_total(census: &Census, sel: NodeSel) -> Result<i64, IngestError> {
    match sel {
        NodeSel::Node(n) => census
            .visible_subtree(n)
            .map(|_| census.nodes[&n].total)
            .ok_or(IngestError::NotFound),
        NodeSel::Unclassified => Ok(census.unclassified),
        NodeSel::Review => Ok(census.review),
    }
}

/// 캐시 키 중 필터 부분 — 기본 필터면 `None` (집계 값을 쓰므로 캐시하지 않는다)
pub(super) fn filter_key(params: &StructParams, req: &PageRequest) -> Option<String> {
    let kinds = kinds_json(params, &req.media_types);
    let default = kinds.as_deref() == Some(params.kinds_json().as_str())
        && req.online_volumes.is_none()
        && !req.include_missing;
    (!default).then(|| {
        format!(
            "{:?}|{}|{}|{}",
            req.sel,
            kinds.unwrap_or_default(),
            req.include_missing,
            req.online_volumes
                .as_deref()
                .map(ids_json)
                .unwrap_or_default()
        )
    })
}

/// 필터를 반영해 `COUNT(*)` 로 센다 (캐시 미적중 경로). `group` = 그룹 범위 JSON (있으면 그룹 거름 질의 — 마지막 번호 인자)
pub(super) fn count(
    conn: &Connection,
    plugin_ref: i64,
    provider_ref: i64,
    census: &Census,
    params: &StructParams,
    req: &PageRequest,
    group: Option<&str>,
) -> Result<i64, IngestError> {
    let Some(kinds) = kinds_json(params, &req.media_types) else {
        return Ok(0); // 요청 종류가 manifest 종류와 겹치지 않는다
    };
    let include_missing = i64::from(req.include_missing);
    let online = req.online_volumes.as_deref().map(ids_json);
    let small_json = ids_json(&census.small_nodes);
    let (set_b, set_s, sql) = match req.sel {
        NodeSel::Node(n) => {
            let s = census.visible_subtree(n).ok_or(IngestError::NotFound)?;
            let b = census.origin_set(&s);
            (
                ids_json(&b),
                ids_json(&s),
                if group.is_some() {
                    NODE_COUNT_GROUP_SQL
                } else {
                    NODE_COUNT_SQL
                }
                .to_owned(),
            )
        }
        NodeSel::Unclassified => (
            String::new(),
            String::new(),
            virtual_count_sql(false, census.exclude.len(), group.is_some()),
        ),
        NodeSel::Review => (
            String::new(),
            String::new(),
            virtual_count_sql(true, 0, group.is_some()),
        ),
    };
    let mut binds: Vec<&dyn ToSql> = vec![
        &plugin_ref,
        &provider_ref,
        &params.min_confidence,
        &kinds,
        &include_missing,
        &online,
    ];
    match req.sel {
        NodeSel::Node(_) => binds.extend::<[&dyn ToSql; 2]>([&set_b, &set_s]),
        // 분류되지 않음: 작은 노드 JSON + 제외 슬롯. 확인 필요: 추가 인자 없음
        NodeSel::Unclassified => {
            binds.push(&small_json);
            binds.extend(exclude::binds(&census.exclude));
        }
        NodeSel::Review => {}
    }
    // 그룹 JSON 은 어느 질의에서나 마지막 번호 인자
    if let Some(g) = &group {
        binds.push(g);
    }
    let mut stmt = conn.prepare_cached(&sql)?;
    Ok(stmt.query_row(binds.as_slice(), |r| r.get(0))?)
}
