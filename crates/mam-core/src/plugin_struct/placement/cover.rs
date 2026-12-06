//! 시리즈 카드 대표 자산 질의 — 노드(하위 포함)의 소속 중 **갤러리 정렬 `(rank, sort_key, asset_id)` 첫 자산**을 페이지당 한 번의 질의로 찾는다.
//!
//! 갤러리 질의(`node_page_core!`)는 노드 전체 소속을 모아 정렬하므로 카드 수십 장에 쓰면 구성 전체를 훑는다. 여기서는 정렬 키 순서의
//! 인덱스(`idx_pstruct_members_node` = `(node_id, sort_key, asset_id)`)로 **원래 노드마다 첫 표시 소속만** 상관 서브쿼리로 읽고(첫 행에서 멈춤),
//! 바깥에서 시리즈별로 `(rank, sort_key, asset_id)` 최소를 고른다. 배치 위치(`eff`)는 갤러리와 같은 식을 쓴다.
//! - 앞 가지: 수정 없는 소속 — 배치 위치가 원래 노드의 재매핑 대상으로 고정이라 원래 노드 안의 순서(`sort_key`)가 곧 정렬 순서다
//! - 뒤 가지: 수정이 이 노드를 가리키는 소속 — 수정 행은 노드마다 적어 `m.sort_key` 로 정렬한다
//!
//! 인자: `?1`~`?4` 구성 질의 계약, `?5` include_missing(0 고정), `?6` = `[[eff 노드, 시리즈 번호, rank], ...]`(표시 하위 노드 전위 순서),
//! `?7` = 원래 노드 집합 B(JSON 배열 — `Census::origin_set` 의 합집합), `?8` = 그룹 범위 JSON(NULL = 전역).
//! 결과 행 = `(시리즈 번호, asset_id)`. 소속이 없는 시리즈는 행이 없다.

macro_rules! cover_pick {
    ($from:literal, $driver:literal, $order:literal) => {
        concat!(
            "SELECT (SELECT json_array(m.asset_id, m.sort_key, ",
            struct_eff_expr!(),
            ")
     FROM ",
            $from,
            " ",
            struct_member_joins!(),
            "
     WHERE ",
            $driver,
            " AND ",
            struct_visible!(),
            "
       AND (?8 IS NULL OR ",
            group_loc_pred!("?8"),
            ")
       AND ",
            struct_eff_expr!(),
            " IN (SELECT node FROM rk)
     ORDER BY ",
            $order,
            " LIMIT 1) AS j FROM s"
        )
    };
}

/// 시리즈별 대표 자산 — 열 `(k, asset_id)`
pub const SERIES_COVER_SQL: &str = concat!(
    "WITH rk AS MATERIALIZED (
  SELECT json_extract(value, '$[0]') AS node, json_extract(value, '$[1]') AS k, json_extract(value, '$[2]') AS rank
  FROM json_each(?6)),
s AS MATERIALIZED (SELECT value AS node FROM json_each(?7)),
pick AS (",
    cover_pick!(
        "plugin_struct_members m INDEXED BY idx_pstruct_members_node",
        "m.node_id = s.node AND m.plugin_ref = ?1 AND m.provider_ref = ?2
       AND o.asset_id IS NULL AND m.confidence >= ?3",
        "m.sort_key, m.asset_id"
    ),
    "
  UNION ALL ",
    cover_pick!(
        "plugin_struct_overrides o2 INDEXED BY idx_pstruct_overrides_node
     JOIN plugin_struct_members m ON m.plugin_ref = o2.plugin_ref AND m.provider_ref = o2.provider_ref AND m.asset_id = o2.asset_id",
        "o2.node_id = s.node AND o2.plugin_ref = ?1 AND o2.provider_ref = ?2",
        "m.sort_key, m.asset_id"
    ),
    ")
SELECT k, asset_id FROM (
  SELECT rk.k AS k, json_extract(j, '$[0]') AS asset_id,
         row_number() OVER (PARTITION BY rk.k
                            ORDER BY rk.rank, json_extract(j, '$[1]'), json_extract(j, '$[0]')) AS rn
  FROM pick JOIN rk ON rk.node = json_extract(j, '$[2]')
  WHERE j IS NOT NULL
) WHERE rn = 1"
);
