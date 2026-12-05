//! 플러그인 설정 파일 IPC DTO — 프론트 `PluginSettingsStatus`·`PluginSettingsOpenResult`(`ipc-contract-plugin.ts`)와 같은 모양.
//! 값은 싣지 않는다: 키 이름·상태·파서 위치(줄·열)뿐이다(파서 메시지·설정 값·비밀은 구조적으로 없다).

use std::collections::BTreeMap;

use mam_plugin_runtime::{FileIssue, FileIssueKind, SecretState, SettingsStatus};
use serde::Serialize;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum IssueKindDto {
    Syntax,
    TooLarge,
    NotObject,
    NotUtf8,
    Unreadable,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SecretStateDto {
    Set,
    Empty,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PluginSettingsIssue {
    pub kind: IssueKindDto,
    pub line: Option<u32>,
    pub column: Option<u32>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PluginSettingsStatus {
    pub declared: bool,
    pub path: Option<String>,
    pub exists: bool,
    pub error: Option<PluginSettingsIssue>,
    pub unknown_keys: Vec<String>,
    pub invalid_keys: Vec<String>,
    pub secrets: BTreeMap<String, SecretStateDto>,
    pub modified_at: Option<i64>,
    pub changed_since_last_run: bool,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum OpenAction {
    Opened,
    Revealed,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PluginSettingsOpenResult {
    pub action: OpenAction,
    pub path: String,
}

fn issue(i: FileIssue) -> PluginSettingsIssue {
    let pos = |n: Option<usize>| n.map(|v| u32::try_from(v).unwrap_or(u32::MAX));
    PluginSettingsIssue {
        kind: match i.kind {
            FileIssueKind::Syntax => IssueKindDto::Syntax,
            FileIssueKind::TooLarge => IssueKindDto::TooLarge,
            FileIssueKind::NotObject => IssueKindDto::NotObject,
            FileIssueKind::NotUtf8 => IssueKindDto::NotUtf8,
            FileIssueKind::Unreadable => IssueKindDto::Unreadable,
        },
        line: pos(i.line),
        column: pos(i.column),
    }
}

impl From<SettingsStatus> for PluginSettingsStatus {
    fn from(s: SettingsStatus) -> Self {
        Self {
            declared: s.declared,
            path: s.path.map(|p| p.to_string_lossy().into_owned()),
            exists: s.exists,
            error: s.error.map(issue),
            unknown_keys: s.unknown_keys,
            invalid_keys: s.invalid_keys,
            secrets: s
                .secrets
                .into_iter()
                .map(|(k, v)| {
                    let state = match v {
                        SecretState::Set => SecretStateDto::Set,
                        SecretState::Empty => SecretStateDto::Empty,
                    };
                    (k, state)
                })
                .collect(),
            modified_at: s.modified_at,
            changed_since_last_run: s.changed_since_last_run,
        }
    }
}
