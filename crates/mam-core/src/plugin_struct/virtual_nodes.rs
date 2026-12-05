//! 가상 노드(분류되지 않음·확인 필요) 갤러리 페이지 — 키셋은 `asset_id` 순이다 (`gallery.rs` 에서 호출).
//!
//! 두 경로가 **같은 결과**를 낸다.
//! - **id 목록 경로** (명세 F1): 필터가 기본값이고 집계가 목록을 보관하면([`Census::unclassified_ids`]·[`Census::review_ids`]) SQL 없이
//!   정렬된 목록을 이진 탐색해 자른다 — 첫 페이지·`at` 이동·커서 정·역방향 모두 O(log N + limit). 분류되지 않은 자산이 `asset_id` 뒤쪽에
//!   몰려 있어도 소속 전체를 훑지 않는다.
//! - **SQL 경로**: 필터(종류·오프라인·파일 없음 포함)가 기본이 아니거나, 목록이 상한을 넘었거나, 작은 1단 노드 소속이 섞인 구성(minMembers 2 이상)이면
//!   소속 PK 순으로 훑는 키셋 질의(`placement::virtual_page_*_sql`).
//!
//! 목록 길이가 `total`(집계 건수)과 다르면 목록을 믿지 않고 SQL 경로로 간다 — 방어용 불변식 검사다.

use rusqlite::{Connection, ToSql};

use super::StructParams;
use super::census::Census;
use super::count::filter_key;
use super::exclude;
use super::gallery::{Cursor, NodeSel, PageRequest, StructPage, finish, ids_json};
use super::placement::{virtual_page_after_sql, virtual_page_before_sql};
use crate::scan::IngestError;

type Row = (i64, String, i64);

/// 목록에서 한 페이지분(`fetch` 행까지)을 SQL 이 돌려주는 순서 그대로 자른다 — 정방향은 오름차순, 역방향은 내림차순
fn rows_from_list(
    ids: &[i64],
    cursor: Option<&Cursor>,
    backward: bool,
    fetch: usize,
    at: i64,
) -> Vec<Row> {
    let slice: Vec<i64> = match (cursor, backward) {
        (None, _) => {
            let start = usize::try_from(at).unwrap_or(usize::MAX).min(ids.len());
            ids[start..].iter().take(fetch).copied().collect()
        }
        (Some(c), false) => {
            let start = ids.partition_point(|id| *id <= c.a);
            ids[start..].iter().take(fetch).copied().collect()
        }
        (Some(c), true) => {
            let end = ids.partition_point(|id| *id < c.a);
            ids[end.saturating_sub(fetch)..end]
                .iter()
                .rev()
                .copied()
                .collect()
        }
    };
    slice.into_iter().map(|id| (id, String::new(), 0)).collect()
}

/// SQL 경로 — 소속 PK(= `asset_id`) 순 키셋 질의
#[allow(clippy::too_many_arguments)]
fn rows_from_sql(
    conn: &Connection,
    plugin_ref: i64,
    provider_ref: i64,
    census: &Census,
    params: &StructParams,
    req: &PageRequest,
    cursor: Option<&Cursor>,
    kinds: &str,
    online: Option<&str>,
    fetch: i64,
    at: i64,
    group: Option<&str>,
) -> Result<Vec<Row>, IngestError> {
    let review = req.sel == NodeSel::Review;
    let include_missing = i64::from(req.include_missing);
    let small_json = ids_json(&census.small_nodes);
    let (zero, after_id) = (0i64, cursor.map_or(0, |c| c.a));
    let mut binds: Vec<&dyn ToSql> = vec![
        &plugin_ref,
        &provider_ref,
        &params.min_confidence,
        &kinds,
        &include_missing,
        &online,
    ];
    if !review {
        binds.push(&small_json);
    }
    let slots = if review { 0 } else { census.exclude.len() };
    let sql = match (cursor.is_some(), req.backward) {
        (false, _) => {
            binds.extend::<[&dyn ToSql; 3]>([&zero, &fetch, &at]);
            virtual_page_after_sql(review, slots, group.is_some())
        }
        (true, false) => {
            binds.extend::<[&dyn ToSql; 3]>([&after_id, &fetch, &zero]);
            virtual_page_after_sql(review, slots, group.is_some())
        }
        (true, true) => {
            binds.extend::<[&dyn ToSql; 2]>([&after_id, &fetch]);
            virtual_page_before_sql(review, slots, group.is_some())
        }
    };
    if !review {
        binds.extend(exclude::binds(&census.exclude));
    }
    // 그룹 JSON 은 마지막 번호 인자 (꼬리 인자·제외 슬롯 뒤)
    if let Some(g) = &group {
        binds.push(g);
    }
    let mut stmt = conn.prepare_cached(&sql)?;
    let mapped = stmt.query_map(binds.as_slice(), |r| {
        Ok((r.get::<_, i64>(0)?, String::new(), 0))
    })?;
    Ok(mapped.collect::<Result<_, _>>()?)
}

