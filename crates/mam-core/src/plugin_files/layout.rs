//! 플러그인 데이터 폴더 레이아웃 — `MAMData/plugin-data/<plugin_id>/{settings.json, images/<image_id>.webp}`.
//!
//! 경로는 이 모듈 한 곳에서만 만든다. 모든 단계(루트 → `<id>` → `images`)가 재분석 지점(정션·심볼릭 링크)이 아니어야 하고,
//! 정규화한 경로가 정규화한 루트 안이어야 한다 — 링크를 따라 MAMData 밖(원본 폴더 포함)에 쓰거나 지우지 않는다.
//! 삭제는 `.trash/` 로 rename 한 뒤 지워 중간 상태를 남기지 않는다(지우지 못한 휴지통은 부팅 시 `sweep_trash`).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::images::ImageId;
use crate::storage::is_same_or_inside;

pub const PLUGIN_DATA_DIR: &str = "plugin-data";
pub const SETTINGS_FILE: &str = "settings.json";
pub const IMAGES_DIR: &str = "images";
pub const TRASH_DIR: &str = ".trash";
/// 호스트 소유 기록 파일 — 플러그인이 한 번이라도 비밀로 선언한 키 이름(append-only). 폴더와 함께만 지워진다
pub const SECRET_KEYS_FILE: &str = ".secret-keys.json";

const MAX_ID_BYTES: usize = 128;
const RESERVED: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

