//! 설치·업그레이드·재설치·다운그레이드 (C1). 단계 순서는 명세와 같다:
//! 재점검(TOCTOU) -> 권한 검사 -> 스테이징 복사·rename -> 설정 트랜잭션 -> 런타임 교체 -> 옛 버전 삭제·훅·알림.
//! 사용자 설치(`install`)와 동봉 reconcile·다시 설치(`bundled.rs`)가 같은 `install_pkg` 를 쓴다 — 차이는 `InstallMode` 뿐이다.

use std::collections::BTreeSet;
use std::path::Path;

use mam_db::Priority;
use mam_db::plugin_data::{BATCH, purge_removed_struct_providers};
use mam_db::plugin_registry;
use mam_db::plugin_reprocess::{Enroll, providers_without_tasks, start_raw_with};
use mam_db::plugin_settings::{
    BUNDLED_REMOVED, ENABLED, GRANTED, INSTALLED, ORIGIN, PKG_HASH, REPROCESS, SETTINGS_APPLIED,
    delete, get,
};
use semver::Version;

use super::fsx::remove_confined;
use super::package::Package;
use super::stage::{promote, write_staging};
use super::store::{granted_raw, installed_raw, known_perms, parse_installed, put_row};
use crate::api::{ChangeReason, InstallError, Origin, Permission, PluginId, PluginInfo};
use crate::runtime::{PluginRuntime, keep_consent_granted, parse_granted_perms};

pub(crate) struct Done {
    pub id: String,
    pub pid: PluginId,
    pub fresh: bool,
}

/// 설치가 설정에 쓸 값 — 호출자(사용자 설치·동봉 reconcile)가 lifecycle 락 안에서 정해 넘긴다
pub(crate) struct InstallMode {
    pub enabled: bool,
    /// manifest 가 선언한 권한의 부분집합이어야 한다 (호출자 책임)
    pub granted: BTreeSet<Permission>,
    pub origin: Origin,
    /// 같은 트랜잭션에서 `plugin_bundled_removed` 를 지운다 (동봉본 다시 설치)
    pub clear_removed: bool,
}

impl PluginRuntime {
    /// `expected_*` 는 미리보기 때 본 값 — 그 사이 폴더가 바뀌었으면 `PreviewMismatch`. `granted` 는 정확히 이 집합으로 저장한다.
    /// 사용자 설치이므로 출처는 항상 `user` — 같은 id 의 동봉본을 덮으면 사용자 수정본으로 취급한다 (B5)
    pub fn install(
        &self,
        dir: &Path,
        expected_id: &str,
        expected_version: &str,
        granted: Vec<String>,
        locale: &str,
    ) -> Result<PluginInfo, InstallError> {
        let done = {
            let _guard = self.try_lifecycle()?;
            self.install_locked(dir, expected_id, expected_version, &granted)?
        };
        self.announce_install(&done);
        let current = self.entry(&done.id).ok_or(InstallError::NotInstalled)?;
        Ok(self.info_of(&current, locale))
    }

    /// 락 밖 — 훅은 설정 커밋 뒤, 항목이 보이는 시점
    pub(crate) fn announce_install(&self, done: &Done) {
        self.current_hooks().installed(&done.pid, done.fresh);
        self.emit(
            &done.id,
            if done.fresh {
                ChangeReason::Installed
            } else {
                ChangeReason::Upgraded
            },
        );
    }

    fn install_locked(
        &self,
        dir: &Path,
        expected_id: &str,
        expected_version: &str,
        granted: &[String],
    ) -> Result<Done, InstallError> {
        let pkg = self.read_source(dir)?;
        let m = &pkg.manifest;
        if m.id.as_str() != expected_id || m.version.to_string() != expected_version {
            return Err(InstallError::PreviewMismatch);
        }
        // Q6 — 사용자 설치는 항상 켠 채 설치한다: 같은 `(targetShape, source)` 보강을 이미 켜 둔 다른 플러그인이 있으면 거부한다 (먼저 그것을 끈다)
        if self.conflicts_with_enabled(expected_id, m) {
            return Err(InstallError::EnrichmentConflict);
        }
        let mut granted = parse_granted_perms(granted, &m.permissions)?;
        // 이미 동의로 얻은 `meta.tmdb` 허용은 덮어 설치해도 유지한다 (동의 행이 남아 있는데 허용만 사라지는 불일치 방지)
        let key = expected_id.to_owned();
        let prior = known_perms(self.db_read(|c| Ok(get(c, GRANTED, &key)?))?.as_deref());
        keep_consent_granted(&mut granted, &prior, &m.permissions);
        self.install_pkg(
            pkg,
            InstallMode {
                enabled: true,
                granted,
                origin: Origin::User,
                clear_removed: false,
            },
        )
    }