/// 가상 노드 페이지 — `gallery::page` 가 공통 검사(limit·커서·`at`·종류 교집합) 뒤에 넘긴다
#[allow(clippy::too_many_arguments)]
pub(super) fn page(
    conn: &Connection,
    plugin_ref: i64,
    provider_ref: i64,
    census: &Census,
    params: &StructParams,
    req: &PageRequest,
    cursor: Option<&Cursor>,
    kinds: &str,
    online: Option<&str>,
    total: i64,
    group: Option<&str>,
) -> Result<StructPage, IngestError> {
    let fetch = req.limit + 1;
    let at = req.at.unwrap_or(0);
    let list = filter_key(params, req).is_none().then(|| match req.sel {
        NodeSel::Review => census.review_ids(),
        _ => census.unclassified_ids(),
    });
    let rows = match list.flatten().filter(|l| l.len() as i64 == total) {
        Some(ids) => rows_from_list(ids, cursor, req.backward, fetch, at),
        None => rows_from_sql(
            conn,
            plugin_ref,
            provider_ref,
            census,
            params,
            req,
            cursor,
            kinds,
            online,
            i64::try_from(fetch).unwrap_or(i64::MAX),
            at,
            group,
        )?,
    };
    Ok(finish(rows, req, cursor, at, total, census.generation()))
}

#[cfg(test)]
mod tests {
    //! 분류: Boundary (빈 목록·끝 너머 위치·fetch 보다 짧은 앞쪽) / Happy (정·역방향 자르기)
    use super::*;

    fn cursor(a: i64) -> Cursor {
        Cursor {
            r: 0,
            s: String::new(),
            a,
            o: 0,
        }
    }

    fn ids_of(rows: &[Row]) -> Vec<i64> {
        rows.iter().map(|r| r.0).collect()
    }

    #[test]
    fn t_pstruct_f1_08_list_slices_follow_sql_order_for_first_after_before() {
        // Arrange
        let ids = [3, 5, 8, 13, 21];

        // Act / Assert: 첫 페이지·위치 이동·끝 너머
        assert_eq!(ids_of(&rows_from_list(&ids, None, false, 3, 0)), [3, 5, 8]);
        assert_eq!(ids_of(&rows_from_list(&ids, None, false, 3, 3)), [13, 21]);
        assert!(rows_from_list(&ids, None, false, 3, 9).is_empty());
        // 커서 다음 — 커서 id 가 목록에 없어도 그보다 큰 것부터
        assert_eq!(
            ids_of(&rows_from_list(&ids, Some(&cursor(8)), false, 2, 0)),
            [13, 21]
        );
        assert_eq!(
            ids_of(&rows_from_list(&ids, Some(&cursor(9)), false, 2, 0)),
            [13, 21]
        );
        // 커서 이전 — 내림차순으로, 앞이 fetch 보다 짧아도 있는 만큼
        assert_eq!(
            ids_of(&rows_from_list(&ids, Some(&cursor(13)), true, 2, 0)),
            [8, 5]
        );
        assert_eq!(
            ids_of(&rows_from_list(&ids, Some(&cursor(5)), true, 4, 0)),
            [3]
        );
        assert!(rows_from_list(&ids, Some(&cursor(3)), true, 4, 0).is_empty());
        assert!(rows_from_list(&[], None, false, 4, 0).is_empty());
    }
}
