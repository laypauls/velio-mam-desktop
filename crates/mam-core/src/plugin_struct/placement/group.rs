//! 그룹 거름 질의 (명세 §3.3·§3.4) — 전역 질의(`super::census_sql` 등)는 바이트 단위로 그대로 두고, 그룹용은 따로 둔다.
//!
//! - **집계**: 위치 주도 — 그룹 폴더 범위마다 `uq_file_locations_active_path` 범위 SEARCH 로 활성 위치를 찾고 소속 PK 로 합친다
//!   ([`census_range_sql`]·[`UNPROCESSED_RANGE_SQL`], 폴더마다 1회 실행해 Rust 에서 합산). 작은 그룹이 전체 소속을 훑지 않는다.
//! - **갤러리·건수**: 전역 질의와 같은 조각에 그룹 조건(`group_loc_pred!`)을 더한다. 그룹 JSON 은 마지막 번호 인자 —
//!   노드 첫 페이지 `?11`, 다음·이전 페이지 `?13`, 건수 `?9` (가상 노드는 `virtual_sql` 이 계산).

use super::excluded_by_others;

/// 그룹 집계 질의 — 폴더 범위 하나의 소속을 (배치 위치, 정렬 키, 제외 여부)별로 센다. 출력 열은 `census_sql` 과 같다.
/// 인자: `?1`~`?5` 공통, `?6`~`?(5+3s)` 제외 슬롯, 그 뒤 `volume_id`·`lo`·`hi`.
/// `l`(범위 SEARCH)이 바깥, 소속 `m` 은 PK, 자산 `a` 는 PK 로 찾는다 (`CROSS JOIN` 으로 순서 고정).
/// 안쪽 `LIMIT -1` 은 `census_sql` 과 같은 최적화 장벽이다.
pub fn census_range_sql(slots: usize) -> String {
    let (vol, lo, hi) = (6 + 3 * slots, 7 + 3 * slots, 8 + 3 * slots);
    format!(
        "SELECT eff, sk, ex, count(*),
       group_concat(CASE WHEN ex = 0 AND (eff IS NULL OR eff = -1) THEN asset_id END)
FROM (
  SELECT eff, CASE WHEN eff IS NULL OR eff = -1 THEN NULL ELSE sort_key END AS sk, ex, asset_id FROM (
    SELECT {eff} AS eff, m.sort_key AS sort_key, m.asset_id AS asset_id,
           CASE WHEN ({eff}) IS NOT NULL THEN 0
                ELSE {excl} END AS ex
    FROM file_locations l
    CROSS JOIN plugin_struct_members m
      ON m.plugin_ref = ?1 AND m.provider_ref = ?2 AND m.asset_id = l.asset_id
    CROSS JOIN media_assets a ON a.asset_id = m.asset_id AND a.status = 'active'
    {overrides}
    WHERE l.volume_id = ?{vol} AND l.detached_at IS NULL AND l.path_key >= ?{lo} AND l.path_key < ?{hi}
      AND {visible}
    LIMIT -1
  )
) GROUP BY eff, sk, ex",
        eff = struct_eff_expr!(),
        excl = excluded_by_others(slots, 6),
        overrides = struct_override_joins!(),
        visible = struct_visible!(),
    )
}

/// 그룹 분류 전 — 폴더 범위 하나 (`?1`~`?5` 공통, `?6` volume_id, `?7` lo, `?8` hi)
pub const UNPROCESSED_RANGE_SQL: &str = concat!(
    "SELECT count(*) FROM file_locations l
JOIN media_assets a ON a.asset_id = l.asset_id AND a.status = 'active'
WHERE l.volume_id = ?6 AND l.detached_at IS NULL AND l.path_key >= ?7 AND l.path_key < ?8
  AND ",
    struct_visible!(),
    "
  AND NOT EXISTS (SELECT 1 FROM plugin_struct_members m
                  WHERE m.plugin_ref = ?1 AND m.provider_ref = ?2 AND m.asset_id = a.asset_id)"
);

/// 노드 첫 페이지 + 그룹 (`?11` = 그룹 JSON)
pub const NODE_PAGE_FIRST_GROUP_SQL: &str = concat!(
    node_page_core!(concat!("\n    AND ", group_loc_pred!("?11"))),
    "
ORDER BY rk.rank, t.sort_key, t.asset_id LIMIT ?9 OFFSET ?10"
);
/// 노드 다음 페이지 + 그룹 (`?13` = 그룹 JSON)
pub const NODE_PAGE_AFTER_GROUP_SQL: &str = concat!(
    node_page_core!(concat!("\n    AND ", group_loc_pred!("?13"))),
    "
  AND (rk.rank, t.sort_key, t.asset_id) > (?9, ?10, ?11)
ORDER BY rk.rank, t.sort_key, t.asset_id LIMIT ?12"
);
/// 노드 이전 페이지 + 그룹 (`?13` = 그룹 JSON)
pub const NODE_PAGE_BEFORE_GROUP_SQL: &str = concat!(
    node_page_core!(concat!("\n    AND ", group_loc_pred!("?13"))),
    "
  AND (rk.rank, t.sort_key, t.asset_id) < (?9, ?10, ?11)
ORDER BY rk.rank DESC, t.sort_key DESC, t.asset_id DESC LIMIT ?12"
);
/// 노드 필터 반영 건수 + 그룹 (`?9` = 그룹 JSON)
pub const NODE_COUNT_GROUP_SQL: &str = concat!(
    "SELECT count(*) FROM (",
    node_page_core!(concat!("\n    AND ", group_loc_pred!("?9"))),
    ")"
);
