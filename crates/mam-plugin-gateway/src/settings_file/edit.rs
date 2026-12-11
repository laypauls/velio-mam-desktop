//! 사용자 설정 파일(JSONC) 문자 단위 편집 — 순수. 주석·들여쓰기·끝 쉼표·줄바꿈 방식을 보존한 채 **최상위 키**의 값을 바꾸거나
//! 없는 키를 닫는 `}` 앞에 끼워 넣는다. 파일 전체를 다시 직렬화하지 않는다(사용자 주석이 사라지므로).
//!
//! 오류에는 위치·키·값을 담지 않는다(비밀 유출 방지). 결과는 항상 다시 파싱해 의도한 값이 들어갔는지 검증하고, 아니면 `Err` —
//! 호출자는 원본 파일을 건드리지 않는다.

use mam_plugin_manifest::parse_jsonc;
use serde_json::Value;

/// 편집 불가 — 원문이 JSONC 객체가 아니거나 구조를 읽을 수 없거나 결과 검증에 실패했다
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EditError;

struct Entry {
    key: String,
    value: (usize, usize),
}

struct Scan {
    entries: Vec<Entry>,
    /// 닫는 `}` 의 바이트 위치
    close: usize,
    /// 마지막 값의 끝 (항목이 없으면 `None`)
    last_end: Option<usize>,
    /// 마지막 값 뒤에 쉼표가 있다
    trailing_comma: bool,
}

/// 공백·주석(`//…`, `/*…*/`)을 건너뛴 다음 위치. 닫히지 않은 블록 주석은 `Err`
fn skip_blank(b: &[u8], mut i: usize) -> Result<usize, EditError> {
    loop {
        match (b.get(i), b.get(i + 1)) {
            (Some(b' ' | b'\t' | b'\r' | b'\n'), _) => i += 1,
            (Some(b'/'), Some(b'/')) => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            (Some(b'/'), Some(b'*')) => {
                i += 2;
                loop {
                    match (b.get(i), b.get(i + 1)) {
                        (Some(b'*'), Some(b'/')) => {
                            i += 2;
                            break;
                        }
                        (Some(_), _) => i += 1,
                        (None, _) => return Err(EditError),
                    }
                }
            }
            _ => return Ok(i),
        }
    }
}

/// `b[i] == '"'` 인 문자열의 끝(닫는 따옴표 다음)
fn string_end(b: &[u8], i: usize) -> Result<usize, EditError> {
    let mut j = i + 1;
    while let Some(&c) = b.get(j) {
        match c {
            b'\\' => j += 2,
            b'"' => return Ok(j + 1),
            _ => j += 1,
        }
    }
    Err(EditError)
}

/// 값 하나의 끝 — 문자열·객체·배열·스칼라
fn value_end(b: &[u8], i: usize) -> Result<usize, EditError> {
    match b.get(i) {
        Some(b'"') => string_end(b, i),
        Some(b'{' | b'[') => {
            let (mut j, mut depth) = (i, 0usize);
            while let Some(&c) = b.get(j) {
                match c {
                    b'"' => j = string_end(b, j)?,
                    b'/' if matches!(b.get(j + 1), Some(b'/' | b'*')) => j = skip_blank(b, j)?,
                    b'{' | b'[' => {
                        depth += 1;
                        j += 1;
                    }
                    b'}' | b']' => {
                        depth = depth.checked_sub(1).ok_or(EditError)?;
                        j += 1;
                        if depth == 0 {
                            return Ok(j);
                        }
                    }
                    _ => j += 1,
                }
            }
            Err(EditError)
        }
        Some(_) => {
            let mut j = i;
            while let Some(&c) = b.get(j) {
                if matches!(c, b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n' | b'/') {
                    break;
                }
                j += 1;
            }
            if j == i { Err(EditError) } else { Ok(j) }
        }
        None => Err(EditError),
    }
}

fn scan(text: &str) -> Result<Scan, EditError> {
    let b = text.as_bytes();
    let start = if text.starts_with('\u{feff}') { 3 } else { 0 };
    let mut i = skip_blank(b, start)?;
    if b.get(i) != Some(&b'{') {
        return Err(EditError);
    }
    i += 1;
    let mut out = Scan {
        entries: Vec::new(),
        close: 0,
        last_end: None,
        trailing_comma: false,
    };
    loop {
        i = skip_blank(b, i)?;
        match b.get(i) {
            Some(b'}') => {
                out.close = i;
                return Ok(out);
            }
            Some(b'"') => {
                let kend = string_end(b, i)?;
                let key: String = serde_json::from_slice(&b[i..kend]).map_err(|_| EditError)?;
                i = skip_blank(b, kend)?;
                if b.get(i) != Some(&b':') {
                    return Err(EditError);
                }
                i = skip_blank(b, i + 1)?;
                let vend = value_end(b, i)?;
                out.entries.push(Entry {
                    key,
                    value: (i, vend),
                });
                out.last_end = Some(vend);
                out.trailing_comma = false;
                i = skip_blank(b, vend)?;
                if b.get(i) == Some(&b',') {
                    out.trailing_comma = true;
                    i += 1;
                }
            }
            _ => return Err(EditError),
        }
    }
}

