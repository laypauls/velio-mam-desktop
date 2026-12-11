//! 호스트 예약 키 `order` — 같은 원천을 보강하는 플러그인이 겹칠 때의 처리 순서(작을수록 먼저).
//! 설정 파일 최상위 정수 `0..=9999`. 플러그인 스크립트(`settings.get`)와 공개 해시에는 들어가지 않는다.

use serde_json::{Map, Value};

use super::{PluginSettingsStore, lock};

/// 예약 키 이름
pub(crate) const ORDER_KEY: &str = "order";
/// 키가 없거나 무효이거나 설정을 선언하지 않은 플러그인의 순서
pub const DEFAULT_ORDER: i32 = 100;
const MAX_ORDER: i64 = 9999;

/// JSON 정수 `0..=9999` 만 유효 — `150.0`·`"150"`·음수·10000 이상·null 은 `None`
pub(crate) fn parse_order(v: &Value) -> Option<i32> {
    let n = match v {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))?,
        _ => return None,
    };
    (0..=MAX_ORDER).contains(&n).then_some(n as i32)
}

/// 기본값 맵 정리 — 템플릿의 `order` 가 무효이면 [`DEFAULT_ORDER`], 없으면 그대로(키 없음 = 기본값)
pub(crate) fn sanitize_default(values: &mut Map<String, Value>) {
    if let Some(v) = values.get(ORDER_KEY)
        && parse_order(v).is_none()
    {
        values.insert(ORDER_KEY.to_owned(), Value::from(DEFAULT_ORDER));
    }
}

/// 병합된 값에서 순서를 읽는다
pub(crate) fn order_of(values: &Map<String, Value>) -> i32 {
    values
        .get(ORDER_KEY)
        .and_then(parse_order)
        .unwrap_or(DEFAULT_ORDER)
}

impl PluginSettingsStore {
    /// 처리 순서 — 설정을 선언하지 않았으면 [`DEFAULT_ORDER`].
    /// 캐시가 있으면 `public` 과 같은 경로(1 초 stat 간격). 캐시가 없으면 **캐시를 채우지 않고** 읽는다 —
    /// 목록 조회가 먼저 캐시를 "파일 없음" 으로 채워 둬서 직후 저장한 파일을 `settings.get` 이 1 초간 못 보는 일을 막는다
    pub fn order(&self, id: &str) -> i32 {
        let Some(slot) = self.slot(id) else {
            return DEFAULT_ORDER;
        };
        if lock(&slot.cache).is_some() {
            return order_of(&self.snapshot(id, &slot, false).0.values);
        }
        let obs = self.observe(id);
        let eff = self.load(id, &slot.template, &slot.secret_keys, obs.sig);
        order_of(&eff.values)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // 분류: Boundary(0·9999·10000) / Validation(형식)

    #[test]
    fn t_enrich_order_unit_01_only_integers_in_range_are_valid() {
        for (v, want) in [
            (json!(0), Some(0)),
            (json!(9999), Some(9999)),
            (json!(150), Some(150)),
            (json!(10000), None),
            (json!(-1), None),
            (json!(150.0), None),
            (json!(150.5), None),
            (json!("150"), None),
            (json!(null), None),
            (json!(true), None),
            (json!(u64::MAX), None),
        ] {
            assert_eq!(parse_order(&v), want, "{v}");
        }
    }
}
