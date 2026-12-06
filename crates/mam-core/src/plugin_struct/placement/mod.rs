//! 구성 배치·집계·갤러리 SQL — 한 곳에 둔 공통 조각(매크로)과 질의 상수 (명세 §2.1 ~ §2.4).
//!
//! 인자 번호는 모든 질의에서 같다: `?1` plugin_ref, `?2` provider_ref, `?3` minConfidence(REAL),
//! `?4` assetKinds JSON 배열, `?5` include_missing(0/1). 갤러리 질의는 `?6`(온라인 볼륨 id JSON — NULL 이면 제한 없음)과
//! 그 뒤 번호를 더 쓴다 (집계 `census_sql` 의 `?6`~ 은 다른 구성 제외 슬롯 3개씩, `UNPROCESSED_SQL` 은 `?1`~`?5` 만).
//! 가상 노드: `virtual_sql` 참고 — 번호가 이어지도록 질의 종류(분류되지 않음·확인 필요)별로 SQL 을 따로 만든다.
//! 제외 슬롯 개수(0~8)만 SQL 모양을 정하고 값은 모두 번호 인자라 사용자 데이터가 SQL 문자열에 들어가지 않는다.
//! 숨김 조각(`not_in_hidden_folder!`)과 범위 조각(`mam_db::asset_in_scope!`)을 그대로 이어 붙인다.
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

/// 수정(`o`)·재매핑(`ro`·`rm`) 조인 — 소속 행 `m` 이 바깥에 있어야 한다. 그룹 집계(`census_range_sql`)는 `a`·`l` 의 순서가 달라
/// 이 부분만 따로 쓴다.
macro_rules! struct_override_joins {
    () => {
        "LEFT JOIN plugin_struct_overrides o
   ON o.plugin_ref = m.plugin_ref AND o.provider_ref = m.provider_ref AND o.asset_id = m.asset_id
 LEFT JOIN plugin_struct_remaps ro ON ro.from_node_id = o.node_id
 LEFT JOIN plugin_struct_remaps rm ON rm.from_node_id = m.node_id"
    };
}

/// 소속 행 `m` 에 붙는 조인 (별칭 고정: `a`, `l`, `o`, `ro`, `rm`). `CROSS JOIN` 은 조인 순서 고정 힌트다 — `ANALYZE` 통계가 있는 DB 에서
/// 계획기가 자산 인덱스(`a`)를 바깥으로 뒤집어 소속을 자산 인덱스로 찾으면 100만 건에서 20% 이상 느렸다(소속 PK 순서 훑기가 최선)
macro_rules! struct_member_joins {
    () => {
        concat!(
            "CROSS JOIN media_assets a ON a.asset_id = m.asset_id AND a.status = 'active'
 CROSS JOIN file_locations l ON l.asset_id = m.asset_id AND l.detached_at IS NULL
 ",
            struct_override_joins!()
        )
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

/// 그룹 소속 조건 (명세 §3.4) — `?N`(번호 인자 리터럴) = 그룹 범위 JSON `[[volume_id, lo, hi], ...]` (`library_groups::ranges::to_json`).
/// 별칭 `l`(활성 위치)이 바깥에 있어야 한다. 경로는 SQL 문자열에 끼우지 않고 JSON 으로 바인딩한다. 그룹 JSON 은 언제나 **마지막 번호 인자**다.
macro_rules! group_loc_pred {
    ($n:literal) => {
        concat!(
            "EXISTS (SELECT 1 FROM json_each(",
            $n,
            ") g
        WHERE l.volume_id = json_extract(g.value, '$[0]')
          AND l.path_key >= json_extract(g.value, '$[1]')
          AND l.path_key <  json_extract(g.value, '$[2]'))"
        )
    };
}

/// [`group_loc_pred!`] 의 런타임 판 (번호가 SQL 모양마다 다른 가상 노드 질의용) — 같은 문구를 쓴다
fn group_loc_pred_at(n: usize) -> String {
    group_loc_pred!("?{n}").replace("{n}", &n.to_string())
}

/// 다른 구성 제외 (§1.1) — 슬롯 `slots` 개(번호 인자 `first + 3i` = 구성 ref, `+1` = minConfidence, `+2` = 종류 JSON, [`super::exclude::ExcludeSlot`]).
/// 별칭 `m`(소속)·`a`(자산)가 바깥에 있어야 한다. 호출자가 `eff IS NULL` 일 때만 평가하도록 감싼다(무손실 — ADR-4).
/// 슬롯마다 대상 구성 Qi 의 소속이 있고, 자산 종류가 Qi 종류 안이며, Qi 배치가 NULL·-1 이 아니면 참이다
/// (수정 행이 있으면 수정의 노드 유무, 없으면 원래 노드 유무와 신뢰도). 슬롯 사이는 OR — 하나라도 분류했으면 제외.
/// 행마다 `json_each`·`json_extract` 를 돌리지 않고 구성 ref 를 번호 인자로 직접 받아 소속·수정을 키 한 행으로 찾는다.
/// 슬롯이 없으면 `0` (EXISTS 없음).
fn excluded_by_others(slots: usize, first: usize) -> String {
    if slots == 0 {
        return "0".to_owned();
    }
    let parts: Vec<String> = (0..slots)
        .map(|i| {
            let (p, c, k) = (first + 3 * i, first + 3 * i + 1, first + 3 * i + 2);
            format!(
                "EXISTS (SELECT 1 FROM plugin_struct_members mx
   LEFT JOIN plugin_struct_overrides ox
     ON ox.plugin_ref = mx.plugin_ref AND ox.provider_ref = mx.provider_ref AND ox.asset_id = mx.asset_id
  WHERE mx.plugin_ref = m.plugin_ref AND mx.provider_ref = ?{p} AND mx.asset_id = m.asset_id
    AND a.media_type IN (SELECT value FROM json_each(?{k}))
    AND CASE WHEN ox.asset_id IS NOT NULL THEN ox.node_id IS NOT NULL
             ELSE mx.node_id IS NOT NULL AND mx.confidence >= ?{c} END)"
            )
        })
        .collect();
    format!("({})", parts.join(" OR "))
}