    /// lifecycle 락을 쥔 상태에서만 부른다
    pub(crate) fn install_pkg(
        &self,
        pkg: Package,
        mode: InstallMode,
    ) -> Result<Done, InstallError> {
        let m = &pkg.manifest;
        let (id, version, pid) = (m.id.to_string(), m.version.to_string(), m.id.clone());
        let previous_raw = self.db_read(|c| Ok(get(c, INSTALLED, &id)?))?;
        let previous_version = previous_raw
            .as_deref()
            .and_then(parse_installed)
            .map(|(v, _)| v);

        // 패키지 내용이 바뀌었으면(업그레이드·같은 버전 다른 내용·사용자 수정본 설치) 기존 결과를 새 코드로 다시 만든다.
        // 저장된 해시가 없으면(해시 도입 전 설치) 바뀐 것으로 본다 — 불필요한 재처리는 안전하고, 놓치는 쪽이 위험하다
        let new_hash = pkg.content_hash();
        let previous_hash = self.db_read(|c| Ok(get(c, PKG_HASH, &id)?))?;
        let reprocess = previous_hash.as_deref() != Some(new_hash.as_str());
        let had_data = previous_raw.is_some();
        // 설정 적용 해시 — 새 템플릿으로 지금 파일을 평가한 값. 트랜잭션 전에 계산한다(파일 읽기는 DB 쓰기 중에 하지 않는다).
        // 템플릿이 없으면 쓰지 않는다
        let applied_hash = pkg
            .settings
            .as_ref()
            .map(|s| self.gateway.settings().public_hash_with(&id, &s.template));

        let plugins_dir = &self.deps.plugins_dir;
        let staged = write_staging(plugins_dir, &id, &pkg)?;
        let promoted = promote(plugins_dir, &id, &version, &staged)?;

        let now = self.deps.clock.now_ms();
        let (key, installed, granted_text) = (
            id.clone(),
            installed_raw(&version, now),
            granted_raw(&mode.granted),
        );
        // 자동 실행 대상(metadata·analysis·structure) provider 와 대상 미디어 종류 — 작업이 한 번도 없던 새 선언 provider 의 등록에 쓴다
        let p = &m.contributes.providers;
        let auto: Vec<Enroll> = p
            .metadata
            .iter()
            .chain(&p.analysis)
            .map(|x| (x.id.to_string(), &x.asset_kinds))
            .chain(
                p.structure
                    .iter()
                    .map(|x| (x.id.to_string(), &x.asset_kinds)),
            )
            .map(|(id, kinds)| {
                (
                    id,
                    kinds.iter().map(|k| media_type_of(*k).to_owned()).collect(),
                )
            })
            .collect();
        let (enabled, origin, clear_removed) = (mode.enabled, mode.origin, mode.clear_removed);
        // 새 manifest 가 선언한 구성 provider — 레지스트리에 있으나 여기 없는 구성의 파생 데이터는 같은 트랜잭션에서 지운다
        let declared: BTreeSet<String> = m
            .contributes
            .providers
            .structure
            .iter()
            .map(|p| p.id.to_string())
            .collect();
        let written = self.db_write(Priority::High, move |c| {
            let tx = c.transaction()?;
            put_row(&tx, INSTALLED, &key, &installed)?;
            put_row(&tx, ENABLED, &key, if enabled { "true" } else { "false" })?;
            put_row(&tx, GRANTED, &key, &granted_text)?;
            put_row(&tx, ORIGIN, &key, origin.as_str())?;
            put_row(&tx, PKG_HASH, &key, &new_hash)?;
            // 같은 트랜잭션에 재처리 표지 — 커밋되면 피드가 이어서 진행한다. 데이터가 없는 새 플러그인(레지스트리 행 없음)은 건너뛴다
            // (제거 때 데이터를 남긴 재설치는 레지스트리 행이 남아 있어 표지를 쓴다)
            let marks_reprocess =
                reprocess && (had_data || plugin_registry::lookup(&tx, &key)?.is_some());
            if marks_reprocess {
                // 새로 선언된 provider(작업 행 없음)는 되돌릴 행이 없으므로 표지에 실어 범위 내 대상 자산 전체에 작업을 만든다
                let enroll = providers_without_tasks(&tx, &key, &auto)?;
                put_row(&tx, REPROCESS, &key, &start_raw_with(now, &enroll))?;
            }
            // 재처리 표지를 쓰거나 새 설치면 "지금 설정이 적용된 것" — 이 시점의 설정 변경은 사용자에게 "바뀌었습니다" 로 보이지 않는다
            if let Some(h) = &applied_hash
                && (marks_reprocess || !had_data)
            {
                put_row(&tx, SETTINGS_APPLIED, &key, h)?;
            }
            if clear_removed {
                delete(&tx, BUNDLED_REMOVED, &key).map_err(super::store::put_err)?;
            }
            // 사라진 구성의 소속·수정·재매핑·노드·세대 삭제 (레지스트리 행은 남긴다 — 같은 구성이 돌아오면 같은 ref). 실패하면 설치 전체가 롤백된다
            purge_removed_struct_providers(&tx, &key, &declared, BATCH)?;
            tx.commit()?;
            Ok(())
        });
        if let Err(e) = written {
            promoted.rollback(plugins_dir);
            return Err(e.into());
        }

        // 런타임 교체: 새 항목 준비(권한 등록) -> 권한 갱신 -> 맵 교체 -> 옛 호스트 종료
        let entry = self.build_entry(pkg, mode.enabled, mode.granted, now, mode.origin);
        self.refresh_grants(&pid);
        if let Some(old) = self.put_entry(entry)
            && let Some(host) = old.host.as_ref()
        {
            host.shutdown();
        }
        promoted.commit(plugins_dir);
        if let Some(old_version) =
            previous_version.filter(|v| *v != version && Version::parse(v).is_ok())
        {
            let old_dir = plugins_dir.join(&id).join(old_version);
            if let Err(e) = remove_confined(plugins_dir, &old_dir) {
                tracing::warn!(plugin = id.as_str(), error = %e, "old plugin version not removed; boot cleanup will retry");
            }
        }
        Ok(Done {
            id,
            pid,
            fresh: previous_raw.is_none(),
        })
    }
}

/// 매니페스트 자산 종류 → `media_assets.media_type` 값
fn media_type_of(kind: crate::api::AssetKind) -> &'static str {
    match kind {
        crate::api::AssetKind::Image => "image",
        crate::api::AssetKind::Video => "video",
        crate::api::AssetKind::Audio => "audio",
    }
}