static TRASH_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, thiserror::Error)]
pub enum LayoutError {
    #[error("invalid plugin id")]
    InvalidPluginId,
    #[error("plugin data path is a reparse point")]
    ReparsePoint,
    #[error("plugin data path escapes the data root")]
    Escapes,
    #[error("plugin data I/O error: {0}")]
    Io(#[from] io::Error),
}

/// Windows: `FILE_ATTRIBUTE_REPARSE_POINT`(0x400) — 정션·심볼릭 링크·그 밖의 재분석 지점. 그 외: 심볼릭 링크
pub fn is_reparse_point(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

/// 플러그인 ID 문법 (프로토콜 요청 경로 검사에도 쓴다) — 1..=128 바이트, `[a-z0-9.-]` 만, `..`·선두/끝 `.` 없음,
/// 첫 세그먼트가 예약 장치 이름(CON 등)이 아님
pub fn is_valid_plugin_id(id: &str) -> bool {
    if id.is_empty() || id.len() > MAX_ID_BYTES {
        return false;
    }
    if !id
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
    {
        return false;
    }
    if id.contains("..") || id.starts_with('.') || id.ends_with('.') {
        return false;
    }
    let first = id.split('.').next().unwrap_or("");
    !RESERVED.contains(&first)
}

/// `plugin-data/` 아래 경로 계산·안전 검사·삭제
#[derive(Debug, Clone)]
pub struct PluginDataLayout {
    root: PathBuf,
}

impl PluginDataLayout {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn plugin_dir(&self, id: &str) -> Result<PathBuf, LayoutError> {
        if !is_valid_plugin_id(id) {
            return Err(LayoutError::InvalidPluginId);
        }
        Ok(self.root.join(id))
    }

    pub fn settings_file(&self, id: &str) -> Result<PathBuf, LayoutError> {
        Ok(self.plugin_dir(id)?.join(SETTINGS_FILE))
    }

    pub fn secret_keys_file(&self, id: &str) -> Result<PathBuf, LayoutError> {
        Ok(self.plugin_dir(id)?.join(SECRET_KEYS_FILE))
    }

    pub fn images_dir(&self, id: &str) -> Result<PathBuf, LayoutError> {
        Ok(self.plugin_dir(id)?.join(IMAGES_DIR))
    }

    /// 루트(`plugin-data`) 자체가 재분석 지점(정션·심볼릭)이면 `ReparsePoint` — 루트가 없으면 `Ok`.
    /// 루트가 링크면 정규화 비교(`confine`)는 링크 대상을 루트로 보고 통과시키므로 삭제·정리 경로는 이 검사를 먼저 한다
    pub fn check_root(&self) -> Result<(), LayoutError> {
        match fs::symlink_metadata(&self.root) {
            Ok(meta) if is_reparse_point(&meta) => Err(LayoutError::ReparsePoint),
            Ok(meta) if !meta.is_dir() => Err(LayoutError::Escapes),
            Ok(_) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn image_file(&self, id: &str, image_id: &ImageId) -> Result<PathBuf, LayoutError> {
        Ok(self
            .images_dir(id)?
            .join(format!("{}.webp", image_id.as_str())))
    }

    /// 만들고(`create_dir_all`) 사슬을 검사한다 — 만들기 전에도 한 번 검사해 기존 링크를 따라 만들지 않는다
    pub fn ensure_plugin_dir(&self, id: &str) -> Result<PathBuf, LayoutError> {
        let dir = self.plugin_dir(id)?;
        self.check_chain(id, false)?;
        fs::create_dir_all(&dir)?;
        self.check_chain(id, false)?;
        Ok(dir)
    }

    pub fn ensure_images_dir(&self, id: &str) -> Result<PathBuf, LayoutError> {
        let dir = self.images_dir(id)?;
        self.check_chain(id, true)?;
        fs::create_dir_all(&dir)?;
        self.check_chain(id, true)?;
        Ok(dir)
    }

    /// 있는 단계만 검사한다(생성하지 않음) — 읽기·서빙 경로. 단계 = 루트 → `<id>` → (`images`)
    pub fn check_chain(&self, id: &str, images: bool) -> Result<(), LayoutError> {
        let mut steps = vec![self.root.clone(), self.plugin_dir(id)?];
        if images {
            steps.push(self.images_dir(id)?);
        }
        let mut deepest = None;
        for step in &steps {
            match fs::symlink_metadata(step) {
                Ok(meta) => {
                    if is_reparse_point(&meta) {
                        return Err(LayoutError::ReparsePoint);
                    }
                    if !meta.is_dir() {
                        return Err(LayoutError::Escapes);
                    }
                    deepest = Some(step);
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => break,
                Err(e) => return Err(e.into()),
            }
        }
        // 상위 경로 어딘가가 링크여도(루트의 부모 등) 정규화한 결과가 정규화한 루트 안이면 같은 곳이다
        if let Some(step) = deepest {
            let root_c = fs::canonicalize(&self.root)?;
            if !is_same_or_inside(&fs::canonicalize(step)?, &root_c) {
                return Err(LayoutError::Escapes);
            }
        }
        Ok(())
    }

    /// `<id>` 폴더를 `.trash/<id>-<pid>-<seq>` 로 옮긴 뒤 지운다. 옮기지 못하면 그 자리에서 지운다. 없으면 `Ok`.
    /// 링크(정션·심볼릭)면 링크 자체만 지운다. 옮긴 뒤 삭제가 실패해도 `Ok` — 부팅 시 [`Self::sweep_trash`] 가 다시 지운다.
    pub fn remove_plugin_dir(&self, id: &str) -> io::Result<()> {
        let dir = self.plugin_dir(id).map_err(to_io)?;
        self.refuse_unsafe_root(id)?;
        let meta = match fs::symlink_metadata(&dir) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        if is_reparse_point(&meta) {
            return remove_link(&dir);
        }
        self.confine(&dir)?;
        let trash = self.root.join(TRASH_DIR);
        if let Some(moved) = self.move_to_trash(&dir, &trash, id) {
            if let Err(e) = remove_tree(&moved) {
                tracing::warn!(plugin_id = id, kind = ?e.kind(), "plugin data trash not removed; boot sweep will retry");
            }
            return Ok(());
        }
        remove_tree(&dir)
    }

    /// 부팅 정리 — `.trash/` 의 모든 항목을 지운다(링크는 링크만). 일부가 실패해도 나머지를 지우고 첫 오류를 돌려준다
    pub fn sweep_trash(&self) -> io::Result<()> {
        self.refuse_unsafe_root("")?;
        let trash = self.root.join(TRASH_DIR);
        match fs::symlink_metadata(&trash) {
            Ok(m) if is_reparse_point(&m) => return remove_link(&trash),
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        }
        let mut first_err = None;
        for entry in fs::read_dir(&trash)? {
            let result = entry.and_then(|e| remove_entry(&e.path()));
            if let Err(e) = result {
                first_err.get_or_insert(e);
            }
        }
        let _ = fs::remove_dir(&trash);
        first_err.map_or(Ok(()), Err)
    }

    /// 이미지 파일 하나를 지운다 (없으면 `Ok`, 링크면 링크만). 사슬이 안전하지 않으면 거부한다
    pub fn remove_image_file(&self, id: &str, image_id: &ImageId) -> io::Result<()> {
        self.check_chain(id, true).map_err(to_io)?;
        let path = self.image_file(id, image_id).map_err(to_io)?;
        match fs::symlink_metadata(&path) {
            Ok(m) if is_reparse_point(&m) => remove_link(&path),
            Ok(_) => fs::remove_file(&path),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// 삭제 경로의 첫 관문 — 루트가 링크면 아무것도 지우지 않는다(경고에 경로는 싣지 않는다). `id` 가 비면 플러그인 id 없이 경고
    fn refuse_unsafe_root(&self, id: &str) -> io::Result<()> {
        match self.check_root() {
            Ok(()) => Ok(()),
            Err(LayoutError::Io(e)) => Err(e),
            Err(_) => {
                tracing::warn!(
                    plugin_id = id,
                    "plugin data root is a reparse point or not a folder; nothing was removed"
                );
                Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "plugin data root is not a plain folder",
                ))
            }
        }
    }

    /// 대상이 루트 안(루트 자신 제외)인지 정규화한 경로로 확인한다
    fn confine(&self, target: &Path) -> io::Result<()> {
        let (root_c, target_c) = (fs::canonicalize(&self.root)?, fs::canonicalize(target)?);
        if !is_same_or_inside(&target_c, &root_c) || is_same_or_inside(&root_c, &target_c) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "path is outside the plugin data folder",
            ));
        }
        Ok(())
    }

    fn move_to_trash(&self, dir: &Path, trash: &Path, id: &str) -> Option<PathBuf> {
        match fs::symlink_metadata(trash) {
            Ok(m) if is_reparse_point(&m) || !m.is_dir() => return None,
            Ok(_) => {}
            Err(_) => fs::create_dir_all(trash).ok()?,
        }
        let seq = TRASH_SEQ.fetch_add(1, Ordering::Relaxed);
        let dest = trash.join(format!("{id}-{}-{seq}", std::process::id()));
        fs::rename(dir, &dest).ok()?;
        Some(dest)
    }
}

fn to_io(e: LayoutError) -> io::Error {
    match e {
        LayoutError::Io(e) => e,
        other => io::Error::new(io::ErrorKind::InvalidInput, other.to_string()),
    }
}

/// 링크(정션·심볼릭) 자체만 지운다 — 대상은 건드리지 않는다
fn remove_link(path: &Path) -> io::Result<()> {
    fs::remove_dir(path).or_else(|_| fs::remove_file(path))
}

/// 링크면 링크만, 디렉터리면 통째로(`remove_dir_all` 은 내부 링크를 따라가지 않는다), 파일이면 파일
pub(super) fn remove_entry(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if is_reparse_point(&meta) {
        remove_link(path)
    } else if meta.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

fn remove_tree(path: &Path) -> io::Result<()> {
    match remove_entry(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}
