//! 플러그인 설정 저장소 — 템플릿 레지스트리 + 사용자 파일 병합 캐시. `settings.get`·상태 IPC·(Phase B) 비밀 접근자가 함께 쓴다.
//!
//! 사용자 파일은 `plugin-data/<id>/settings.json` 한 곳(`PluginDataLayout`). 호스트는 이 파일을 **읽기만** 하고, 만드는 곳은
//! `ensure_file`(없을 때 템플릿 원문을 복사 — 자동 수정 없음)뿐이다. 읽기 전에 폴더 사슬·파일이 재분석 지점(정션·심볼릭)이 아닌지
//! 확인하고, 크기는 메타데이터로 먼저 확인한 뒤 `max+1` 바이트까지만 읽는다.
//!
//! 락: `slots`(RwLock)는 말단 — 파일 IO 중에는 쥐지 않는다. 슬롯별 캐시 Mutex 는 그 플러그인의 stat·읽기를 직렬화한다(호출 간 경쟁은 짧다).
//! 로그: 플러그인 id·이슈 종류·줄 번호만 남긴다. 값·키 목록·파일 원문은 어떤 레벨로도 남기지 않는다.

mod edit;
mod hash;
mod merge;
mod order;
mod secret;
mod secret_keys;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant, UNIX_EPOCH};

use mam_core::plugin_files::{PluginDataLayout, is_reparse_point, is_valid_plugin_id};
use mam_plugin_manifest::limits::MAX_SETTINGS_BYTES;
use mam_plugin_manifest::{PluginId, SettingsTemplate};
use serde_json::Value;

pub use merge::{FileIssue, FileIssueKind, SecretState};
pub use order::DEFAULT_ORDER;
pub use secret::{SecretError, SecretValue};

use merge::{Effective, FileRead, all_secrets, defaults_hash, evaluate};

/// `public` 이 같은 플러그인의 stat 을 반복하지 않는 간격
pub const STAT_INTERVAL: Duration = Duration::from_secs(1);
/// `revision` 길이 (hash 앞 16자)
const REVISION_LEN: usize = 16;

/// `settings.get` 이 돌려주는 값 — 비밀 키가 구조적으로 없다
#[derive(Debug, Clone)]
pub struct PublicSettings {
    pub values: Arc<Value>,
    pub revision: String,
}

/// 상태 IPC 용 보고 — 값은 담지 않는다(키 이름·상태만)
#[derive(Debug, Clone)]
pub struct SettingsReport {
    pub path: PathBuf,
    pub exists: bool,
    /// 파일 수정 시각(UNIX epoch ms)
    pub modified_at: Option<i64>,
    pub issue: Option<FileIssue>,
    pub unknown_keys: Vec<String>,
    pub invalid_keys: Vec<String>,
    pub secrets: BTreeMap<String, SecretState>,
    pub public_hash: String,
    pub defaults_hash: String,
}

