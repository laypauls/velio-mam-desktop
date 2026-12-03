//! 구성 배치·집계·갤러리 SQL — 한 곳에 둔 공통 조각(매크로)과 질의 상수 (명세 §2.1 ~ §2.4).
//!
//! 인자 번호는 모든 질의에서 같다: `?1` plugin_ref, `?2` provider_ref, `?3` minConfidence(REAL),
//! `?4` assetKinds JSON 배열, `?5` include_missing(0/1). 갤러리 질의는 `?6`(온라인 볼륨 id JSON — NULL 이면 제한 없음)과
//! 그 뒤 번호를 더 쓴다. 숨김 조각(`not_in_hidden_folder!`)과 범위 조각(`mam_db::asset_in_scope!`)을 그대로 이어 붙인다.
//!
//! 배치 위치: ① 자산별 수정(재매핑을 따라감) ② 원래 노드 NULL → 분류되지 않음 ③ 신뢰도 미만 → 확인 필요(-1)
//! ④ 원래 노드(재매핑을 따라감). `minMembers` 는 Rust 집계(`census.rs`)에서 적용한다.

/// 배치 위치 식 — 별칭 `m`(소속)·`o`(수정)·`ro`(수정의 재매핑)·`rm`(소속의 재매핑)
macro_rules! struct_eff_expr {
    () => {
        "CASE
   WHEN o.asset_id IS NOT NULL THEN COALESCE(ro.to_node_id, o.node_id)
   WHEN m.node_id IS NULL THEN NULL
   WHEN m.confidence < ?3 THEN -1
   ELSE COALESCE(rm.to_node_id, m.node_id)
 END"
    };
}

/// 소속 행 `m` 에 붙는 조인 (별칭 고정: `a`, `l`, `o`, `ro`, `rm`)
macro_rules! struct_member_joins {
    () => {
        "JOIN media_assets a ON a.asset_id = m.asset_id AND a.status = 'active'
 JOIN file_locations l ON l.asset_id = m.asset_id AND l.detached_at IS NULL
 LEFT JOIN plugin_struct_overrides o
   ON o.plugin_ref = m.plugin_ref AND o.provider_ref = m.provider_ref AND o.asset_id = m.asset_id
 LEFT JOIN plugin_struct_remaps ro ON ro.from_node_id = o.node_id
 LEFT JOIN plugin_struct_remaps rm ON rm.from_node_id = m.node_id"
    };
}

/// 표시 조건 — 종류, 파일 없음, 숨김 제외(V13), 범위(V34). 숨김 제외는 수정·재매핑을 적용한 **뒤** 위치(활성 위치) 기준으로 한 번 적용한다.
macro_rules! struct_visible {
    () => {
        concat!(
            "a.media_type IN (SELECT value FROM json_each(?4))
 AND (l.presence = 'present' OR ?5)
 AND ",
            $crate::scan::not_in_hidden_folder!(),
            "
 AND ",
            mam_db::asset_in_scope!()
        )
    };
}

/// 집계: 구성 하나의 표시 대상 소속을 (배치 위치, 정렬 키)별로 센다 (`eff` NULL = 분류되지 않음, -1 = 확인 필요).
/// 정렬 키별로 나누는 이유는 `minMembers` 가 파일 수가 아니라 **서로 다른 정렬 키 수**를 보기 때문이다 (`census.rs`).
pub const CENSUS_SQL: &str = concat!(
    "SELECT eff, sort_key, count(*) FROM (
  SELECT ",
    struct_eff_expr!(),
    " AS eff, m.sort_key AS sort_key
  FROM plugin_struct_members m
  ",
    struct_member_joins!(),
    "
  WHERE m.plugin_ref = ?1 AND m.provider_ref = ?2 AND ",
    struct_visible!(),
    "
) GROUP BY eff, sort_key"
);

/// 분류 전 = 종류·범위·표시 조건을 만족하지만 소속 행이 없는 활성 자산
pub const UNPROCESSED_SQL: &str = concat!(
    "SELECT count(*) FROM file_locations l
JOIN media_assets a ON a.asset_id = l.asset_id AND a.status = 'active'
WHERE l.detached_at IS NULL AND ",
    struct_visible!(),
    "
  AND NOT EXISTS (SELECT 1 FROM plugin_struct_members m
                  WHERE m.plugin_ref = ?1 AND m.provider_ref = ?2 AND m.asset_id = a.asset_id)"
);

/// 구성의 모든 노드 (`uq_pstruct_nodes_path` 접두 SEARCH)
pub const NODES_SQL: &str =
    "SELECT node_id, parent_id, depth, title, sort_key FROM plugin_struct_nodes
WHERE plugin_ref = ?1 AND provider_ref = ?2";

/// 합쳐진 노드 표시(merged 배지)·후보 집합 계산용
pub const REMAPS_SQL: &str =
    "SELECT from_node_id, to_node_id, origin_from FROM plugin_struct_remaps
WHERE plugin_ref = ?1 AND provider_ref = ?2";

