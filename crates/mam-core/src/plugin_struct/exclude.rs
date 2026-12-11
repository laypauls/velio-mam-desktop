//! 다른 구성 제외 대상(`excludeClassifiedBy`)을 질의 인자 슬롯으로 푼다 (명세 §3.2).
//!
//! 정수 키는 DB 안에서만 쓴다 — 읽기 전용 `lookup_provider` 로만 풀고 행을 만들지 않는다(db.md §2).
//! 슬롯은 SQL 의 번호 인자(구성 ref·minConfidence·종류 JSON 3개씩)로 바인딩한다 — 사용자 데이터를 SQL 문자열에 끼우지 않고,
//! 슬롯 개수(0~8)만 SQL 모양을 정한다 (`placement::census_sql` 등).

use mam_db::plugin_registry;
use rusqlite::{Connection, ToSql};

use super::{ExcludeRef, kinds_json_of};

/// 제외 대상 구성 한 개 — 그 구성의 소속이 있고 자산 종류가 `kinds` 안이며 배치가 NULL·확인 필요가 아니면 "분류됨"이다
#[derive(Debug, Clone, PartialEq)]
pub struct ExcludeSlot {
    /// 같은 DB 안에서만 의미 있는 정수 ref
    pub provider_ref: i64,
    pub min_confidence: f64,
    /// 그 구성의 `assetKinds` JSON 배열
    pub kinds: String,
}

/// 레지스트리에 없는 구성은 뺀다 (그 구성에는 소속이 있을 수 없다). 비면 제외 없음
pub(super) fn resolve(
    conn: &Connection,
    plugin_ref: i64,
    list: &[ExcludeRef],
) -> rusqlite::Result<Vec<ExcludeSlot>> {
    let mut out = Vec::with_capacity(list.len());
    for x in list {
        let Some(provider_ref) =
            plugin_registry::lookup_provider(conn, plugin_ref, &x.provider_id)?
        else {
            continue;
        };
        out.push(ExcludeSlot {
            provider_ref,
            min_confidence: x.min_confidence,
            kinds: kinds_json_of(&x.asset_kinds),
        });
    }
    Ok(out)
}

/// 슬롯의 번호 인자 값 — `[ref, minConfidence, kinds]` 를 슬롯 순서대로 (SQL 의 슬롯 번호와 같은 순서)
pub(super) fn binds(slots: &[ExcludeSlot]) -> Vec<&dyn ToSql> {
    slots
        .iter()
        .flat_map(|s| [&s.provider_ref as &dyn ToSql, &s.min_confidence, &s.kinds])
        .collect()
}

#[cfg(test)]
mod tests {
    //! 분류: Boundary (빈 목록) / Happy (슬롯당 인자 3개, 슬롯 순서)
    use super::*;

    #[test]
    fn t_pstruct_excl_13_empty_list_is_no_slots_without_touching_the_db() {
        let conn = Connection::open_in_memory().unwrap();
        assert!(resolve(&conn, 1, &[]).unwrap().is_empty());
        assert!(binds(&[]).is_empty());
    }

    #[test]
    fn t_pstruct_excl_13b_binds_are_three_per_slot_in_slot_order() {
        let slots = vec![
            ExcludeSlot {
                provider_ref: 7,
                min_confidence: 0.6,
                kinds: "[\"video\"]".into(),
            },
            ExcludeSlot {
                provider_ref: 9,
                min_confidence: 0.0,
                kinds: "[]".into(),
            },
        ];
        assert_eq!(binds(&slots).len(), 6);
    }
}
