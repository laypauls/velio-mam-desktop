//! 활성·권한 관리 — 사용자 작업이라 `lifecycle` `try_lock`(실패 시 `Busy`), 설정 쓰기는 High 우선순위.
//! 훅·알림·워커 종료는 락을 놓은 뒤에 한다 (훅이 런타임을 다시 불러도 교착하지 않게).

use std::collections::BTreeSet;
use std::sync::Arc;

use mam_db::plugin_scope::{ScopeError, set_scope};
use mam_db::plugin_settings::{ENABLED, GRANTED, valid_id};
use mam_db::{DbError, Priority};
use mam_plugin_manifest::check_engine;

use super::{Entry, PluginRuntime};
use crate::api::{
    ChangeReason, InstallError, Origin, Permission, PluginInfo, PluginScope, PluginStatus,
};
use crate::install::store::{granted_raw, put_row};

impl PluginRuntime {
    /// 변경할 수 있는 항목 — 없으면 `NotInstalled`, 깨졌으면 `ManifestMissing`, 앱 버전이 안 맞으면 `Engine`
    fn manageable(&self, id: &str) -> Result<Arc<Entry>, InstallError> {
        let entry = self
            .entry(id)
            .filter(|_| valid_id(id))
            .ok_or(InstallError::NotInstalled)?;
        match (&entry.pkg, entry.status) {
            (Some(_), PluginStatus::Ok) => Ok(entry),
            (Some(pkg), _) => match check_engine(&pkg.manifest, &self.deps.app_version) {
                Err(e) => Err(InstallError::Engine(e)),
                Ok(()) => Err(InstallError::ManifestMissing),
            },
            (None, _) => Err(InstallError::ManifestMissing),
        }
    }

    pub fn set_enabled(
        &self,
        id: &str,
        enabled: bool,
        locale: &str,
    ) -> Result<PluginInfo, InstallError> {
        let (new_entry, pid) = {
            let _guard = self.try_lifecycle()?;
            let entry = self.manageable(id)?;
            let pid = entry.plugin_id().ok_or(InstallError::NotInstalled)?;
            // B2 — 기본 제공 플러그인은 선언한 권한을 모두 허용해야 켠다 (사용자 설치본은 일부만 허용해도 켤 수 있다).
            // 동의 전용 권한(`meta.tmdb`)은 요구하지 않는다 — 동의 없이도 켤 수 있고, 동의가 허용을 추가한다
            if enabled
                && entry.origin == Origin::Bundled
                && let Some(pkg) = entry.pkg.as_ref()
                && !pkg
                    .manifest
                    .permissions
                    .iter()
                    .filter(|p| !p.is_consent_granted())
                    .all(|p| entry.granted.contains(p))
            {
                return Err(InstallError::ConsentRequired);
            }
            // Q6 — 같은 `(targetShape, source)` 의 보강 provider 를 가진 다른 플러그인이 켜져 있으면 켜지 않는다 (먼저 그것을 끈다)
            if enabled && self.enrichment_conflict(&entry) {
                return Err(InstallError::EnrichmentConflict);
            }
            if let (true, Some(host)) = (enabled, entry.host.as_ref()) {
                host.reenable(); // 차단기 이력을 지운다
            }
            let key = id.to_owned();
            self.db_write(Priority::High, move |c| {
                put_row(c, ENABLED, &key, if enabled { "true" } else { "false" })
            })?;
            self.put_entry(Entry {
                enabled,
                ..(*entry).clone()
            });
            self.refresh_grants(&pid);
            (Arc::clone(&entry), pid)
        };
        if enabled {
            self.current_hooks().enabled(&pid);
        } else if let Some(host) = new_entry.host.as_ref() {
            host.shutdown(); // 진행 중 호출이 끝나길 기다린 뒤 워커를 종료한다
        }
        self.emit(
            id,
            if enabled {
                ChangeReason::Enabled
            } else {
                ChangeReason::Disabled
            },
        );
        let current = self.entry(id).ok_or(InstallError::NotInstalled)?;
        Ok(self.info_of(&current, locale))
    }