/// 노드 갤러리 안쪽 질의 — `?7` = 소속의 원래 노드가 될 수 있는 집합 B(JSON), `?6` = 온라인 볼륨 id(JSON, NULL = 제한 없음).
/// 앞 가지는 소속의 원래 노드가 B 인 자산, 뒤 가지는 수정이 B 를 가리키는 자산이다. 바깥에서 `eff ∈ S` 로 거른다.
/// `INDEXED BY` 로 노드 인덱스를 고정한다 — 없으면 계획기가 통계 없이 소속 PK 접두(`plugin_ref`·`provider_ref`)를 골라 구성 전체를 훑는다
/// (T-pstruct-21). `node_id` 는 전역 유일이라 노드 조건만으로 충분하고 `plugin_ref`·`provider_ref` 는 방어용 필터다.
macro_rules! node_page_core {
    () => {
        concat!(
            "WITH rk AS MATERIALIZED (SELECT value AS node, key AS rank FROM json_each(?8))
SELECT t.asset_id AS asset_id, t.sort_key AS sort_key, rk.rank AS rank FROM (
  SELECT m.asset_id AS asset_id, m.sort_key AS sort_key, ",
            struct_eff_expr!(),
            " AS eff
  FROM plugin_struct_members m INDEXED BY idx_pstruct_members_node ",
            struct_member_joins!(),
            "
  WHERE m.node_id IN (SELECT value FROM json_each(?7))
    AND m.plugin_ref = ?1 AND m.provider_ref = ?2 AND ",
            struct_visible!(),
            "
    AND (?6 IS NULL OR l.volume_id IN (SELECT value FROM json_each(?6)))
  UNION
  SELECT m.asset_id AS asset_id, m.sort_key AS sort_key, ",
            struct_eff_expr!(),
            " AS eff
  FROM plugin_struct_overrides o2 INDEXED BY idx_pstruct_overrides_node
  JOIN plugin_struct_members m ON m.plugin_ref = o2.plugin_ref AND m.provider_ref = o2.provider_ref AND m.asset_id = o2.asset_id
  ",
            struct_member_joins!(),
            "
  WHERE o2.node_id IN (SELECT value FROM json_each(?7))
    AND o2.plugin_ref = ?1 AND o2.provider_ref = ?2 AND ",
            struct_visible!(),
            "
    AND (?6 IS NULL OR l.volume_id IN (SELECT value FROM json_each(?6)))
) t
JOIN rk ON rk.node = t.eff
WHERE 1"
        )
    };
}

/// 노드 첫 페이지·위치 이동 (`?9` = limit, `?10` = offset).
/// 정렬 = `(rank, sort_key, asset_id)` — `rank` 는 `?8`(표시 하위 노드를 **표시 순서 전위**로 나열한 JSON)의 배열 위치이고,
/// 소속의 배치 위치(`eff`)가 정한다. 즉 소속의 `sort` 는 **자기 노드 안**의 순서이고 노드 간 순서는 트리 순서다.
pub const NODE_PAGE_FIRST_SQL: &str = concat!(
    node_page_core!(),
    "
ORDER BY rk.rank, t.sort_key, t.asset_id LIMIT ?9 OFFSET ?10"
);
/// 노드 다음 페이지 (`?9`·`?10`·`?11` = 커서 `(rank, sort_key, asset_id)`, `?12` = limit)
pub const NODE_PAGE_AFTER_SQL: &str = concat!(
    node_page_core!(),
    "
  AND (rk.rank, t.sort_key, t.asset_id) > (?9, ?10, ?11)
ORDER BY rk.rank, t.sort_key, t.asset_id LIMIT ?12"
);
/// 노드 이전 페이지 (역순으로 읽는다 — 호출자가 뒤집는다)
pub const NODE_PAGE_BEFORE_SQL: &str = concat!(
    node_page_core!(),
    "
  AND (rk.rank, t.sort_key, t.asset_id) < (?9, ?10, ?11)
ORDER BY rk.rank DESC, t.sort_key DESC, t.asset_id DESC LIMIT ?12"
);

/// 가상 노드(분류되지 않음·확인 필요) 질의 본체 — `?7` = 작은 1단 노드(minMembers 미만)와 그 하위 노드 JSON, `?8` = `'unclassified'|'review'`.
/// 소속 PK 순서(= `asset_id` 순)라 임시 정렬이 없다.
macro_rules! virtual_page_core {
    () => {
        concat!(
            "SELECT m.asset_id FROM plugin_struct_members m ",
            struct_member_joins!(),
            "
WHERE m.plugin_ref = ?1 AND m.provider_ref = ?2 AND ",
            struct_visible!(),
            "
  AND (?6 IS NULL OR l.volume_id IN (SELECT value FROM json_each(?6)))
  AND CASE ?8
        WHEN 'review' THEN ",
            struct_eff_expr!(),
            " = -1
        ELSE (",
            struct_eff_expr!(),
            " IS NULL OR ",
            struct_eff_expr!(),
            " IN (SELECT value FROM json_each(?7)))
      END"
        )
    };
}

/// 필터 반영 건수 — 페이지 질의와 **같은 조각**(`node_page_core!`·`virtual_page_core!`)에서 만든다. `?1` ~ `?8` 만 쓴다
pub const NODE_COUNT_SQL: &str = concat!("SELECT count(*) FROM (", node_page_core!(), ")");
pub const VIRTUAL_COUNT_SQL: &str = concat!("SELECT count(*) FROM (", virtual_page_core!(), ")");

/// 가상 노드 다음 페이지·첫 페이지 (`?9` = 이 id 보다 큰 것, `?10` = limit, `?11` = offset)
pub const VIRTUAL_PAGE_AFTER_SQL: &str = concat!(
    virtual_page_core!(),
    "
  AND m.asset_id > ?9
ORDER BY m.asset_id LIMIT ?10 OFFSET ?11"
);
/// 가상 노드 이전 페이지 (`?9` = 이 id 보다 작은 것, `?10` = limit — 역순으로 읽는다)
pub const VIRTUAL_PAGE_BEFORE_SQL: &str = concat!(
    virtual_page_core!(),
    "
  AND m.asset_id < ?9
ORDER BY m.asset_id DESC LIMIT ?10"
);
