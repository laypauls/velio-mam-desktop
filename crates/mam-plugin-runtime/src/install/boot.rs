//! 부팅 — 설정의 `plugin_installed:*` 행마다 `plugins/<id>/<version>/` 를 읽어 항목을 만든다. 절대 실패하지 않는다:
//! 패키지가 없거나 손상됐으면 Broken, 앱 버전이 안 맞으면 Incompatible 로 목록에 남긴다. 그 뒤 크래시 잔여물을 정리한다.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use mam_db::Priority;
use mam_db::plugin_settings::{
    ENABLED, GRANTED, INSTALLED, ORIGIN, PKG_HASH, load_prefixed, parse_enabled, put,
};
use semver::Version;

use super::fsx::remove_confined;
use super::package::read_package;
use super::stage::{STAGING_DIR, TRASH_DIR};
use super::store::{known_perms, parse_installed};
use crate::api::{Origin, PluginId};
use crate::runtime::{Entry, PluginRuntime};

const BOOT_DB_WAIT: Duration = Duration::from_secs(30);

pub(crate) fn load_all(rt: &PluginRuntime) {
    let rows = rt.deps.pool.read_until(Instant::now() + BOOT_DB_WAIT, |c| {
        Ok((
            load_prefixed(c, INSTALLED)?,
            load_prefixed(c, ENABLED)?,
            load_prefixed(c, GRANTED)?,
            load_prefixed(c, ORIGIN)?,
            load_prefixed(c, PKG_HASH)?,
        ))
    });
    let (installed, enabled, granted, origins, hashes) = match rows {
        Ok(rows) => rows,
        Err(e) => {
            tracing::error!(error = %e, "plugin settings unreadable at boot; no plugins loaded");
            return;
        }
    };
    let mut current: BTreeMap<String, Option<String>> = BTreeMap::new();
    // 해시 도입 전에 설치된 패키지는 지금 디스크 내용으로 해시를 채운다(재처리 표지는 만들지 않는다 — 결과가 어떤 내용으로 만들어졌는지
    // 알 수 없으므로 이후 설치부터 비교한다)
    let mut backfill: Vec<(String, String)> = Vec::new();
    for (id, raw) in &installed {
        let (entry, hash) = load_one(
            rt,
            id,
            raw,
            enabled.get(id).map(String::as_str),
            granted.get(id).map(String::as_str),
            Origin::parse(origins.get(id).map(String::as_str)),
        );
        if let Some(hash) = hash.filter(|_| !hashes.contains_key(id)) {
            backfill.push((id.clone(), hash));
        }
        current.insert(id.clone(), parse_installed(raw).map(|(v, _)| v));
        rt.put_entry(entry);
    }
    if !backfill.is_empty() {
        let written = rt.db_write(Priority::Low, move |c| {
            let tx = c.transaction()?;
            for (id, hash) in &backfill {
                // 잘못된 id 는 `installed` 에서 이미 걸러졌다 — 실패해도 이 행만 건너뛴다
                let _ = put(&tx, PKG_HASH, id, hash);
            }
            tx.commit()?;
            Ok(())
        });
        if let Err(e) = written {
            tracing::warn!(error = %e, "cannot backfill plugin package hashes at boot");
        }
    }
    if let Err(e) = rt
        .gateway
        .grants()
        .refresh_all(&rt.deps.pool, Instant::now() + BOOT_DB_WAIT)
    {
        tracing::warn!(error = %e, "grant refresh failed at boot; affected plugins stay closed");
    }
    cleanup(&rt.deps.plugins_dir, &current);
    if let Err(e) = rt.gateway.settings().layout().sweep_trash() {
        tracing::warn!(kind = ?e.kind(), "plugin data trash sweep failed");
    }
}

fn load_one(
    rt: &PluginRuntime,
    id: &str,
    raw: &str,
    enabled_raw: Option<&str>,
    granted_raw: Option<&str>,
    origin: Origin,
) -> (Entry, Option<String>) {
    let (version, installed_at) = parse_installed(raw).unwrap_or_default();
    let broken = || {
        let entry = Entry {
            origin,
            ..Entry::broken(id, &version, installed_at)
        };
        (entry, None)
    };
    // 활성 값이 없거나 손상됐으면 꺼진 것으로 본다
    let enabled = enabled_raw.is_some_and(parse_enabled);
    let (Ok(pid), Ok(ver)) = (PluginId::try_from(id), Version::parse(&version)) else {
        tracing::warn!("plugin row with invalid id or version ignored as broken");
        return broken();
    };
    let dir = rt.deps.plugins_dir.join(pid.as_str()).join(ver.to_string());
    match read_package(&dir, None) {
        Ok(pkg) if pkg.manifest.id == pid && pkg.manifest.version == ver => {
            let hash = pkg.content_hash();
            let entry =
                rt.build_entry(pkg, enabled, known_perms(granted_raw), installed_at, origin);
            (entry, Some(hash))
        }
        Ok(_) => {
            tracing::warn!(
                plugin = id,
                "installed package does not match its settings row"
            );
            broken()
        }
        Err(e) => {
            tracing::warn!(plugin = %mam_plugin_manifest::clean_text(id), error = %mam_plugin_manifest::clean_text(&e.to_string()), "plugin package unreadable; listed as broken");
            broken()
        }
    }
}

/// `.staging`·`.trash`, 설정 행이 없는 `<id>/` 폴더, 현재 버전이 아닌 옛 버전 폴더를 지운다 — 모두 `plugins/` 안으로 한정
fn cleanup(root: &Path, current: &BTreeMap<String, Option<String>>) {
    if !root.is_dir() {
        return;
    }
    let warn =
        |what: &str, e: std::io::Error| tracing::warn!(error = %e, "plugin cleanup failed: {what}");
    for name in [STAGING_DIR, TRASH_DIR] {
        if let Err(e) = remove_confined(root, &root.join(name)) {
            warn(name, e);
        }
    }
    let Ok(children) = fs::read_dir(root) else {
        return;
    };
    for child in children.flatten() {
        let path = child.path();
        let name = child.file_name();
        let Some(name) = name.to_str() else {
            let _ = remove_confined(root, &path);
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        match current.get(name) {
            None => {
                if let Err(e) = remove_confined(root, &path) {
                    warn("orphan folder", e);
                }
            }
            Some(Some(version)) if path.is_dir() => remove_old_versions(root, &path, version),
            Some(_) => {}
        }
    }
}

fn remove_old_versions(root: &Path, id_dir: &Path, keep: &str) {
    let Ok(versions) = fs::read_dir(id_dir) else {
        return;
    };
    for v in versions.flatten() {
        if v.file_name().to_str() != Some(keep) {
            let _ = remove_confined(root, &v.path());
        }
    }
}
