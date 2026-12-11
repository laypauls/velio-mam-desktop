//! 단일 자산 배치 질의 — TMDB 전송 범위 판정(그룹 표시 여부)이 쓴다. 조각(매크로)은 `placement/mod.rs` 의 것을 그대로 재사용한다
//! (문자열 복제 없음 — 배치·표시 조건이 바뀌면 이 질의도 같이 바뀐다).

/// `?1`~`?5` = 기존 구성 질의 계약(plugin_ref, provider_ref, minConfidence, assetKinds JSON, include_missing), `?6` = asset_id.
/// 행 = 자산의 활성 위치 `(volume_id, path_key)`, 사용자 개별 이동 여부 `moved`, 배치 위치 `eff`(NULL = 분류되지 않음, -1 = 확인 필요).
/// 표시 조건(`struct_visible!`: 종류·present·숨김 폴더·플러그인 범위)을 만족하는 소속 행만 나온다. 소속 PK 점 조회 → 자산 PK → 활성 위치 인덱스
pub const ASSET_PLACEMENT_SQL: &str = concat!(
    "SELECT l.volume_id, l.path_key, o.asset_id IS NOT NULL AS moved, ",
    struct_eff_expr!(),
    " AS eff
FROM plugin_struct_members m ",
    struct_member_joins!(),
    "
WHERE m.plugin_ref = ?1 AND m.provider_ref = ?2 AND m.asset_id = ?6 AND ",
    struct_visible!()
);
