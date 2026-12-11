//! `main` 경로 — 순수 문자열 검사. canonicalize·링크 탈출·존재 확인은 설치기(P6) 몫.

use std::path::PathBuf;

use crate::error::{MainPathError, ManifestError};
use crate::ids::{is_reserved_name, string_newtype};
use crate::limits::{MAX_MAIN_COMPONENTS, MAX_MAIN_LEN};

string_newtype!(MainPath);
string_newtype!(SettingsPath);

impl MainPath {
    /// 검사 후 앞 `./` 1회를 제거한 정규형을 저장한다.
    pub fn parse(value: &str) -> Result<Self, MainPathError> {
        check_rel(
            value,
            |file| file.ends_with(".js") && file.len() > 3,
            MainPathError::NotJs,
        )
        .map(Self)
    }

    /// `/` 구분 정규형을 상대 `PathBuf` 로 바꾼다(앞 `./` 없음).
    pub fn to_relative_path(&self) -> PathBuf {
        self.0.split('/').collect()
    }
}

fn settings_file_ok(file: &str) -> bool {
    (file.ends_with(".json") && file.len() > 5) || (file.ends_with(".jsonc") && file.len() > 6)
}

impl SettingsPath {
    /// `MainPath` 와 같은 상대 경로 검사 + 마지막 구성요소가 `.json`/`.jsonc`. 앞 `./` 를 뗀 정규형을 저장한다.
    pub fn parse(value: &str) -> Result<Self, MainPathError> {
        check_rel(value, settings_file_ok, MainPathError::NotJson).map(Self)
    }

    /// `/` 구분 정규형을 상대 `PathBuf` 로 바꾼다(앞 `./` 없음).
    pub fn to_relative_path(&self) -> PathBuf {
        self.0.split('/').collect()
    }

    pub(crate) fn parse_manifest(value: &str) -> Result<Self, ManifestError> {
        Self::parse(value).map_err(|reason| ManifestError::InvalidSettingsPath {
            value: value.to_owned(),
            reason,
        })
    }
}

/// 상대 경로 문자열 검사 공통 본문. 통과하면 앞 `./` 1회를 제거한 정규형을 돌려준다.
/// `file_ok` 는 마지막 구성요소(파일 이름) 확장자 검사, 실패하면 `not_ok` 오류.
pub(crate) fn check_rel(
    value: &str,
    file_ok: fn(&str) -> bool,
    not_ok: MainPathError,
) -> Result<String, MainPathError> {
    if value.is_empty() {
        return Err(MainPathError::Empty);
    }
    if value.len() > MAX_MAIN_LEN {
        return Err(MainPathError::TooLong);
    }
    if value.contains('\\') {
        return Err(MainPathError::Backslash);
    }
    if value.contains(':') {
        return Err(MainPathError::Colon);
    }
    if value.starts_with('/') {
        return Err(MainPathError::Absolute);
    }
    let rest = value.strip_prefix("./").unwrap_or(value);
    if rest.is_empty() {
        return Err(MainPathError::Empty);
    }
    if rest
        .chars()
        .any(|c| c.is_control() || "<>\"|?*".contains(c))
    {
        return Err(MainPathError::IllegalChar);
    }
    let comps: Vec<&str> = rest.split('/').collect();
    if comps.len() > MAX_MAIN_COMPONENTS {
        return Err(MainPathError::TooManyComponents);
    }
    for c in &comps {
        match *c {
            "" => return Err(MainPathError::EmptyComponent),
            "." => return Err(MainPathError::DotComponent),
            ".." => return Err(MainPathError::ParentEscape),
            _ => {}
        }
        if c.ends_with('.') || c.ends_with(' ') {
            return Err(MainPathError::TrailingDotOrSpace);
        }
        let stem = c.split('.').next().unwrap_or(c);
        if is_reserved_name(stem) {
            return Err(MainPathError::ReservedName);
        }
    }
    let file = comps.last().copied().unwrap_or("");
    if !file_ok(file) {
        return Err(not_ok);
    }
    Ok(rest.to_owned())
}

impl TryFrom<&str> for MainPath {
    type Error = MainPathError;

    fn try_from(v: &str) -> Result<Self, Self::Error> {
        Self::parse(v)
    }
}

impl MainPath {
    pub(crate) fn parse_manifest(value: &str) -> Result<Self, ManifestError> {
        Self::parse(value).map_err(|reason| ManifestError::InvalidMain {
            value: value.to_owned(),
            reason,
        })
    }
}