    /// 자동 처리 범위를 바꾼다 - 빈 폴더 목록·없는 폴더·등록 해제 중 폴더는 `InvalidScope`. 기존 작업·결과는 건드리지 않는다
    /// (범위 밖이 된 대기 작업은 실행기가 실행 시점에 닫는다). 수동 실행(메뉴 명령·내보내기)에는 적용되지 않는다.
    pub fn set_scope(
        &self,
        id: &str,
        scope: PluginScope,
        locale: &str,
    ) -> Result<PluginInfo, InstallError> {
        let _guard = self.try_lifecycle()?;
        let entry = self.manageable(id)?;
        let (key, now) = (id.to_owned(), self.deps.clock.now_ms());
        let scope = mam_db::plugin_scope::Scope::from(scope);
        self.db_write(Priority::High, move |c| {
            let tx = c.transaction()?;
            match set_scope(&tx, &key, &scope, now) {
                Ok(()) => {}
                Err(ScopeError::Empty | ScopeError::UnknownFolder) => return Ok(false),
                Err(ScopeError::Db(e)) => return Err(e.into()),
                Err(ScopeError::Id(e)) => {
                    return Err(DbError::Io(std::io::Error::other(e.to_string())));
                }
            }
            tx.commit()?;
            Ok(true)
        })?
        .then_some(())
        .ok_or(InstallError::InvalidScope)?;
        Ok(self.info_of(&entry, locale))
    }

    /// DB 의 `plugin_granted` 를 런타임 항목·권한 레지스트리에 다시 반영한다 — TMDB 동의 저장·철회가 같은 트랜잭션으로 허용을 바꾼 뒤 부른다.
    /// 설치돼 있지 않으면 아무 일도 없다. 락을 기다린다(DB 는 이미 커밋돼 있어 반영이 빠지면 안 된다)
    pub fn reload_granted(&self, id: &str) -> Result<(), InstallError> {
        let _guard = self.lifecycle.lock().unwrap_or_else(|p| p.into_inner());
        let Some(entry) = self.entry(id) else {
            return Ok(());
        };
        let Some(pid) = entry.plugin_id() else {
            return Ok(());
        };
        let key = id.to_owned();
        let raw = self.db_read(|c| Ok(mam_db::plugin_settings::get(c, GRANTED, &key)?))?;
        let granted = crate::install::store::known_perms(raw.as_deref());
        self.put_entry(Entry {
            granted,
            ..(*entry).clone()
        });
        self.refresh_grants(&pid);
        self.emit(id, ChangeReason::PermissionsChanged);
        Ok(())
    }

    /// 허용 권한을 정확히 `perms` 로 바꾼다 — 아는 권한 문자열이고 manifest 가 선언한 것의 부분집합이어야 한다
    pub fn grant_permissions(
        &self,
        id: &str,
        perms: Vec<String>,
        locale: &str,
    ) -> Result<PluginInfo, InstallError> {
        let _guard = self.try_lifecycle()?;
        let entry = self.manageable(id)?;
        let (pid, pkg) = (
            entry.plugin_id().ok_or(InstallError::NotInstalled)?,
            entry.pkg.as_ref().ok_or(InstallError::NotInstalled)?,
        );
        let mut granted = parse_granted_perms(&perms, &pkg.manifest.permissions)?;
        keep_consent_granted(&mut granted, &entry.granted, &pkg.manifest.permissions);
        let (key, raw) = (id.to_owned(), granted_raw(&granted));
        self.db_write(Priority::High, move |c| put_row(c, GRANTED, &key, &raw))?;
        self.put_entry(Entry {
            granted,
            ..(*entry).clone()
        });
        self.refresh_grants(&pid);
        self.emit(id, ChangeReason::PermissionsChanged);
        let current = self.entry(id).ok_or(InstallError::NotInstalled)?;
        Ok(self.info_of(&current, locale))
    }
}

/// 이미 허용돼 있던 동의 전용 권한(`meta.tmdb`)을 새 허용 집합에 되살린다 — 허용 요청은 이 권한을 걸러내므로(동의가 유일한 경로),
/// "정확히 이 집합으로 저장" 이 동의로 얻은 허용을 지우지 않게 한다. 선언하지 않은 권한은 되살리지 않는다
pub(crate) fn keep_consent_granted(
    granted: &mut BTreeSet<Permission>,
    prior: &BTreeSet<Permission>,
    declared: &BTreeSet<Permission>,
) {
    granted.extend(
        prior
            .iter()
            .filter(|p| p.is_consent_granted() && declared.contains(p)),
    );
}

/// 권한 문자열 -> 집합. 모르는 문자열이거나 선언하지 않은 권한이면 `UnknownPermission`.
/// 동의 전용 권한(`meta.tmdb`)은 아는 문자열이면 선언 여부와 무관하게 조용히 버린다 (동의로만 허용)
pub(crate) fn parse_granted_perms(
    perms: &[String],
    declared: &BTreeSet<Permission>,
) -> Result<BTreeSet<Permission>, InstallError> {
    let mut out = BTreeSet::new();
    for s in perms {
        let p: Permission = s.parse().map_err(|_| InstallError::UnknownPermission)?;
        if p.is_consent_granted() {
            continue;
        }
        if !declared.contains(&p) {
            return Err(InstallError::UnknownPermission);
        }
        out.insert(p);
    }
    Ok(out)
}