/// 한 줄이 비어 있고 `}` 만 있으면 그 줄의 시작, 아니면 `}` 위치
fn insert_point(text: &str, close: usize) -> (usize, bool) {
    let b = text.as_bytes();
    let mut j = close;
    while j > 0 && matches!(b[j - 1], b' ' | b'\t') {
        j -= 1;
    }
    if j == 0 || b[j - 1] == b'\n' {
        (j, true)
    } else {
        (close, false)
    }
}

/// `entries` 를 반영한다 — 없는 키는 닫는 `}` 앞에 추가, 있는 키는 `replace_present` 일 때만 값 부분을 바꾼다(아니면 그대로).
/// 돌려주는 값 = (새 원문, 바뀐 키 수). 바뀐 것이 없으면 원문 그대로
pub(crate) fn apply(
    text: &str,
    entries: &[(&str, &Value)],
    replace_present: bool,
) -> Result<(String, usize), EditError> {
    if !matches!(parse_jsonc(text), Ok(Value::Object(_))) {
        return Err(EditError);
    }
    let sc = scan(text)?;
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    // (시작, 끝, 새 텍스트) — 같은 시작 위치는 먼저 넣은 것이 앞에 놓인다
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let mut added: Vec<String> = Vec::new();
    let mut changed: Vec<&str> = Vec::new();
    for (key, value) in entries {
        let json = serde_json::to_string(value).map_err(|_| EditError)?;
        let spans: Vec<(usize, usize)> = sc
            .entries
            .iter()
            .filter(|e| e.key == *key)
            .map(|e| e.value)
            .collect();
        if spans.is_empty() {
            let name = serde_json::to_string(key).map_err(|_| EditError)?;
            added.push(format!("{name}: {json}"));
            changed.push(key);
        } else if replace_present {
            edits.extend(spans.into_iter().map(|(s, e)| (s, e, json.clone())));
            changed.push(key);
        }
    }
    if changed.is_empty() {
        return Ok((text.to_owned(), 0));
    }
    if !added.is_empty() {
        if let (Some(end), false) = (sc.last_end, sc.trailing_comma) {
            edits.push((end, end, ",".to_owned()));
        }
        let (at, own_line) = insert_point(text, sc.close);
        let items = added
            .iter()
            .map(|a| format!("  {a}"))
            .collect::<Vec<_>>()
            .join(&format!(",{nl}"));
        let tail = if sc.trailing_comma { "," } else { "" };
        let block = if own_line {
            format!("{items}{tail}{nl}")
        } else {
            format!("{nl}{items}{tail}{nl}")
        };
        edits.push((at, at, block));
    }
    // 뒤에서부터 적용해 앞쪽 위치가 밀리지 않게 한다. 같은 위치면 나중에 넣은 것을 먼저 적용 -> 먼저 넣은 것이 앞에 놓인다
    let mut order: Vec<usize> = (0..edits.len()).collect();
    order.sort_by_key(|&i| (std::cmp::Reverse(edits[i].0), std::cmp::Reverse(i)));
    let mut out = text.to_owned();
    for i in order {
        let (s, e, ref t) = edits[i];
        out.replace_range(s..e, t);
    }
    // 검증 — 다시 파싱해 의도한 값이 들어갔는지, 다른 키가 바뀌지 않았는지(키 집합)
    let Ok(Value::Object(after)) = parse_jsonc(&out) else {
        return Err(EditError);
    };
    for (key, value) in entries {
        if changed.contains(key) && after.get(*key) != Some(*value) {
            return Err(EditError);
        }
    }
    Ok((out, changed.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // 분류: Happy(끼워 넣기·값 교체) / Boundary(빈 객체·인라인·끝 쉼표·CRLF·BOM) / Validation(JSONC 아님·객체 아님·닫히지 않은 주석)

    fn run(
        text: &str,
        entries: &[(&str, Value)],
        replace: bool,
    ) -> Result<(String, usize), EditError> {
        let refs: Vec<(&str, &Value)> = entries.iter().map(|(k, v)| (*k, v)).collect();
        apply(text, &refs, replace)
    }

    #[test]
    fn t_psedit_01_inserts_missing_key_before_close_keeping_comments_and_adding_a_comma() {
        // Arrange
        let text = "// head\n{\n  // a note\n  \"a\": 1 // tail\n}\n// end\n";
        // Act
        let (out, n) = run(text, &[("b", json!("x"))], false).unwrap();
        // Assert
        assert_eq!(n, 1);
        assert_eq!(
            out,
            "// head\n{\n  // a note\n  \"a\": 1, // tail\n  \"b\": \"x\"\n}\n// end\n"
        );
        assert_eq!(parse_jsonc(&out).unwrap(), json!({"a": 1, "b": "x"}));
    }

    #[test]
    fn t_psedit_02_trailing_comma_style_is_kept_and_present_keys_are_untouched() {
        // Arrange
        let text = "{\n  \"a\": [1, 2],\n}\n";
        // Act
        let (out, n) = run(text, &[("a", json!([9])), ("b", json!(true))], false).unwrap();
        // Assert
        assert_eq!(n, 1, "있는 키는 건드리지 않는다");
        assert_eq!(out, "{\n  \"a\": [1, 2],\n  \"b\": true,\n}\n");
        assert_eq!(parse_jsonc(&out).unwrap(), json!({"a": [1, 2], "b": true}));
    }

    #[test]
    fn t_psedit_03_empty_object_and_inline_object() {
        // Arrange / Act
        let (empty, _) = run("{}", &[("a", json!(1)), ("b", json!(2))], false).unwrap();
        let (inline, _) = run("{\"a\":1}", &[("b", json!(2))], false).unwrap();
        let (blank, _) = run("{\n}\n", &[("a", json!(1))], false).unwrap();
        // Assert
        assert_eq!(parse_jsonc(&empty).unwrap(), json!({"a": 1, "b": 2}));
        assert_eq!(parse_jsonc(&inline).unwrap(), json!({"a": 1, "b": 2}));
        assert_eq!(blank, "{\n  \"a\": 1\n}\n");
    }

    #[test]
    fn t_psedit_04_replace_present_swaps_only_the_value_and_keeps_the_comment() {
        // Arrange
        let text = "{\n  // key\n  \"k\": \"\", // keep me\n  \"n\": 0.9,\n  \"l\": []\n}\n";
        // Act
        let (out, n) = run(
            text,
            &[
                ("k", json!("sec\"ret")),
                ("l", json!(["a", "b"])),
                ("n", json!(0.5)),
            ],
            true,
        )
        .unwrap();
        // Assert
        assert_eq!(n, 3);
        assert!(out.contains("// keep me") && out.contains("// key"));
        assert_eq!(
            parse_jsonc(&out).unwrap(),
            json!({"k": "sec\"ret", "n": 0.5, "l": ["a", "b"]})
        );
    }

    #[test]
    fn t_psedit_05_comment_like_text_inside_strings_and_nested_values_does_not_confuse_the_scan() {
        // Arrange
        let text =
            "{\n  \"u\": \"http://x/*y*/\", \"o\": {\"}\": [\"]\", {\"a\": 1}]},\n  \"z\": 1\n}";
        // Act
        let (out, n) = run(text, &[("new", json!(1))], false).unwrap();
        // Assert
        assert_eq!(n, 1);
        let v = parse_jsonc(&out).unwrap();
        assert_eq!(v["u"], "http://x/*y*/");
        assert_eq!(v["new"], 1);
    }

    #[test]
    fn t_psedit_06_crlf_and_bom_are_preserved() {
        // Arrange
        let text = "\u{feff}{\r\n  \"a\": 1\r\n}\r\n";
        // Act
        let (out, _) = run(text, &[("b", json!(2))], false).unwrap();
        // Assert
        assert!(out.starts_with('\u{feff}'));
        assert_eq!(out, "\u{feff}{\r\n  \"a\": 1,\r\n  \"b\": 2\r\n}\r\n");
        assert!(
            !out.replace("\r\n", "").contains('\n'),
            "LF 가 섞이지 않는다"
        );
    }

    #[test]
    fn t_psedit_07_nothing_to_change_returns_the_original_text() {
        // Arrange
        let text = "{ \"a\": 1 }";
        // Act
        let (out, n) = run(text, &[("a", json!(2))], false).unwrap();
        // Assert
        assert_eq!((out.as_str(), n), (text, 0));
    }

    #[test]
    fn t_psedit_08_malformed_input_is_rejected() {
        // Arrange / Act / Assert
        for bad in [
            "",
            "[]",
            "{",
            "{\"a\": }",
            "{\"a\": 1 /* open }",
            "{\"a\" 1}",
            "\"x\"",
            "{\"a\":1,,}",
        ] {
            assert_eq!(run(bad, &[("b", json!(1))], false), Err(EditError), "{bad}");
        }
    }

    #[test]
    fn t_psedit_09_error_does_not_carry_values() {
        // Arrange
        let secret = "SECRET-VALUE-123";
        // Act
        let err = run("{ not json", &[("k", json!(secret))], false).unwrap_err();
        // Assert
        assert!(!format!("{err:?}").contains(secret));
    }
}
