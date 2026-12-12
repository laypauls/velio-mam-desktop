//! `get_settings_defaults` — 설정 화면의 "변경됨" 표시용 기본값(읽기 전용, DB 접근 없음).
//! 값은 각 `Default` 구현·상수에서 가져오며 리터럴을 중복하지 않는다. Rust <-> TS 계약: `SettingsDefaults`.

use mam_core::faces::GROUP_THRESHOLD_DEFAULT;
use mam_db::Settings;
use serde::Serialize;
use serde_json::Value;

use crate::ai::AiSettings;
use crate::error::CommandError;

/// 외부 AI 설정 중 기본값 비교가 필요한 항목만(동의·키 등 비밀·상태는 싣지 않는다).
#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AiSettingsDefaults {
    pub schedule: Value,
    pub transfer: Value,
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SettingsDefaults {
    pub app: Settings,
    pub ai: AiSettingsDefaults,
    pub faces_group_threshold: f64,
}

pub fn settings_defaults() -> Result<SettingsDefaults, CommandError> {
    let ai = AiSettings::default();
    let to_value = |v: Result<Value, serde_json::Error>| {
        v.map_err(|e| {
            tracing::error!(%e, "settings defaults serialize failed");
            CommandError::internal()
        })
    };
    Ok(SettingsDefaults {
        app: Settings::default(),
        ai: AiSettingsDefaults {
            schedule: to_value(serde_json::to_value(ai.schedule))?,
            transfer: to_value(serde_json::to_value(ai.transfer))?,
        },
        faces_group_threshold: GROUP_THRESHOLD_DEFAULT,
    })
}

#[tauri::command]
pub async fn get_settings_defaults() -> Result<SettingsDefaults, CommandError> {
    settings_defaults()
}

#[cfg(test)]
mod tests {
    // Categories: Happy (01 형태·값, 02 신규 DB get_settings 와 일치) / Boundary (03 비밀·경로 비노출)
    use std::cell::Cell;
    use std::sync::Arc;

    use mam_core::storage::DataPaths;
    use mam_db::{Clock, DbPool};

    use super::*;
    use crate::storage_commands::Storage;

    struct TestClock(Cell<i64>);

    impl Clock for TestClock {
        fn now_ms(&self) -> i64 {
            let v = self.0.get();
            self.0.set(v + 1);
            v
        }
    }

    fn json() -> Value {
        serde_json::to_value(settings_defaults().unwrap()).unwrap()
    }

    #[test]
    fn t_ipc_defaults_01_shape_and_values_match_default_impls() {
        // Arrange
        let ai = AiSettings::default();

        // Act
        let v = json();

        // Assert
        let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["ai", "app", "facesGroupThreshold"]);
        assert_eq!(v["facesGroupThreshold"], 0.55);
        assert_eq!(v["app"], serde_json::to_value(Settings::default()).unwrap());
        let mut ai_keys: Vec<&str> = v["ai"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        ai_keys.sort_unstable();
        assert_eq!(ai_keys, ["schedule", "transfer"]);
        assert_eq!(
            v["ai"]["schedule"],
            serde_json::to_value(ai.schedule).unwrap()
        );
        assert_eq!(
            v["ai"]["transfer"],
            serde_json::to_value(ai.transfer).unwrap()
        );
        assert!(v["app"]["galleryPageSize"].is_number(), "camelCase keys");
        assert!(
            v["ai"]["schedule"]["startHour"].is_number(),
            "camelCase keys"
        );
    }

    #[test]
    fn t_ipc_defaults_02_fresh_db_get_settings_equals_defaults_for_advanced_fields() {
        // Arrange
        let dir = tempfile::TempDir::new().unwrap();
        let paths = DataPaths::new(dir.path().join("MAMData"));
        paths.ensure_layout().unwrap();
        let mut conn = mam_db::open(&paths.db()).unwrap();
        mam_db::migrate(&mut conn, &paths.backups(), &TestClock(Cell::new(1))).unwrap();
        drop(conn);
        let storage = Storage {
            pool: Arc::new(DbPool::open(&paths.db(), 2).unwrap()),
            paths,
            bootstrap_dir: dir.path().join("boot"),
            _lock: None,
        };

        // Act
        let fresh = serde_json::to_value(storage.get_settings().unwrap()).unwrap();
        let defaults = json();

        // Assert
        for key in [
            "galleryPageSize",
            "playerPlayingStepSec",
            "resumeMinDurationSec",
            "playRangeKeys",
            "maxConcurrentScans",
            "sceneDetectSensitivity",
            "similarMinSimilarity",
            "similarMaxResults",
        ] {
            assert!(!fresh[key].is_null(), "{key} missing in get_settings");
            assert_eq!(fresh[key], defaults["app"][key], "{key}");
        }
        assert_eq!(fresh["backup"]["keep"], defaults["app"]["backup"]["keep"]);
    }

    #[test]
    fn t_ipc_defaults_03_output_has_no_secret_or_consent_fields() {
        let text = json().to_string().to_lowercase();
        for banned in ["apikey", "token", "consent", "secret"] {
            assert!(!text.contains(banned), "{banned} leaked: {text}");
        }
    }
}
