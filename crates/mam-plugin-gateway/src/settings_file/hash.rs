//! 정규 해시 — 비밀을 뺀 값을 키 재귀 정렬로 compact 직렬화한 뒤 blake3. `serde_json` 의 `preserve_order` 가 켜져도 같은 값이면 같은 해시.

use std::collections::BTreeSet;

use serde_json::{Map, Value};

use super::order::ORDER_KEY;

const HASH_HEX: usize = 32;

fn write(v: &Value, out: &mut String) {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            out.push('{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(k.clone()).to_string());
                out.push(':');
                write(&m[k], out);
            }
            out.push('}');
        }
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write(x, out);
            }
            out.push(']');
        }
        scalar => out.push_str(&scalar.to_string()),
    }
}

/// 비밀 키와 호스트 예약 키 `order` 를 뺀 최상위 객체의 정규 해시(hex 앞 32자)
pub(crate) fn public_hash(values: &Map<String, Value>, secrets: &BTreeSet<String>) -> String {
    let public: Map<String, Value> = values
        .iter()
        .filter(|(k, _)| !secrets.contains(k.as_str()) && k.as_str() != ORDER_KEY)
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let mut text = String::new();
    write(&Value::Object(public), &mut text);
    let mut hex = blake3::hash(text.as_bytes()).to_hex().to_string();
    hex.truncate(HASH_HEX);
    hex
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    // 분류: Happy / Boundary(키 순서·중첩) / Business rule(비밀 제외)

    #[test]
    fn t_psettings_hash_01_key_order_and_nesting_do_not_change_the_hash() {
        let none = BTreeSet::new();
        let a = obj(json!({"a": 1, "b": {"x": [1, {"p": 1, "q": 2}], "y": null}}));
        let b = obj(json!({"b": {"y": null, "x": [1, {"q": 2, "p": 1}]}, "a": 1}));
        assert_eq!(public_hash(&a, &none), public_hash(&b, &none));
        assert_eq!(public_hash(&a, &none).len(), HASH_HEX);
        let c = obj(json!({"a": 2, "b": {"x": [1, {"p": 1, "q": 2}], "y": null}}));
        assert_ne!(public_hash(&a, &none), public_hash(&c, &none));
        // 배열 순서는 의미가 있다
        let d = obj(json!({"l": [1, 2]}));
        let e = obj(json!({"l": [2, 1]}));
        assert_ne!(public_hash(&d, &none), public_hash(&e, &none));
    }

    #[test]
    fn t_psettings_hash_02_secrets_are_excluded() {
        let secrets: BTreeSet<String> = ["k".to_owned()].into();
        let a = obj(json!({"k": "one", "v": 1}));
        let b = obj(json!({"k": "two", "v": 1}));
        assert_eq!(public_hash(&a, &secrets), public_hash(&b, &secrets));
        assert_ne!(
            public_hash(&a, &BTreeSet::new()),
            public_hash(&b, &BTreeSet::new())
        );
    }
}
