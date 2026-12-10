//! 동봉(기본 제공) 플러그인 (B1~B7) — 목록·시작 시 reconcile·다시 설치. 소스 폴더는 읽기만 한다.
//!
//! 동봉 목록은 `bundled_root` 의 하위 폴더 중 `plugin.json` 이 있고 점검(`read_source`)을 통과한 것이다.
//! reconcile 은 앱 시작 뒤 별도 스레드에서 돈다(설계 §6.3): 설치된 적 없으면 **꺼진 채·권한 0** 으로 설치하고
//! (예외: [`ENABLED_ON_FIRST_INSTALL`] — 동의 전용이 아닌 선언 권한을 허용한 채 켠다),
//! 사용자가 제거했으면 건너뛰고, 사용자 설치본(출처 `user`)은 건드리지 않는다.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, MutexGuard};
use std::time::Duration;

use mam_db::plugin_settings::{
    BUNDLED_REMOVED, ENABLED, GRANTED, INSTALLED, ORIGIN, get, load_prefixed, parse_enabled,
};
use mam_plugin_manifest::MANIFEST_FILE_NAME;
use semver::Version;

use super::store::{known_perms, parse_installed};
use super::upgrade::InstallMode;
use crate::api::{
    BundledPluginInfo, ChangeReason, InstallError, Origin, Permission, PluginInfo, PluginStatus,
};
use crate::runtime::{Pkg, PluginRuntime, l10n};

/// 처음 설치(B1)할 때 **켜진 채·선언 권한 허용**으로 설치하는 동봉 플러그인 — 구성(트리) 플러그인은 로컬 권한뿐이라 켜 두어도 외부로 나가는 것이 없다.
/// 선언에 동의 전용 권한(`meta.tmdb`)이 있으면 이 예외를 쓰지 않는다(기존 B1: 꺼짐·권한 0). 다시 설치(`reinstall_bundled`)는 해당 없음.
/// 기존 설치 행이 있는 사용자는 B1 에 오지 않으므로 켬/끔 상태가 그대로다
pub const ENABLED_ON_FIRST_INSTALL: &[&str] = &["app.velio.series-mapper"];

/// lifecycle 락이 잡혀 있을 때(사용자 작업 중) 재시도 간격·횟수 — 최대 약 5초
const LOCK_RETRY_GAP: Duration = Duration::from_millis(200);
const LOCK_RETRIES: u32 = 25;

pub(crate) struct BundledItem {
    pub version: Version,
    pub dir: PathBuf,
    pub pkg: Arc<Pkg>,
}

#[derive(Default)]
pub(crate) struct BundledCatalog {
    pub items: BTreeMap<String, BundledItem>,
}

/// 시험이 재시도 간격을 줄일 수 있게 하는 값 — 제품은 기본값
#[derive(Clone, Copy)]
pub struct LockRetry {
    pub gap: Duration,
    pub tries: u32,
}

impl Default for LockRetry {
    fn default() -> Self {
        Self {
            gap: LOCK_RETRY_GAP,
            tries: LOCK_RETRIES,
        }
    }
}