/// 집계: 구성 하나의 표시 대상 소속을 (배치 위치, 정렬 키, 제외 여부)별로 센다 (`eff` NULL = 분류되지 않음, -1 = 확인 필요).
/// 정렬 키별로 나누는 이유는 `minMembers` 가 파일 수가 아니라 **서로 다른 정렬 키 수**를 보기 때문이다 (`census.rs`) —
/// 노드에 배치된 행에만 필요하므로 `eff` 가 NULL·-1 인 행은 정렬 키를 NULL 로 접어 그룹 수를 줄인다(소속마다 서로 다른 정렬 키라도 한 그룹).
/// 인자: `?1`~`?5` 공통, `?6`~ = 제외 슬롯 `slots` 개. `ex` 는 `eff` 가 NULL 이고 다른 구성에 분류된 행만 1.
/// 마지막 열 `ids` = 제외되지 않은 "분류되지 않음"·"확인 필요" 그룹의 `asset_id` 쉼표 목록(그 외 그룹은 NULL) — 기본 필터 가상 페이지의 id 목록(F1).
/// 안쪽 `LIMIT -1` 은 최적화 장벽이다 — 없으면 SQLite 가 서브쿼리를 바깥 집계에 합쳐 `ex`(상관 서브쿼리 포함)를 GROUP BY 키와 `group_concat`
/// 인자로 **두 번** 평가한다(100만 건에서 1.3 s 추가). 있으면 코루틴으로 행마다 한 번만 계산한다.
pub fn census_sql(slots: usize) -> String {
    format!(
        "SELECT eff, sk, ex, count(*),
       group_concat(CASE WHEN ex = 0 AND (eff IS NULL OR eff = -1) THEN asset_id END)
FROM (
  SELECT eff, CASE WHEN eff IS NULL OR eff = -1 THEN NULL ELSE sort_key END AS sk, ex, asset_id FROM (
    SELECT {eff} AS eff, m.sort_key AS sort_key, m.asset_id AS asset_id,
           CASE WHEN ({eff}) IS NOT NULL THEN 0
                ELSE {excl} END AS ex
    FROM plugin_struct_members m
    {joins}
    WHERE m.plugin_ref = ?1 AND m.provider_ref = ?2 AND {visible}
    LIMIT -1
  )
) GROUP BY eff, sk, ex",
        eff = struct_eff_expr!(),
        excl = excluded_by_others(slots, 6),
        joins = struct_member_joins!(),
        visible = struct_visible!(),
    )
}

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
    ($extra:expr) => {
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
    AND (?6 IS NULL OR l.volume_id IN (SELECT value FROM json_each(?6)))",
            $extra,
            "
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
    AND (?6 IS NULL OR l.volume_id IN (SELECT value FROM json_each(?6)))",
            $extra,
            "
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
    node_page_core!(""),
    "
ORDER BY rk.rank, t.sort_key, t.asset_id LIMIT ?9 OFFSET ?10"
);
/// 노드 다음 페이지 (`?9`·`?10`·`?11` = 커서 `(rank, sort_key, asset_id)`, `?12` = limit)
pub const NODE_PAGE_AFTER_SQL: &str = concat!(
    node_page_core!(""),
    "
  AND (rk.rank, t.sort_key, t.asset_id) > (?9, ?10, ?11)
ORDER BY rk.rank, t.sort_key, t.asset_id LIMIT ?12"
);
/// 노드 이전 페이지 (역순으로 읽는다 — 호출자가 뒤집는다)
pub const NODE_PAGE_BEFORE_SQL: &str = concat!(
    node_page_core!(""),
    "
  AND (rk.rank, t.sort_key, t.asset_id) < (?9, ?10, ?11)
ORDER BY rk.rank DESC, t.sort_key DESC, t.asset_id DESC LIMIT ?12"
);

