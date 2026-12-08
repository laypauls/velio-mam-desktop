//! 분류: Validation / Boundary (DB 접근 전 검증 — 순수 함수). DB 를 쓰는 경로는 `tests/record_struct.rs`.
use serde_json::json;

use super::*;

const OPTS: StructOpts = StructOpts {
    max_depth: 2,
    shape: None,
};

fn ok(v: Value) -> Output {
    parse_output(v, OPTS, true).unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn t_pstruct_33a_numeric_sort_is_zero_padded_and_strings_pass_through() {
    let o = ok(json!({"path": [{"key": "a", "title": "A", "sort": 7}], "sort": 120}));
    assert_eq!(o.sort, "0000000120");
    assert_eq!(o.path.unwrap()[0].sort.as_deref(), Some("0000000007"));
    assert_eq!(
        ok(json!({"path": [{"key": "a", "title": "A"}], "sort": "s01e03"})).sort,
        "s01e03"
    );
    assert_eq!(ok(Value::Null).path.is_none(), true);
}

#[test]
fn t_pstruct_33b_invalid_shapes_are_rejected() {
    let step = || json!({"key": "a", "title": "A"});
    for bad in [
        json!({}),
        json!(5),
        json!({"path": []}),
        json!({"path": [step(), step(), step()]}),
        json!({"path": [step()], "extra": 1}),
        json!({"path": [{"key": "a", "title": "A", "x": 1}]}),
        json!({"path": [{"key": "a\u{1f}b", "title": "A"}]}),
        json!({"path": [{"key": "  ", "title": "A"}]}),
        json!({"path": [{"key": "a", "title": "\u{200b}"}]}),
        json!({"path": [step()], "sort": 1.5}),
        json!({"path": [step()], "sort": -1}),
        json!({"path": [step()], "sort": 1_000_000_000i64}),
        json!({"path": [step()], "sort": true}),
        json!({"path": [step()], "confidence": 1.01}),
        json!({"path": [step()], "confidence": -0.1}),
        json!({"path": [step()], "confidence": "0.5"}),
        json!({"path": [{"key": "k".repeat(129), "title": "A"}]}),
        json!({"path": [{"key": "a", "title": "t".repeat(201)}]}),
        json!({"path": [step()], "label": "l".repeat(201)}),
    ] {
        assert!(parse_output(bad.clone(), OPTS, true).is_err(), "{bad}");
    }
}

#[test]
fn t_pstruct_33c_boundaries_pass_and_label_is_cleaned() {
    let o = ok(json!({
        "path": [{"key": "k".repeat(128), "title": "t".repeat(200)}],
        "label": "  A\u{200b}\nB  ", "confidence": 0
    }));
    assert_eq!(o.label.as_deref(), Some("A B"));
    assert_eq!(o.confidence, 0.0);
    assert_eq!(
        ok(json!({"path": [{"key": "a", "title": "A"}], "sort": 999_999_999})).sort,
        "0999999999"
    );
}
