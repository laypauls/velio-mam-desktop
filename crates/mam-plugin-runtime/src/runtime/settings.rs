//! 플러그인 설정 파일 상태·생성 — 상태 IPC(`plugin_settings_status`)와 [설정 열기](`plugin_open_settings`)의 도메인 계층.
//!
//! 파일 IO 는 게이트웨이의 `PluginSettingsStore` 가 한다(사슬·재분석 지점 검사 포함). 이 모듈은 레지스트리 항목 확인과
//! "마지막 실행 이후 변경"(`plugin_settings_applied` 와 현재 유효 설정 해시 비교)만 더한다. 값은 어디에도 싣지 않는다(키 이름·상태뿐).

use std::collections::BTreeMap;
use std::path::PathBuf;

use mam_db::PoolError;
use mam_db::plugin_settings::{SETTINGS_APPLIED, get};
use mam_plugin_gateway::{FileIssue, SecretState, SettingsFileError};

use super::PluginRuntime;

#[derive(Debug, thiserror::Error)]
pub enum SettingsCmdError {
    /// 레지스트리에 항목이 없다
    #[error("plugin not installed")]
    NotInstalled,
    #[error("plugin settings are not declared")]
    NotDeclared,
    /// 폴더 사슬·파일이 재분석 지점이거나 일반 파일이 아님
    #[error("settings file location is not safe")]
    Unsafe,
    #[error("settings file I/O error: {0}")]
    Io(std::io::Error),
    #[error(transparent)]
    Db(#[from] PoolError),
}

/// 상태 IPC 의 도메인 형 (`src-tauri` 가 camelCase DTO 로 바꾼다)
#[derive(Debug, Clone, PartialEq)]
pub struct SettingsStatus {
    /// manifest 가 `settings` 를 선언했는가 (Broken 이면 `false`)
    pub declared: bool,
    /// 선언했을 때만 — 사용자 파일 절대 경로
    pub path: Option<PathBuf>,
    pub exists: bool,
    pub error: Option<FileIssue>,
    pub unknown_keys: Vec<String>,
    pub invalid_keys: Vec<String>,
    /// 비밀 항목 이름 -> 값 존재 여부 (값은 없다)
    pub secrets: BTreeMap<String, SecretState>,
    /// 파일 수정 시각(UNIX epoch ms)
    pub modified_at: Option<i64>,
    /// 선언했고 `현재 해시 != 적용 해시(없으면 기본값 해시)`
    pub changed_since_last_run: bool,
}

impl SettingsStatus {
    fn undeclared() -> Self {
        Self {
            declared: false,
            path: None,
            exists: false,
            error: None,
            unknown_keys: Vec::new(),
            invalid_keys: Vec::new(),
            secrets: BTreeMap::new(),
            modified_at: None,
            changed_since_last_run: false,
        }
    }
}

impl PluginRuntime {
    /// 항목이 없으면 `NotInstalled`. Broken(패키지 없음)·미선언 → `declared = false`.
    /// 선언했으면 파일을 항상 stat 한 보고 + DB `plugin_settings_applied` 1회 읽기
    pub fn settings_status(&self, id: &str) -> Result<SettingsStatus, SettingsCmdError> {
        let entry = self.entry(id).ok_or(SettingsCmdError::NotInstalled)?;
        if entry.pkg.is_none() {
            return Ok(SettingsStatus::undeclared());
        }
        let Some(report) = self.gateway.settings().report(id) else {
            return Ok(SettingsStatus::undeclared());
        };
        let key = id.to_owned();
        let applied = self.db_read(move |c| Ok(get(c, SETTINGS_APPLIED, &key)?))?;
        let baseline = applied.as_deref().unwrap_or(&report.defaults_hash);
        Ok(SettingsStatus {
            declared: true,
            changed_since_last_run: report.public_hash != baseline,
            path: Some(report.path),
            exists: report.exists,
            error: report.issue,
            unknown_keys: report.unknown_keys,
            invalid_keys: report.invalid_keys,
            secrets: report.secrets,
            modified_at: report.modified_at,
        })
    }

    /// 항목 없음 -> `NotInstalled`, 미선언 -> `NotDeclared`, 사슬이 안전하지 않음 -> `Unsafe`.
    /// 성공 = 사용자 파일 경로 (없으면 템플릿 원문으로 만든다 — 있으면 그대로)
    pub fn ensure_settings_file(&self, id: &str) -> Result<PathBuf, SettingsCmdError> {
        if self.entry(id).is_none() {
            return Err(SettingsCmdError::NotInstalled);
        }
        self.gateway
            .settings()
            .ensure_file(id)
            .map_err(|e| match e {
                SettingsFileError::NotDeclared => SettingsCmdError::NotDeclared,
                SettingsFileError::Unsafe => SettingsCmdError::Unsafe,
                SettingsFileError::Io(e) => SettingsCmdError::Io(e),
            })
    }
}