/// 가상 노드 질의의 뒤쪽 인자 — 키셋·limit·offset 의 번호 배치를 정한다
#[derive(Clone, Copy)]
enum VirtualTail {
    /// `after_id`, `limit`, `offset`
    After,
    /// `before_id`, `limit`
    Before,
    /// 없음 (건수)
    Count,
}

/// 가상 노드(분류되지 않음·확인 필요) 질의 — 소속 PK 순서(= `asset_id` 순)라 임시 정렬이 없다.
/// 번호 인자(빈 번호 없이 이어진다): `?1`~`?6` 노드 질의와 같음, 분류되지 않음만 `?7` = 작은 1단 노드(minMembers 미만)와 그 하위 노드 JSON
/// 그 뒤 `tail` 인자(`VirtualTail`), 그 뒤 분류되지 않음만 제외 슬롯 `slots` 개 ([`excluded_by_others`]).
/// 확인 필요(`review`)는 다른 구성 제외·작은 노드와 무관해 이 인자들이 없다.
/// `group` = 그룹 거름(`group_loc_pred!`) 추가 — 그룹 JSON 은 항상 **마지막 번호 인자**(꼬리 인자·제외 슬롯 뒤)다.
fn virtual_sql(review: bool, slots: usize, tail: VirtualTail, group: bool) -> String {
    let first = if review { 7 } else { 8 };
    let (tail_sql, tail_n) = match tail {
        VirtualTail::After => (
            format!(
                "\n  AND m.asset_id > ?{first}\nORDER BY m.asset_id LIMIT ?{} OFFSET ?{}",
                first + 1,
                first + 2
            ),
            3,
        ),
        VirtualTail::Before => (
            format!(
                "\n  AND m.asset_id < ?{first}\nORDER BY m.asset_id DESC LIMIT ?{}",
                first + 1
            ),
            2,
        ),
        VirtualTail::Count => (String::new(), 0),
    };
    let place = if review {
        format!("{} = -1", struct_eff_expr!())
    } else {
        format!(
            "CASE WHEN ({eff}) IS NULL THEN NOT {excl}
        ELSE ({eff}) IN (SELECT value FROM json_each(?7)) END",
            eff = struct_eff_expr!(),
            excl = excluded_by_others(slots, first + tail_n),
        )
    };
    let group_pred = if group {
        let n = first + tail_n + if review { 0 } else { 3 * slots };
        format!("\n  AND {}", group_loc_pred_at(n))
    } else {
        String::new()
    };
    let select = format!(
        "SELECT m.asset_id FROM plugin_struct_members m {joins}
WHERE m.plugin_ref = ?1 AND m.provider_ref = ?2 AND {visible}
  AND (?6 IS NULL OR l.volume_id IN (SELECT value FROM json_each(?6)))
  AND {place}{group_pred}",
        joins = struct_member_joins!(),
        visible = struct_visible!(),
    );
    match tail {
        VirtualTail::Count => format!("SELECT count(*) FROM ({select})"),
        _ => format!("{select}{tail_sql}"),
    }
}

/// 노드 필터 반영 건수 — 페이지 질의와 **같은 조각**(`node_page_core!`)에서 만든다 (`?1` ~ `?8`)
pub const NODE_COUNT_SQL: &str = concat!("SELECT count(*) FROM (", node_page_core!(""), ")");

/// 가상 노드 필터 반영 건수 — 페이지 질의와 **같은 조각**에서 만든다
pub fn virtual_count_sql(review: bool, slots: usize, group: bool) -> String {
    virtual_sql(review, slots, VirtualTail::Count, group)
}

/// 가상 노드 다음 페이지·첫 페이지 (`after_id` = 이 id 보다 큰 것, `limit`, `offset`)
pub fn virtual_page_after_sql(review: bool, slots: usize, group: bool) -> String {
    virtual_sql(review, slots, VirtualTail::After, group)
}

/// 가상 노드 이전 페이지 (`before_id` = 이 id 보다 작은 것, `limit` — 역순으로 읽는다)
pub fn virtual_page_before_sql(review: bool, slots: usize, group: bool) -> String {
    virtual_sql(review, slots, VirtualTail::Before, group)
}

mod group;
pub use group::*;
mod probe;
pub use probe::*;
mod cover;
pub use cover::*;