#[derive(Debug, thiserror::Error)]
pub enum SettingsFileError {
    #[error("plugin settings are not declared")]
    NotDeclared,
    #[error("settings file location is not safe")]
    Unsafe,
    #[error("settings file I/O error: {0}")]
    Io(#[from] io::Error),
}

/// 파일 상태 서명 — 같으면 다시 읽지 않는다
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sig {
    Missing,
    /// 사슬·파일이 재분석 지점이거나 일반 파일이 아님 (읽지 않는다)
    Unsafe,
    File {
        len: u64,
        mtime_ns: i128,
    },
}

#[derive(Debug, Clone, Copy)]
struct Observed {
    sig: Sig,
    modified_ms: Option<i64>,
}

struct Cached {
    obs: Observed,
    checked: Instant,
    eff: Arc<Effective>,
}

struct Slot {
    template: Arc<SettingsTemplate>,
    /// 이 플러그인이 한 번이라도 비밀로 선언한 키 전체(현재 템플릿 포함) — 줄어들지 않는다. 기록 파일과 같은 집합
    secret_keys: BTreeSet<String>,
    cache: Mutex<Option<Cached>>,
}

pub struct PluginSettingsStore {
    layout: PluginDataLayout,
    slots: RwLock<HashMap<String, Arc<Slot>>>,
    create_lock: Mutex<()>,
    stat_interval: Duration,
    /// 파일을 읽어 병합한 횟수 (캐시 시험용)
    evals: AtomicU64,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl PluginSettingsStore {
    pub fn new(layout: PluginDataLayout) -> Self {
        Self {
            layout,
            slots: RwLock::new(HashMap::new()),
            create_lock: Mutex::new(()),
            stat_interval: STAT_INTERVAL,
            evals: AtomicU64::new(0),
        }
    }

    /// 시험 전용 — stat 생략 간격을 바꾼다
    #[doc(hidden)]
    #[must_use]
    pub fn with_stat_interval(mut self, interval: Duration) -> Self {
        self.stat_interval = interval;
        self
    }

    /// 시험 전용 — 지금까지 파일을 읽어 병합한 횟수
    #[doc(hidden)]
    pub fn eval_count(&self) -> u64 {
        self.evals.load(Ordering::Relaxed)
    }

    pub fn layout(&self) -> &PluginDataLayout {
        &self.layout
    }

    fn slot(&self, id: &str) -> Option<Arc<Slot>> {
        self.slots
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .get(id)
            .cloned()
    }

    /// `build_entry` 가 부른다 — `None` 이면 슬롯 제거(선언 안 함). 템플릿이 바뀌면 캐시도 버린다
    ///
    /// 템플릿의 `secrets` 는 호스트 기록(`.secret-keys.json`)에 합집합으로 더한다 — 이후 패키지가 선언에서 빼도 그 키는 계속 비밀이다.
    pub fn register(&self, id: &PluginId, template: Option<Arc<SettingsTemplate>>) {
        let Some(template) = template else {
            self.unregister(id.as_str());
            return;
        };
        if !is_valid_plugin_id(id.as_str()) {
            tracing::warn!(
                plugin_id = id.as_str(),
                "plugin id not usable as a data folder; settings not registered"
            );
            self.unregister(id.as_str());
            return;
        }
        // 파일 IO 는 슬롯 락 밖에서 — 기록(디스크) ∪ 메모리(이전 슬롯) ∪ 새 템플릿
        let mut keys = self.known_secret_keys(id.as_str(), &template);
        let on_disk = secret_keys::read(&self.layout, id.as_str());
        if keys != on_disk {
            let _guard = lock(&self.create_lock);
            if let Err(e) = secret_keys::write(&self.layout, id.as_str(), &keys) {
                tracing::warn!(target: "mam::plugin", plugin_id = id.as_str(), kind = ?e.kind(), "plugin secret key record not written; kept in memory only");
            }
        }
        let mut slots = self.slots.write().unwrap_or_else(|p| p.into_inner());
        if let Some(existing) = slots.get(id.as_str()) {
            // 경쟁하는 다른 register 가 더한 키도 잃지 않는다
            keys.extend(existing.secret_keys.iter().cloned());
            if *existing.template == *template && existing.secret_keys == keys {
                return;
            }
        }
        slots.insert(
            id.as_str().to_owned(),
            Arc::new(Slot {
                template,
                secret_keys: keys,
                cache: Mutex::new(None),
            }),
        );
    }

    /// 비밀로 다룰 키 전체 — 디스크 기록 ∪ 현재 등록된 슬롯 ∪ 주어진 템플릿의 `secrets` (읽기만 한다)
    fn known_secret_keys(&self, id: &str, template: &SettingsTemplate) -> BTreeSet<String> {
        let mut keys = secret_keys::read(&self.layout, id);
        if let Some(slot) = self.slot(id) {
            keys.extend(slot.secret_keys.iter().cloned());
        }
        keys.extend(template.secrets().iter().cloned());
        keys
    }

    /// 슬롯만 내린다 — 기록 파일은 남긴다(`keep_data` 제거 뒤 재설치에서도 비밀 키가 유지된다). 폴더 삭제와 함께만 사라진다
    pub fn unregister(&self, id: &str) {
        self.slots
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .remove(id);
    }

    pub fn declared(&self, id: &str) -> bool {
        self.slot(id).is_some()
    }

    /// `settings.get` — stat 은 플러그인당 최대 `stat_interval` 에 1회. 서명(len, mtime)이 같으면 캐시
    pub fn public(&self, id: &str) -> Option<PublicSettings> {
        let slot = self.slot(id)?;
        let eff = self.snapshot(id, &slot, false).0;
        Some(PublicSettings {
            values: Arc::clone(&eff.public),
            revision: eff.public_hash.chars().take(REVISION_LEN).collect(),
        })
    }

    /// 상태 IPC — 항상 stat (저장 직후 화면 반영)
    pub fn report(&self, id: &str) -> Option<SettingsReport> {
        let slot = self.slot(id)?;
        let path = self.layout.settings_file(id).ok()?;
        let (eff, obs) = self.snapshot(id, &slot, true);
        Some(SettingsReport {
            path,
            exists: obs.sig != Sig::Missing,
            modified_at: obs.modified_ms,
            issue: eff.issue,
            unknown_keys: eff.unknown_keys.clone(),
            invalid_keys: eff.invalid_keys.clone(),
            secrets: eff.secrets.clone(),
            public_hash: eff.public_hash.clone(),
            defaults_hash: defaults_hash(&slot.template, &slot.secret_keys),
        })
    }

    /// 현재 파일의 유효 설정(비밀 제외) 해시 — 항상 stat
    pub fn public_hash(&self, id: &str) -> Option<String> {
        let slot = self.slot(id)?;
        Some(self.snapshot(id, &slot, true).0.public_hash.clone())
    }

    /// 설치 트랜잭션용 — 아직 등록하지 않은 새 템플릿으로 현재 파일을 평가한 해시 (캐시를 건드리지 않는다)
    pub fn public_hash_with(&self, id: &str, template: &SettingsTemplate) -> String {
        let obs = self.observe(id);
        let keys = all_secrets(template, &self.known_secret_keys(id, template));
        self.load(id, template, &keys, obs.sig).public_hash.clone()
    }

    /// 없으면 템플릿 원문(주석 포함)으로 만든다 — 있으면 덮어쓰지 않는다. 성공 = 사용자 파일 경로
    pub fn ensure_file(&self, id: &str) -> Result<PathBuf, SettingsFileError> {
        let slot = self.slot(id).ok_or(SettingsFileError::NotDeclared)?;
        let _guard = lock(&self.create_lock);
        self.ensure_locked(id, &slot).map(|(path, _)| path)
    }

    /// `ensure_file` 본문 — `create_lock` 을 쥐고 부른다. (경로, 이번에 새로 만들었는가)
    fn ensure_locked(&self, id: &str, slot: &Slot) -> Result<(PathBuf, bool), SettingsFileError> {
        self.layout.ensure_plugin_dir(id).map_err(layout_err)?;
        let path = self.layout.settings_file(id).map_err(layout_err)?;
        match fs::symlink_metadata(&path) {
            Ok(m) if is_reparse_point(&m) || !m.is_file() => {
                return Err(SettingsFileError::Unsafe);
            }
            Ok(_) => return Ok((path, false)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut f) => {
                let written = f
                    .write_all(slot.template.source().as_bytes())
                    .and_then(|()| f.flush());
                if let Err(e) = written {
                    drop(f);
                    let _ = fs::remove_file(&path);
                    return Err(e.into());
                }
                Ok((path, true))
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok((path, false)),
            Err(e) => Err(e.into()),
        }
    }

    /// 이관 단계 전용 — `values`(이 플러그인 템플릿에 있는 키·같은 JSON 형만)를 사용자 파일에 반영한다.
    /// 파일이 없으면 템플릿 원문으로 만들고 그 기본값을 바꾼다. 있으면 **파일에 없는 키만** 닫는 `}` 앞에 추가한다(있는 키는 그대로).
    /// 주석·들여쓰기·줄바꿈은 보존하고 임시 파일 + rename 으로 원자 기록한다. 반영한 키 수를 돌려준다(0 이면 파일을 쓰지 않는다).
    /// 오류·로그에 키 이름·값을 싣지 않는다.
    pub fn merge_missing(
        &self,
        id: &str,
        values: &serde_json::Map<String, Value>,
    ) -> Result<usize, SettingsFileError> {
        let slot = self.slot(id).ok_or(SettingsFileError::NotDeclared)?;
        let wanted: Vec<(&str, &Value)> = values
            .iter()
            .filter(|(k, v)| {
                slot.template
                    .defaults()
                    .get(k.as_str())
                    .is_some_and(|d| std::mem::discriminant(d) == std::mem::discriminant(*v))
            })
            .map(|(k, v)| (k.as_str(), v))
            .collect();
        if wanted.is_empty() {
            return Ok(0);
        }
        let invalid = || {
            SettingsFileError::Io(io::Error::new(
                io::ErrorKind::InvalidData,
                "settings file cannot be edited",
            ))
        };
        let _guard = lock(&self.create_lock);
        let (path, created) = self.ensure_locked(id, &slot)?;
        let text = match self.read_file(id) {
            FileRead::Bytes(b) => String::from_utf8(b).map_err(|_| invalid())?,
            _ => return Err(invalid()),
        };
        let (out, applied) = edit::apply(&text, &wanted, created).map_err(|_| invalid())?;
        if applied == 0 {
            return Ok(0);
        }
        if out.len() > MAX_SETTINGS_BYTES {
            return Err(invalid());
        }
        let tmp = path.with_file_name(".settings.json.tmp");
        let _ = fs::remove_file(&tmp);
        let written = fs::File::create_new(&tmp)
            .and_then(|mut f| f.write_all(out.as_bytes()).and_then(|()| f.sync_all()))
            .and_then(|()| fs::rename(&tmp, &path));
        if let Err(e) = written {
            let _ = fs::remove_file(&tmp);
            return Err(e.into());
        }
        Ok(applied)
    }

    /// Phase B 호스트 게이트웨이 전용(내부 Rust API). manifest `secrets` 에 없는 키는 `NotDeclared`.
    /// 파일에 오류가 있거나 값이 비어 있으면 `None`. 앞뒤 공백은 뗀 값을 돌려준다
    pub fn secret(&self, id: &str, key: &str) -> Result<Option<SecretValue>, SecretError> {
        let slot = self.slot(id).ok_or(SecretError::NotDeclared)?;
        if !slot.template.secrets().contains(key) {
            return Err(SecretError::NotDeclared);
        }
        let eff = self.snapshot(id, &slot, true).0;
        if eff.issue.is_some() {
            return Ok(None);
        }
        Ok(match eff.values.get(key) {
            Some(Value::String(s)) if !s.trim().is_empty() => {
                Some(SecretValue::new(s.trim().to_owned()))
            }
            _ => None,
        })
    }

    // ---- 내부 ----

    /// (유효 설정, 관찰한 파일 상태). `fresh` 가 아니면 간격 안에서는 stat 도 하지 않는다
    fn snapshot(&self, id: &str, slot: &Slot, fresh: bool) -> (Arc<Effective>, Observed) {
        let mut guard = lock(&slot.cache);
        let now = Instant::now();
        if !fresh
            && let Some(c) = guard.as_ref()
            && now.saturating_duration_since(c.checked) < self.stat_interval
        {
            return (Arc::clone(&c.eff), c.obs);
        }
        let obs = self.observe(id);
        if let Some(c) = guard.as_mut()
            && c.obs.sig == obs.sig
        {
            c.checked = now;
            c.obs = obs;
            return (Arc::clone(&c.eff), obs);
        }
        let eff = Arc::new(self.load(id, &slot.template, &slot.secret_keys, obs.sig));
        *guard = Some(Cached {
            obs,
            checked: now,
            eff: Arc::clone(&eff),
        });
        (eff, obs)
    }

    /// 폴더 사슬·파일을 stat 한다 (읽지 않는다)
    fn observe(&self, id: &str) -> Observed {
        let unsafe_obs = Observed {
            sig: Sig::Unsafe,
            modified_ms: None,
        };
        let Ok(path) = self.layout.settings_file(id) else {
            return unsafe_obs;
        };
        if self.layout.check_chain(id, false).is_err() {
            return unsafe_obs;
        }
        match fs::symlink_metadata(&path) {
            Ok(m) if is_reparse_point(&m) || !m.is_file() => unsafe_obs,
            Ok(m) => {
                let since_epoch = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok());
                Observed {
                    sig: Sig::File {
                        len: m.len(),
                        mtime_ns: since_epoch.map_or(0, |d| d.as_nanos() as i128),
                    },
                    modified_ms: since_epoch.and_then(|d| i64::try_from(d.as_millis()).ok()),
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Observed {
                sig: Sig::Missing,
                modified_ms: None,
            },
            Err(_) => unsafe_obs,
        }
    }

    /// 파일을 읽어(서명이 일반 파일일 때) 병합한다. 이슈가 있으면 id·종류·줄만 로그에 남긴다
    fn load(
        &self,
        id: &str,
        template: &SettingsTemplate,
        recorded: &BTreeSet<String>,
        sig: Sig,
    ) -> Effective {
        self.evals.fetch_add(1, Ordering::Relaxed);
        let file = match sig {
            Sig::Missing => FileRead::Missing,
            Sig::Unsafe => FileRead::Unreadable,
            Sig::File { len, .. } if len > MAX_SETTINGS_BYTES as u64 => FileRead::TooLarge,
            Sig::File { .. } => self.read_file(id),
        };
        let eff = evaluate(template, recorded, file);
        if let Some(issue) = eff.issue {
            tracing::warn!(target: "mam::plugin", plugin_id = id, kind = ?issue.kind, line = ?issue.line, "plugin settings file ignored; defaults in use");
        }
        eff
    }

    fn read_file(&self, id: &str) -> FileRead {
        let Ok(path) = self.layout.settings_file(id) else {
            return FileRead::Unreadable;
        };
        let max = MAX_SETTINGS_BYTES as u64;
        let mut bytes = Vec::new();
        let read = fs::File::open(&path).and_then(|f| {
            // 열린 핸들 기준으로 일반 파일인지 다시 확인한다
            if !f.metadata()?.is_file() {
                return Err(io::Error::other("not a regular file"));
            }
            f.take(max + 1).read_to_end(&mut bytes)
        });
        match read {
            Ok(_) if bytes.len() as u64 > max => FileRead::TooLarge,
            Ok(_) => FileRead::Bytes(bytes),
            Err(e) if e.kind() == io::ErrorKind::NotFound => FileRead::Missing,
            Err(_) => FileRead::Unreadable,
        }
    }
}

fn layout_err(e: mam_core::plugin_files::LayoutError) -> SettingsFileError {
    use mam_core::plugin_files::LayoutError as L;
    match e {
        L::Io(e) => SettingsFileError::Io(e),
        L::InvalidPluginId | L::ReparsePoint | L::Escapes => SettingsFileError::Unsafe,
    }
}