impl PluginRuntime {
    /// 동봉 폴더를 읽어 목록을 갱신한다 (쓰지 않는다). 손상된 항목은 경고만 남기고 건너뛴다
    pub fn set_bundled_root(&self, root: &Path) {
        let mut items = BTreeMap::new();
        let mut dirs: Vec<PathBuf> = fs::read_dir(root)
            .map(|rd| rd.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        dirs.sort();
        for dir in dirs {
            if !fs::metadata(dir.join(MANIFEST_FILE_NAME)).is_ok_and(|m| m.is_file()) {
                continue;
            }
            let name = dir.file_name().map(|n| n.to_string_lossy().into_owned());
            match self.read_source(&dir) {
                Ok(pkg) => {
                    let id = pkg.manifest.id.to_string();
                    if items.contains_key(&id) {
                        tracing::warn!(plugin = id.as_str(), "duplicate bundled plugin id ignored");
                        continue;
                    }
                    items.insert(
                        id,
                        BundledItem {
                            version: pkg.manifest.version.clone(),
                            dir,
                            pkg: Arc::new(Pkg {
                                manifest: pkg.manifest,
                                locales: pkg.locales,
                            }),
                        },
                    );
                }
                Err(e) => tracing::warn!(
                    folder = name.as_deref().unwrap_or(""),
                    error = %mam_plugin_manifest::clean_text(&e.to_string()),
                    "bundled plugin unreadable; skipped"
                ),
            }
        }
        *self.bundled.write().unwrap_or_else(|p| p.into_inner()) = BundledCatalog { items };
    }

    pub(crate) fn is_bundled_id(&self, id: &str) -> bool {
        self.bundled
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .items
            .contains_key(id)
    }

    pub(crate) fn bundled_dir(&self, id: &str) -> Option<PathBuf> {
        self.bundled
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .items
            .get(id)
            .map(|i| i.dir.clone())
    }

    /// 동봉 플러그인 목록 (id 순) — 설치·제거 상태 포함
    pub fn list_bundled(&self, locale: &str) -> Vec<BundledPluginInfo> {
        let rows = self.db_read(|c| {
            Ok((
                load_prefixed(c, INSTALLED)?,
                load_prefixed(c, BUNDLED_REMOVED)?,
            ))
        });
        let (installed, removed) = rows.unwrap_or_else(|e| {
            tracing::warn!(error = %e, "cannot read bundled plugin state");
            Default::default()
        });
        let cat = self.bundled.read().unwrap_or_else(|p| p.into_inner());
        cat.items
            .iter()
            .map(|(id, item)| BundledPluginInfo {
                id: id.clone(),
                version: item.version.to_string(),
                display_name: l10n::display_name(&item.pkg.manifest, &item.pkg.locales, locale),
                installed: installed.contains_key(id),
                removed: removed.get(id).is_some_and(|v| v == "true"),
            })
            .collect()
    }

    pub(crate) fn lock_with_retry(
        &self,
        retry: LockRetry,
    ) -> Result<MutexGuard<'_, ()>, InstallError> {
        let mut last = InstallError::Busy;
        for attempt in 0..retry.tries.max(1) {
            if attempt > 0 {
                std::thread::sleep(retry.gap);
            }
            match self.try_lifecycle() {
                Ok(g) => return Ok(g),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// 시작 시 reconcile — 바뀐 항목 수를 돌려준다. 항목 하나의 실패는 로그만 남기고 다음으로 넘어간다 (앱 시작을 막지 않는다)
    pub fn reconcile_bundled(&self, root: &Path) -> usize {
        self.reconcile_bundled_with(root, LockRetry::default())
    }

    pub fn reconcile_bundled_with(&self, root: &Path, retry: LockRetry) -> usize {
        self.set_bundled_root(root);
        let ids: Vec<(String, PathBuf)> = self
            .bundled
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .items
            .iter()
            .map(|(id, i)| (id.clone(), i.dir.clone()))
            .collect();
        let mut changed = 0;
        for (id, dir) in ids {
            match self.reconcile_one(&id, &dir, retry) {
                Ok(true) => changed += 1,
                Ok(false) => {}
                Err(e) => tracing::warn!(
                    plugin = id.as_str(),
                    error = %mam_plugin_manifest::clean_text(&e.to_string()),
                    "bundled plugin reconcile failed; continuing"
                ),
            }
        }
        self.merge_retired(retry);
        self.split_enrichment(retry);
        self.remove_retired(retry);
        changed
    }

    fn reconcile_one(&self, id: &str, dir: &Path, retry: LockRetry) -> Result<bool, InstallError> {
        let (done, disabled) = {
            let _guard = self.lock_with_retry(retry)?;
            match self.reconcile_locked(id, dir)? {
                Some(r) => r,
                None => return Ok(false),
            }
        };
        self.announce_install(&done);
        if disabled {
            self.emit(id, ChangeReason::Disabled);
        }
        Ok(true)
    }

    /// 설정 상태 -> 할 일 결정 (§6.3 표). `Some((결과, 업그레이드가 켜진 플러그인을 껐는가))`
    fn reconcile_locked(
        &self,
        id: &str,
        dir: &Path,
    ) -> Result<Option<(super::upgrade::Done, bool)>, InstallError> {
        let key = id.to_owned();
        let (installed, enabled, granted, origin, removed) = self.db_read(|c| {
            Ok((
                get(c, INSTALLED, &key)?,
                get(c, ENABLED, &key)?,
                get(c, GRANTED, &key)?,
                get(c, ORIGIN, &key)?,
                get(c, BUNDLED_REMOVED, &key)?,
            ))
        })?;
        let installed_row = installed.as_deref();
        if installed_row.is_none() && removed.as_deref() == Some("true") {
            return Ok(None); // B3 — 사용자가 제거했다
        }
        if installed_row.is_some() && Origin::parse(origin.as_deref()) != Origin::Bundled {
            return Ok(None); // B4·B5 — 사용자 설치본(수정본) 보호
        }
        let pkg = match self.read_source(dir) {
            Ok(pkg) if pkg.manifest.id.as_str() == id => pkg,
            Ok(_) => {
                tracing::warn!(plugin = id, "bundled plugin id changed on disk; skipped");
                return Ok(None);
            }
            Err(e) => {
                tracing::warn!(plugin = id, error = %mam_plugin_manifest::clean_text(&e.to_string()), "bundled plugin unreadable; skipped");
                return Ok(None);
            }
        };
        let declared = pkg.manifest.permissions.clone();
        let bundled_mode = |enabled: bool, granted: BTreeSet<Permission>| InstallMode {
            enabled,
            granted,
            origin: Origin::Bundled,
            clear_removed: false,
        };
        let Some(raw) = installed_row else {
            // B1 — 처음: 꺼진 채, 허용 권한 0. 예외(`ENABLED_ON_FIRST_INSTALL`): 동의 전용 권한이 없는 선언이면 켠 채, 선언 권한 전부 허용
            let local_only = declared.iter().all(|p| !p.is_consent_granted());
            let (on, granted) = if ENABLED_ON_FIRST_INSTALL.contains(&id) && local_only {
                (true, declared.clone())
            } else {
                (false, BTreeSet::new())
            };
            let done = self.install_pkg(pkg, bundled_mode(on, granted))?;
            return Ok(Some((done, false)));
        };
        let was_enabled = enabled.as_deref().is_some_and(parse_enabled);
        let old_granted = known_perms(granted.as_deref());
        let entry = self.entry(id);
        let broken = entry
            .as_ref()
            .is_none_or(|e| e.status == PluginStatus::Broken);
        let current = parse_installed(raw).and_then(|(v, _)| Version::parse(&v).ok());
        match current {
            Some(v) if pkg.manifest.version < v => Ok(None), // 앱 롤백 — 더 새 설치본 유지
            Some(v) if pkg.manifest.version == v => {
                if !broken {
                    return Ok(None);
                }
                // 같은 버전 복구 — 켜짐·허용 유지
                let granted = old_granted.intersection(&declared).copied().collect();
                let done = self.install_pkg(pkg, bundled_mode(was_enabled, granted))?;
                Ok(Some((done, false)))
            }
            _ => {
                // B4 업그레이드 — 늘어난 권한은 허용하지 않고, 있으면 꺼 둔다. 옛 항목이 손상됐으면 전부 새 권한으로 본다
                // (동의로만 허용되는 권한 — `meta.tmdb` — 은 늘어나도 세지 않는다: 동의 전에는 호스트가 막아 둔다)
                let added = match entry.as_ref().and_then(|e| e.pkg.as_ref()) {
                    Some(old) => declared
                        .difference(&old.manifest.permissions)
                        .filter(|p| !p.is_consent_granted())
                        .count(),
                    None => declared.iter().filter(|p| !p.is_consent_granted()).count(),
                };
                let granted = old_granted.intersection(&declared).copied().collect();
                let keep_enabled = was_enabled && added == 0;
                let done = self.install_pkg(pkg, bundled_mode(keep_enabled, granted))?;
                Ok(Some((done, was_enabled && !keep_enabled)))
            }
        }
    }

    /// 동봉본을 다시 설치한다 — 제거 기록을 지우고, 꺼진 채, 허용 = 기존 ∩ 동봉 선언. 사용자 설치본을 되돌리는 경우(다운그레이드 포함)도 같다.
    /// 구성·수정·KV 데이터는 건드리지 않는다
    pub fn reinstall_bundled(&self, id: &str, locale: &str) -> Result<PluginInfo, InstallError> {
        let dir = self.bundled_dir(id).ok_or(InstallError::NotInstalled)?;
        let done = {
            let _guard = self.try_lifecycle()?;
            let pkg = self.read_source(&dir)?;
            if pkg.manifest.id.as_str() != id {
                return Err(InstallError::PreviewMismatch);
            }
            let key = id.to_owned();
            let granted_row = self.db_read(|c| Ok(get(c, GRANTED, &key)?))?;
            let granted = known_perms(granted_row.as_deref())
                .intersection(&pkg.manifest.permissions)
                .copied()
                .collect();
            self.install_pkg(
                pkg,
                InstallMode {
                    enabled: false,
                    granted,
                    origin: Origin::Bundled,
                    clear_removed: true,
                },
            )?
        };
        self.announce_install(&done);
        let current = self.entry(id).ok_or(InstallError::NotInstalled)?;
        Ok(self.info_of(&current, locale))
    }
}
