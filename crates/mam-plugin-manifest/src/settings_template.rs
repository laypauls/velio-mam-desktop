//! 플러그인 설정 템플릿(패키지 안 JSONC 파일) 검증 — 순수.
//!
//! 오류 Display 는 입력 값·키 이름을 인용하지 않는다(비밀 유출 방지). 키는 필드로만 보존한다.

use std::collections::BTreeSet;

use serde_json::{Map, Value};
use thiserror::Error;

use crate::error::trunc;
use crate::ids::{SettingKey, setting_key_ok};
use crate::jsonc::parse_jsonc;
use crate::limits::{MAX_SETTINGS_BYTES, MAX_SETTINGS_KEYS};

#[derive(Debug, Clone, PartialEq)]
pub struct SettingsTemplate {
    defaults: Map<String, Value>,
    secrets: BTreeSet<String>,
    source: String,
}

#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum SettingsTemplateError {
    #[error("settings template file is missing")]
    Missing,
    #[error("settings template is too large: {len} bytes (max {max})")]
    TooLarge { len: usize, max: usize },
    #[error("settings template is not valid UTF-8")]
    NotUtf8,
    #[error("settings template is not valid JSONC at line {line}, column {column}")]
    Json { line: usize, column: usize },
    #[error("settings template root must be a JSON object")]
    NotObject,
    #[error("settings template has too many keys (max {max})")]
    TooManyKeys { max: usize },
    #[error("settings template has an invalid key")]
    InvalidKey { key: String },
    #[error("a secret key is not in the settings template")]
    SecretNotInTemplate { key: String },
    #[error("a secret key's template value is not a string")]
    SecretNotString { key: String },
    #[error("a secret key's template default must be an empty string")]
    SecretDefaultNotEmpty { key: String },
}

impl SettingsTemplate {
    /// `text` = 패키지 파일 원문. 검사 순서: 크기 → (UTF-8 은 호출자) → BOM → JSONC → 최상위 객체 → 키 → secrets.
    pub fn parse(text: &str, secrets: &[SettingKey]) -> Result<Self, SettingsTemplateError> {
        if text.len() > MAX_SETTINGS_BYTES {
            return Err(SettingsTemplateError::TooLarge {
                len: text.len(),
                max: MAX_SETTINGS_BYTES,
            });
        }
        let body = text.strip_prefix('\u{feff}').unwrap_or(text);
        let value = parse_jsonc(body).map_err(|e| SettingsTemplateError::Json {
            line: e.line,
            column: e.column,
        })?;
        let Value::Object(defaults) = value else {
            return Err(SettingsTemplateError::NotObject);
        };
        if defaults.len() > MAX_SETTINGS_KEYS {
            return Err(SettingsTemplateError::TooManyKeys {
                max: MAX_SETTINGS_KEYS,
            });
        }
        if let Some(bad) = defaults.keys().find(|k| !setting_key_ok(k)) {
            return Err(SettingsTemplateError::InvalidKey { key: trunc(bad) });
        }
        for k in secrets {
            match defaults.get(k.as_str()) {
                None => {
                    return Err(SettingsTemplateError::SecretNotInTemplate {
                        key: k.as_str().to_owned(),
                    });
                }
                Some(Value::String(s)) if s.is_empty() => {}
                Some(Value::String(_)) => {
                    return Err(SettingsTemplateError::SecretDefaultNotEmpty {
                        key: k.as_str().to_owned(),
                    });
                }
                Some(_) => {
                    return Err(SettingsTemplateError::SecretNotString {
                        key: k.as_str().to_owned(),
                    });
                }
            }
        }
        Ok(Self {
            defaults,
            secrets: secrets.iter().map(|k| k.as_str().to_owned()).collect(),
            source: text.to_owned(),
        })
    }

    pub fn defaults(&self) -> &Map<String, Value> {
        &self.defaults
    }

    pub fn secrets(&self) -> &BTreeSet<String> {
        &self.secrets
    }

    /// 주석이 든 원문 — 사용자 파일을 처음 만들 때 그대로 쓴다.
    pub fn source(&self) -> &str {
        &self.source
    }
}
