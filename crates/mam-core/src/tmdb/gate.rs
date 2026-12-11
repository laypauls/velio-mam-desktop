//! 외부 전송 게이트 — 동의 캐시·키 원천·키 거부 표지 (명세 §5.7·§6.2). **게이트가 닫혀 있으면 TMDB 로 요청이 나가지 않는다.**
//!
//! 열림 조건: 설치됨 ∧ 활성 ∧ `meta.tmdb` 허용(`grants`) ∧ 동의 행 있음 ∧ 키 있음 ∧ 형식 맞음 ∧ 거부 표지 없음.
//! 동의는 메모리에 캐시한다(`load` 가 부팅 때 DB 에서 채우고 `set_consent` 가 갱신). 키 원천은 주입(`TmdbKeySource`) —
//! mam-core 는 게이트웨이 crate 를 의존하지 않는다.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};

use mam_db::DbPool;
use mam_db::plugin_settings::{self, META_CONSENT};

use super::auth::{ApiKey, Auth};

pub trait TmdbKeySource: Send + Sync {
    /// 플러그인의 TMDB 키 (비밀 저장소 → 값 복사, 없으면 `None`)
    fn key(&self, plugin_id: &str) -> Option<ApiKey>;
}

#[derive(Debug, Clone)]
pub enum GateState {
    Open(Auth),
    ConsentMissing,
    KeyMissing,
    KeyInvalidFormat,
    KeyRejected,
    PluginInactive,
}

/// 닫힘 이유 (`Open` 제외) — IPC 오류 매핑에 쓴다
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateBlock {
    ConsentMissing,
    KeyMissing,
    KeyInvalidFormat,
    KeyRejected,
    PluginInactive,
}

/// 키 상태 (`tmdb_status.key`)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyState {
    Set,
    Empty,
    InvalidFormat,
    Rejected,
}

impl GateState {
    pub fn is_open(&self) -> bool {
        matches!(self, Self::Open(_))
    }

    /// 닫힘 이유 (`Open` 이면 `Err(auth)`)
    pub fn into_block(self) -> Result<GateBlock, Auth> {
        match self {
            Self::Open(a) => Err(a),
            Self::ConsentMissing => Ok(GateBlock::ConsentMissing),
            Self::KeyMissing => Ok(GateBlock::KeyMissing),
            Self::KeyInvalidFormat => Ok(GateBlock::KeyInvalidFormat),
            Self::KeyRejected => Ok(GateBlock::KeyRejected),
            Self::PluginInactive => Ok(GateBlock::PluginInactive),
        }
    }
}

pub struct TmdbGate {
    /// 플러그인 → 동의 시각(ms). 항목이 없으면 동의 없음
    consent: RwLock<HashMap<String, i64>>,
    key_src: Arc<dyn TmdbKeySource>,
    /// 401 을 받은 키의 지문 — 키가 바뀌면 풀린다 (메모리에만)
    rejected: Mutex<HashMap<String, [u8; 16]>>,
}

/// `{"v":1,"source":"tmdb","at":<ms>}` → `at`
pub fn parse_consent(raw: &str) -> Option<i64> {
    let v: serde_json::Value = serde_json::from_str(raw).ok()?;
    (v.get("v")?.as_i64()? == 1 && v.get("source")?.as_str()? == "tmdb")
        .then(|| v.get("at")?.as_i64())
        .flatten()
}

pub fn consent_json(at_ms: i64) -> String {
    format!(r#"{{"v":1,"source":"tmdb","at":{at_ms}}}"#)
}

impl TmdbGate {
    pub fn new(key_src: Arc<dyn TmdbKeySource>) -> Self {
        Self {
            consent: RwLock::new(HashMap::new()),
            key_src,
            rejected: Mutex::new(HashMap::new()),
        }
    }

    /// 부팅 — 동의 행을 DB 에서 읽어 캐시를 채운다
    pub fn load(&self, pool: &DbPool) -> Result<usize, mam_db::PoolError> {
        let rows = pool.read(|c| Ok(plugin_settings::load_prefixed(c, META_CONSENT)?))?;
        let mut map = self.consent.write().unwrap_or_else(|p| p.into_inner());
        map.clear();
        for (id, raw) in rows {
            if let Some(at) = parse_consent(&raw) {
                map.insert(id, at);
            }
        }
        Ok(map.len())
    }

    /// 동의 캐시 갱신 (`None` = 철회)
    pub fn set_consent(&self, plugin_id: &str, at_ms: Option<i64>) {
        let mut map = self.consent.write().unwrap_or_else(|p| p.into_inner());
        match at_ms {
            Some(at) => {
                map.insert(plugin_id.to_owned(), at);
            }
            None => {
                map.remove(plugin_id);
            }
        }
    }

    pub fn has_consent(&self, plugin_id: &str) -> bool {
        self.consent
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .contains_key(plugin_id)
    }

    /// 동의 시각(ms) — 동의 없음이면 `None`
    pub fn consent_at(&self, plugin_id: &str) -> Option<i64> {
        self.consent
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .get(plugin_id)
            .copied()
    }

    /// 키 상태만 (동의·플러그인 상태와 무관) — 상태 표시용. 키 값은 이 함수를 벗어나지 않는다
    pub fn key_state(&self, plugin_id: &str) -> KeyState {
        let Some(key) = self.key_src.key(plugin_id) else {
            return KeyState::Empty;
        };
        let Ok(auth) = Auth::parse(key.expose()) else {
            return KeyState::InvalidFormat;
        };
        let rejected = self.rejected.lock().unwrap_or_else(|p| p.into_inner());
        if rejected.get(plugin_id) == Some(&auth.fingerprint()) {
            KeyState::Rejected
        } else {
            KeyState::Set
        }
    }

    /// 현재 상태. `grants` = 설치됨·활성·`meta.tmdb` 허용 판정(주입)
    pub fn state(&self, plugin_id: &str, grants: &dyn Fn(&str) -> bool) -> GateState {
        // 동의가 없으면 `meta.tmdb` 허용도 없으므로(동의가 허용을 추가한다) 동의 부족을 먼저 알린다 — 그렇지 않으면 동의 전 호출이 모두 "비활성"으로 보인다
        if !self.has_consent(plugin_id) {
            return GateState::ConsentMissing;
        }
        if !grants(plugin_id) {
            return GateState::PluginInactive;
        }
        let Some(key) = self.key_src.key(plugin_id) else {
            return GateState::KeyMissing;
        };
        let Ok(auth) = Auth::parse(key.expose()) else {
            return GateState::KeyInvalidFormat;
        };
        let rejected = self.rejected.lock().unwrap_or_else(|p| p.into_inner());
        if rejected.get(plugin_id) == Some(&auth.fingerprint()) {
            return GateState::KeyRejected;
        }
        GateState::Open(auth)
    }

    /// 401 — 이 키를 거부 표지로 기록한다 (키가 바뀌면 `state` 가 다시 연다)
    pub fn mark_rejected(&self, plugin_id: &str, auth: &Auth) {
        self.rejected
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(plugin_id.to_owned(), auth.fingerprint());
    }
}
