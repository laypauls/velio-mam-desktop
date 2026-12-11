//! JSONC(주석·끝 쉼표 허용 JSON) 파서 — 순수. 주석과 끝 쉼표만 공백으로 바꾼 뒤 `serde_json` 으로 파싱한다.
//!
//! 주석 문자는 문자마다 공백 1개로 바꾸고 줄바꿈은 유지하므로 오류 줄 번호가 원문과 같다.
//! 오류에는 위치·종류만 담는다 — `serde_json` 메시지는 입력 값을 인용할 수 있어 버린다(비밀 유출 방지).

use serde_json::Value;
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsoncErrorKind {
    UnterminatedComment,
    Syntax,
}

/// `line`·`column` 은 1 부터. Display 는 정적 문구와 위치만 쓴다.
#[derive(Debug, Clone, Copy, Error, PartialEq, Eq)]
#[error("{} at line {line}, column {column}", match .kind {
    JsoncErrorKind::UnterminatedComment => "unterminated block comment",
    JsoncErrorKind::Syntax => "invalid JSON",
})]
pub struct JsoncError {
    pub line: usize,
    pub column: usize,
    pub kind: JsoncErrorKind,
}

pub fn parse_jsonc(text: &str) -> Result<Value, JsoncError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let blanked = strip_comments(text)?;
    let cleaned = strip_trailing_commas(&blanked);
    serde_json::from_str(&cleaned).map_err(|e| JsoncError {
        line: e.line(),
        column: e.column(),
        kind: JsoncErrorKind::Syntax,
    })
}

fn blank(c: char) -> char {
    if c == '\n' || c == '\r' { c } else { ' ' }
}

/// 1차: 문자열 밖의 `//…`·`/*…*/` 를 공백으로.
fn strip_comments(text: &str) -> Result<Vec<char>, JsoncError> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::with_capacity(chars.len());
    let (mut line, mut col) = (1usize, 1usize);
    let mut i = 0;
    let mut in_str = false;
    let advance = |c: char, line: &mut usize, col: &mut usize| {
        if c == '\n' {
            *line += 1;
            *col = 1;
        } else {
            *col += 1;
        }
    };
    while i < chars.len() {
        let c = chars[i];
        if in_str {
            out.push(c);
            advance(c, &mut line, &mut col);
            i += 1;
            if c == '\\' {
                if let Some(&n) = chars.get(i) {
                    out.push(n);
                    advance(n, &mut line, &mut col);
                    i += 1;
                }
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        if c == '"' {
            in_str = true;
            out.push(c);
            advance(c, &mut line, &mut col);
            i += 1;
        } else if c == '/' && chars.get(i + 1) == Some(&'/') {
            while i < chars.len() && chars[i] != '\n' {
                out.push(blank(chars[i]));
                col += 1;
                i += 1;
            }
        } else if c == '/' && chars.get(i + 1) == Some(&'*') {
            let (start_line, start_col) = (line, col);
            let mut closed = false;
            // 여는 `/*` 를 먼저 소비한다 — `/*/` 는 닫는 표지가 아니다
            out.extend([' ', ' ']);
            col += 2;
            i += 2;
            while i < chars.len() {
                let d = chars[i];
                if d == '*' && chars.get(i + 1) == Some(&'/') {
                    out.extend([' ', ' ']);
                    col += 2;
                    i += 2;
                    closed = true;
                    break;
                }
                out.push(blank(d));
                advance(d, &mut line, &mut col);
                i += 1;
            }
            if !closed {
                return Err(JsoncError {
                    line: start_line,
                    column: start_col,
                    kind: JsoncErrorKind::UnterminatedComment,
                });
            }
        } else {
            out.push(c);
            advance(c, &mut line, &mut col);
            i += 1;
        }
    }
    Ok(out)
}

/// 2차: 문자열 밖의 `,` 뒤에 공백만 있고 `}`·`]` 가 오면 그 `,` 를 공백으로.
fn strip_trailing_commas(chars: &[char]) -> String {
    let mut out: Vec<char> = chars.to_vec();
    let mut in_str = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if in_str {
            if c == '\\' {
                i += 1;
            } else if c == '"' {
                in_str = false;
            }
        } else if c == '"' {
            in_str = true;
        } else if c == ',' {
            let mut j = i + 1;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if matches!(chars.get(j), Some('}') | Some(']')) {
                out[i] = ' ';
            }
        }
        i += 1;
    }
    out.into_iter().collect()
}

// 분류: Happy / Boundary / Validation
#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn t_psettings_04a_comments_and_trailing_commas() {
        // Arrange
        let text = "// head\n{\n  /* block\n  spans */ \"a\": 1, // tail\n  \"b\": [1, 2,],\n}\n";

        // Act
        let v = parse_jsonc(text).expect("jsonc");

        // Assert
        assert_eq!(v, json!({"a": 1, "b": [1, 2]}));
    }

    #[test]
    fn t_psettings_04b_comment_markers_inside_strings_and_escapes() {
        // Arrange
        let text = r#"{"u": "http://x/*y*/", "q": "a\"//b", "bs": "c\\", "n": 1} // end"#;

        // Act
        let v = parse_jsonc(text).expect("jsonc");

        // Assert
        assert_eq!(v["u"], "http://x/*y*/");
        assert_eq!(v["q"], "a\"//b");
        assert_eq!(v["bs"], "c\\");
        assert_eq!(v["n"], 1);
    }

    #[test]
    fn t_psettings_04c_line_numbers_survive_comments() {
        // Arrange: 오류는 4번째 줄(블록 주석 2줄 뒤)에 있다
        let text = "{\n/* a\nb */\n\"k\": ;\n}";

        // Act
        let e = parse_jsonc(text).expect_err("syntax");

        // Assert
        assert_eq!(e.kind, JsoncErrorKind::Syntax);
        assert_eq!(e.line, 4);
    }

    #[test]
    fn t_psettings_04d_unterminated_block_comment_reports_start() {
        // Arrange
        let text = "{\n  \"a\": 1, /* never closed\n}";

        // Act
        let e = parse_jsonc(text).expect_err("unterminated");

        // Assert
        assert_eq!(e.kind, JsoncErrorKind::UnterminatedComment);
        assert_eq!((e.line, e.column), (2, 11));
    }

    #[test]
    fn t_psettings_04e_slash_star_slash_does_not_close_and_bom_is_stripped() {
        // Arrange: `/*/` 는 열기만 하고, 뒤의 `*/` 가 닫는다
        let text = "\u{feff}{\"a\": 1 /*/ still comment */}";

        // Act / Assert
        assert_eq!(parse_jsonc(text).expect("jsonc"), json!({"a": 1}));
        assert_eq!(
            parse_jsonc("{} /*/").expect_err("open").kind,
            JsoncErrorKind::UnterminatedComment
        );
    }

    #[test]
    fn t_psettings_05a_display_never_quotes_input() {
        // Arrange: 비밀 형태 값이 든 문법 오류 파일
        let text = "{\"apiKey\": sk-SECRET-123}";

        // Act
        let e = parse_jsonc(text).expect_err("syntax");

        // Assert
        let shown = format!("{e} / {e:?}");
        assert!(!shown.contains("SECRET"), "{shown}");
        assert!(!shown.contains("apiKey"), "{shown}");
    }

    #[test]
    fn t_psettings_04f_empty_input_is_syntax_error() {
        // Act / Assert
        assert_eq!(
            parse_jsonc("  // only comment").expect_err("empty").kind,
            JsoncErrorKind::Syntax
        );
    }
}
