//! 동봉 플러그인 소스를 사용자가 고른 폴더로 복사한다 (편집용 복사본). 동봉 원본은 읽기만 한다.
//!
//! 원본 보호: 대상(`destDir` 과 `destDir/<폴더>`)이 관리 폴더 루트(숨김·등록 해제 중 포함)·MAMData·현재 백업 폴더와
//! 같거나 포함 관계이면 거부한다(`paths_overlap` — 양방향). 이미 있는 대상은 덮어쓰지 않는다. 임시 폴더에 쓴 뒤 rename 하며,
//! 쓰기 직전에 겹침과 존재 여부를 다시 확인한다.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use mam_core::scan::load_all;
use mam_plugin_manifest::{L10N_DIR, MANIFEST_FILE_NAME};

use super::fsx::remove_confined;
use super::package::Package;
use crate::api::InstallError;
use crate::jobs::export_fs::check_overlap;
use crate::runtime::PluginRuntime;

/// `invalid_input` 메시지 상수 — 프론트가 이 문자열로 전용 문구를 고른다
pub const MSG_OVERLAPS_MANAGED: &str = "destination overlaps a managed folder";
pub const MSG_OVERLAPS_DATA: &str = "destination overlaps the app data folder";
pub const MSG_EXISTS: &str = "destination already exists";
pub const MSG_BAD_DEST: &str = "destDir must be an existing absolute folder";

const README: &str = "README.md";
/// 편집용 복사본이 `./plugin-api.d.ts` 로 타입 점검할 수 있도록 같이 복사한다 (있을 때만)
const API_DTS: &str = "plugin-api.d.ts";
const MAX_README_BYTES: u64 = 1 << 20;
static SEQ: AtomicU64 = AtomicU64::new(0);

impl PluginRuntime {
    /// `protected` — MAMData 와 **현재** 백업 폴더 등 MAM 산출물 위치(호출마다 다시 계산). 성공하면 만든 폴더 경로
    pub fn copy_bundled_source(
        &self,
        id: &str,
        dest_dir: &Path,
        protected: &dyn Fn() -> Vec<PathBuf>,
    ) -> Result<PathBuf, InstallError> {
        let src = self.bundled_dir(id).ok_or(InstallError::NotInstalled)?;
        if dest_dir.to_string_lossy().contains('\0')
            || !dest_dir.is_absolute()
            || !fs::metadata(dest_dir).is_ok_and(|m| m.is_dir())
        {
            return Err(InstallError::InvalidDest(MSG_BAD_DEST));
        }
        let name = src.file_name().ok_or(InstallError::NotInstalled)?;
        let target = dest_dir.join(name);
        if fs::symlink_metadata(&target).is_ok() {
            return Err(InstallError::InvalidDest(MSG_EXISTS));
        }
        let guard = |t: &Path| self.check_copy_overlap(dest_dir, t, protected);
        guard(&target)?;

        // 검증된 소스를 읽는다 (설치본이 아니라 동봉 원본)
        let pkg = self.read_source(&src)?;
        let extras = [
            (README, read_plain(&src, README)),
            (API_DTS, read_plain(&src, API_DTS)),
        ];
        let tmp = dest_dir.join(format!(
            ".velio-copy-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&tmp)?;
        let finish = (|| -> Result<(), InstallError> {
            write_files(&tmp, &pkg, &extras)?;
            // 쓰기 직전 재확인 — 겹침과 존재 여부
            guard(&target)?;
            if fs::symlink_metadata(&target).is_ok() {
                return Err(InstallError::InvalidDest(MSG_EXISTS));
            }
            fs::rename(&tmp, &target)?;
            Ok(())
        })();
        if let Err(e) = finish {
            if let Err(re) = remove_confined(dest_dir, &tmp) {
                tracing::warn!(error = %re, "temporary copy folder not removed");
            }
            return Err(e);
        }
        Ok(target)
    }

    /// 대상·`destDir` 의 원래 경로와 실제 경로 모두를 관리 폴더·MAMData·백업 폴더와 비교한다
    fn check_copy_overlap(
        &self,
        dest_dir: &Path,
        target: &Path,
        protected: &dyn Fn() -> Vec<PathBuf>,
    ) -> Result<(), InstallError> {
        let rows = self
            .db_read(|c| Ok(load_all(c)))?
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        let roots: Vec<PathBuf> = rows.iter().map(|r| r.root_path()).collect();
        let mut prot = protected();
        prot.push(self.deps.data_root.clone());
        let mut probes = vec![dest_dir.to_path_buf(), target.to_path_buf()];
        if let Ok(real) = fs::canonicalize(dest_dir) {
            probes.push(real.join(target.file_name().unwrap_or_default()));
            probes.push(real);
        }
        for p in &probes {
            if check_overlap(p, &roots, &[]).is_err() {
                return Err(InstallError::InvalidDest(MSG_OVERLAPS_MANAGED));
            }
            if check_overlap(p, &[], &prot).is_err() {
                return Err(InstallError::InvalidDest(MSG_OVERLAPS_DATA));
            }
        }
        Ok(())
    }
}

/// 일반 파일이고 1 MiB 이하일 때만 (링크·큰 파일은 건너뛴다)
fn read_plain(src: &Path, name: &str) -> Option<String> {
    let path = src.join(name);
    let meta = fs::symlink_metadata(&path).ok()?;
    (meta.is_file() && meta.len() <= MAX_README_BYTES)
        .then(|| fs::read_to_string(path).ok())
        .flatten()
}

fn write_files(
    dir: &Path,
    pkg: &Package,
    extras: &[(&str, Option<String>)],
) -> std::io::Result<()> {
    fs::write(dir.join(MANIFEST_FILE_NAME), &pkg.manifest_text)?;
    if !pkg.locale_files.is_empty() {
        let l10n = dir.join(L10N_DIR);
        fs::create_dir(&l10n)?;
        for (stem, text) in &pkg.locale_files {
            fs::write(l10n.join(format!("{stem}.json")), text)?;
        }
    }
    let main = dir.join(&pkg.main_rel);
    if let Some(parent) = main.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(main, &pkg.main_source)?;
    super::stage::write_settings_template(dir, pkg)?;
    for (name, text) in extras {
        if let Some(text) = text {
            fs::write(dir.join(name), text)?;
        }
    }
    Ok(())
}
