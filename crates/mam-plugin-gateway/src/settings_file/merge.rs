//! 템플릿 기본값 + 사용자 파일 병합 — 순수 함수. 병합 단위는 **최상위 키**. 오류가 있으면 기본값 그대로 두고 이슈만 기록한다.
//! `Debug` 는 값을 찍지 않는다(키 개수만).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use mam_plugin_manifest::{SettingsTemplate, clean_text, parse_jsonc};
use serde_json::{Map, Value};
use zeroize::Zeroize;

use super::hash::public_hash;
use super::order::{ORDER_KEY, parse_order, sanitize_default};

/// 알 수 없는 키 목록 상한과 키 1개당 표시 글자 수
pub(crate) const MAX_UNKNOWN_KEYS: usize = 20;
pub(crate) const MAX_KEY_CHARS: usize = 64;

pub(crate) enum FileRead {
    Missing,
    TooLarge,
    Unreadable,
    Bytes(Vec<u8>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileIssueKind {
    Syntax,
    TooLarge,
    NotObject,
    NotUtf8,
    Unreadable,
}

/// 사용자 파일 문제 — 종류와 위치(줄·열)뿐이다. 파서 메시지·값은 담지 않는다
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileIssue {
    pub kind: FileIssueKind,
    pub line: Option<usize>,
    pub column: Option<usize>,
}

impl FileIssue {
    fn of(kind: FileIssueKind) -> Self {
        Self {
            kind,
            line: None,
            column: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretState {
    Set,
    Empty,
}

pub(crate) struct Effective {
    /// 비밀 포함 — 호스트 전용
    pub values: Map<String, Value>,
    /// 객체, 비밀 키 제거 — `settings.get` 이 돌려주는 값
    pub public: Arc<Value>,
    pub public_hash: String,
    pub issue: Option<FileIssue>,
    pub unknown_keys: Vec<String>,
    pub invalid_keys: Vec<String>,
    pub secrets: BTreeMap<String, SecretState>,
}

impl std::fmt::Debug for Effective {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Effective")
            .field("keys", &self.values.len())
            .field("secrets", &self.secrets.len())
            .field("issue", &self.issue)
            .field("unknown_keys", &self.unknown_keys.len())
            .field("invalid_keys", &self.invalid_keys.len())
            .finish()
    }
}

impl Drop for Effective {
    /// 비밀 문자열 메모리를 지운다 (공개 사본에는 비밀이 없다)
    fn drop(&mut self) {
        for k in self.secrets.keys() {
            if let Some(Value::String(s)) = self.values.get_mut(k) {
                s.zeroize();
            }
        }
    }
}

fn kind_of(v: &Value) -> u8 {
    match v {
        Value::Null => 0,
        Value::Bool(_) => 1,
        Value::Number(_) => 2,
        Value::String(_) => 3,
        Value::Array(_) => 4,
        Value::Object(_) => 5,
    }
}

fn parse_user(file: FileRead) -> Result<Map<String, Value>, FileIssue> {
    let bytes = match file {
        FileRead::Missing => return Ok(Map::new()),
        FileRead::TooLarge => return Err(FileIssue::of(FileIssueKind::TooLarge)),
        FileRead::Unreadable => return Err(FileIssue::of(FileIssueKind::Unreadable)),
        FileRead::Bytes(b) => b,
    };
    let text = String::from_utf8(bytes).map_err(|_| FileIssue::of(FileIssueKind::NotUtf8))?;
    let value = parse_jsonc(&text).map_err(|e| FileIssue {
        kind: FileIssueKind::Syntax,
        line: Some(e.line),
        column: Some(e.column),
    })?;
    match value {
        Value::Object(m) => Ok(m),
        _ => Err(FileIssue::of(FileIssueKind::NotObject)),
    }
}

/// 비밀로 다루는 키 전체 — 현재 템플릿의 `secrets` 와 호스트가 기록한 "한 번이라도 선언된 키"(`secret_keys`)의 합집합
pub(crate) fn all_secrets(t: &SettingsTemplate, recorded: &BTreeSet<String>) -> BTreeSet<String> {
    t.secrets().union(recorded).cloned().collect()
}

/// 병합 규칙 (명세 §2.3): 기본값 시작 → 오류면 기본값 유지 → 키마다 알 수 없음/형식 불일치/덮어쓰기 → 비밀 상태.
/// `recorded` = 과거 패키지가 비밀로 선언했던 키(기록 파일) — 현재 `secrets` 에서 빠졌어도 공개 값·해시에서 제외하고 상태로만 보고한다
pub(crate) fn evaluate(
    t: &SettingsTemplate,
    recorded: &BTreeSet<String>,
    file: FileRead,
) -> Effective {
    let secret_keys = all_secrets(t, recorded);
    let mut values = t.defaults().clone();
    sanitize_default(&mut values);
    let (mut issue, mut unknown, mut invalid) = (None, Vec::new(), Vec::new());
    match parse_user(file) {
        Err(i) => issue = Some(i),
        Ok(user) => {
            for (k, v) in user {
                // 호스트 예약 키 — 템플릿에 없어도 받는다(unknown 아님). 무효면 기본값 유지
                if k == ORDER_KEY {
                    if parse_order(&v).is_some() {
                        values.insert(k, v);
                    } else {
                        invalid.push(k);
                    }
                    continue;
                }
                match t.defaults().get(&k) {
                    None => unknown.push(k),
                    Some(def) if !matches!(def, Value::Null) && kind_of(def) != kind_of(&v) => {
                        invalid.push(k)
                    }
                    Some(_) => {
                        values.insert(k, v);
                    }
                }
            }
        }
    }
    unknown.sort();
    unknown.truncate(MAX_UNKNOWN_KEYS);
    let unknown_keys = unknown.iter().map(|k| shorten(k)).collect();
    invalid.sort();
    let secrets = secret_keys
        .iter()
        .filter(|k| t.defaults().contains_key(k.as_str()))
        .map(|k| {
            let set = matches!(values.get(k), Some(Value::String(s)) if !s.trim().is_empty());
            (
                k.clone(),
                if set {
                    SecretState::Set
                } else {
                    SecretState::Empty
                },
            )
        })
        .collect();
    let public: Map<String, Value> = values
        .iter()
        .filter(|(k, _)| !secret_keys.contains(k.as_str()) && k.as_str() != ORDER_KEY)
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    Effective {
        public_hash: public_hash(&values, &secret_keys),
        values,
        public: Arc::new(Value::Object(public)),
        issue,
        unknown_keys,
        invalid_keys: invalid,
        secrets,
    }
}

fn shorten(k: &str) -> String {
    clean_text(k).chars().take(MAX_KEY_CHARS).collect()
}

/// 템플릿 기본값만 (비밀 제외) 해시 — `defaults_hash`
pub(crate) fn defaults_hash(t: &SettingsTemplate, recorded: &BTreeSet<String>) -> String {
    public_hash(t.defaults(), &all_secrets(t, recorded))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mam_plugin_manifest::SettingKey;

    const TEMPLATE: &str = r#"{
        // comment
        "minScore": 0.5,
        "names": ["a"],
        "label": "x",
        "anything": null,
        "apiKey": "",
    }"#;

    fn template() -> SettingsTemplate {
        let key = SettingKey::parse("apiKey", "secrets[0]").unwrap();
        SettingsTemplate::parse(TEMPLATE, &[key]).unwrap()
    }

    fn none() -> BTreeSet<String> {
        BTreeSet::new()
    }

    fn bytes(s: &str) -> FileRead {
        FileRead::Bytes(s.as_bytes().to_vec())
    }

    // 분류: Happy / Boundary(20개 상한·64자) / Validation(형식 불일치) / External(파일 오류) / Business rule(비밀)

    #[test]
    fn t_psettings_10_missing_file_yields_defaults_without_issue() {
        let t = template();
        let e = evaluate(&t, &none(), FileRead::Missing);
        assert!(e.issue.is_none() && e.unknown_keys.is_empty() && e.invalid_keys.is_empty());
        assert_eq!(e.public_hash, defaults_hash(&t, &none()));
        assert_eq!(e.values.get("minScore"), Some(&serde_json::json!(0.5)));
        assert!(e.public.get("apiKey").is_none());
        assert_eq!(e.secrets["apiKey"], SecretState::Empty);
    }

    #[test]
    fn t_psettings_11_overrides_unknown_and_invalid_keys() {
        let t = template();
        let e = evaluate(
            &t,
            &none(),
            bytes(
                r#"{"minScore": 0.9, "label": 5, "anything": {"deep": [1]}, "typo": 1, "names": ["b", "c"]}"#,
            ),
        );
        assert_eq!(e.values["minScore"], serde_json::json!(0.9));
        assert_eq!(
            e.values["label"],
            serde_json::json!("x"),
            "wrong kind keeps the default"
        );
        assert_eq!(e.invalid_keys, vec!["label"]);
        assert_eq!(
            e.values["anything"],
            serde_json::json!({"deep": [1]}),
            "null default accepts anything"
        );
        assert_eq!(e.values["names"], serde_json::json!(["b", "c"]));
        assert_eq!(e.unknown_keys, vec!["typo"]);
        assert!(!e.values.contains_key("typo"));
        assert_ne!(e.public_hash, defaults_hash(&t, &none()));
    }

    #[test]
    fn t_psettings_11_unknown_keys_are_sorted_capped_and_truncated() {
        let t = template();
        let mut body = String::from("{");
        for i in (0..30).rev() {
            body.push_str(&format!("\"u{i:02}\": 1,"));
        }
        body.push_str(&format!("\"a{}\": 1", "z".repeat(100)));
        body.push('}');
        let e = evaluate(&t, &none(), bytes(&body));
        assert_eq!(e.unknown_keys.len(), MAX_UNKNOWN_KEYS);
        assert_eq!(
            e.unknown_keys[0].chars().count(),
            MAX_KEY_CHARS,
            "sorted first, truncated"
        );
        assert!(e.unknown_keys[0].starts_with('a'));
        assert_eq!(e.unknown_keys[1], "u00");
    }

    #[test]
    fn t_psettings_12_file_errors_fall_back_to_defaults_with_an_issue() {
        let t = template();
        let cases = [
            (bytes("{\n\"a\": }"), FileIssueKind::Syntax),
            (FileRead::TooLarge, FileIssueKind::TooLarge),
            (
                FileRead::Bytes(vec![0xff, 0xfe, 0x7b]),
                FileIssueKind::NotUtf8,
            ),
            (bytes("[1, 2]"), FileIssueKind::NotObject),
            (FileRead::Unreadable, FileIssueKind::Unreadable),
        ];
        for (file, kind) in cases {
            let e = evaluate(&t, &none(), file);
            assert_eq!(e.issue.map(|i| i.kind), Some(kind));
            assert_eq!(e.public_hash, defaults_hash(&t, &none()), "{kind:?}");
        }
        let e = evaluate(&t, &none(), bytes("{\n\n\"a\": }"));
        assert_eq!(e.issue.and_then(|i| i.line), Some(3));
    }

    #[test]
    fn t_psettings_12_bom_and_comments_are_accepted() {
        let t = template();
        let e = evaluate(
            &t,
            &none(),
            bytes("\u{feff}{ /* c */ \"minScore\": 2, // t\n}"),
        );
        assert!(e.issue.is_none());
        assert_eq!(e.values["minScore"], serde_json::json!(2));
    }

    #[test]
    fn t_psettings_13_secret_state_and_debug_do_not_leak_values() {
        let t = template();
        let e = evaluate(
            &t,
            &none(),
            bytes(r#"{"apiKey": "  SECRET-VALUE-123 ", "typo": 1}"#),
        );
        assert_eq!(e.secrets["apiKey"], SecretState::Set);
        assert!(e.public.get("apiKey").is_none());
        assert!(!e.public.to_string().contains("SECRET-VALUE-123"));
        assert!(!format!("{e:?}").contains("SECRET-VALUE-123"));
        // 공백뿐인 값은 비어 있는 것
        let e = evaluate(&t, &none(), bytes(r#"{"apiKey": "   "}"#));
        assert_eq!(e.secrets["apiKey"], SecretState::Empty);
        // 비밀 값이 바뀌어도 공개 해시는 같다
        let a = evaluate(&t, &none(), bytes(r#"{"apiKey": "one"}"#));
        let b = evaluate(&t, &none(), bytes(r#"{"apiKey": "two"}"#));
        assert_eq!(a.public_hash, b.public_hash);
        // 형식 불일치(숫자)면 기본 ""
        let e = evaluate(&t, &none(), bytes(r#"{"apiKey": 12345}"#));
        assert_eq!(e.invalid_keys, vec!["apiKey"]);
        assert_eq!(e.secrets["apiKey"], SecretState::Empty);
    }

    #[test]
    fn t_psecret_02_recorded_keys_are_secret_even_when_the_template_no_longer_declares_them() {
        // Arrange: `label` 은 과거 패키지가 비밀로 선언했던 키 (현재 템플릿의 secrets 에는 없다)
        let t = template();
        let recorded: BTreeSet<String> = ["label".to_owned()].into();

        // Act
        let e = evaluate(
            &t,
            &recorded,
            bytes(r#"{"label": "OLD-SECRET", "minScore": 0.9}"#),
        );

        // Assert: 공개 값·Debug·해시에서 빠지고 상태로만 보고된다
        assert!(e.public.get("label").is_none());
        assert!(!e.public.to_string().contains("OLD-SECRET"));
        assert_eq!(e.secrets["label"], SecretState::Set);
        assert_eq!(e.secrets["apiKey"], SecretState::Empty);
        let other = evaluate(
            &t,
            &recorded,
            bytes(r#"{"label": "different", "minScore": 0.9}"#),
        );
        assert_eq!(
            e.public_hash, other.public_hash,
            "recorded secret is excluded from the hash"
        );
        let plain = evaluate(
            &t,
            &none(),
            bytes(r#"{"label": "different", "minScore": 0.9}"#),
        );
        assert_ne!(
            plain.public_hash, other.public_hash,
            "without the record the value would count"
        );
        // 템플릿에 없는 기록 키는 보고 대상이 아니다
        let ghost: BTreeSet<String> = ["gone".to_owned()].into();
        assert!(
            !evaluate(&t, &ghost, FileRead::Missing)
                .secrets
                .contains_key("gone")
        );
    }
}
