//! 이미지 저장 오케스트레이션 — 허용 원천에서 받아 재인코딩해 `plugin-data/<id>/images/<image_id>.webp` 로 저장하고
//! `plugin_images` 행을 기록한다. 블로킹 호출 — 작업 스레드에서만 부른다.
//!
//! 원본 바이트는 재인코딩 뒤 버리고 디스크에 쓰지 않는다. 로그에는 `plugin_id` 외에 URL·식별자·경로·바이트를 남기지 않는다.

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

use mam_db::plugin_images::{self as db_images, NewImage};
use mam_db::plugin_settings::{self, INSTALLED};
use mam_db::{DbPool, Priority};
use mam_media::image_sanitize::{SanitizeError, sanitize_to_webp};

use super::fetch::{FetchError, ImageFetcher};
use super::reconcile::{delete_missing_rows, load_rows, scan_and_remove_files};
use super::source::ImageSourceRegistry;
use super::{ImageId, quota};
use crate::SharedClock;
use crate::plugin_files::layout::{LayoutError, PluginDataLayout};

const DB_WRITE_WAIT: Duration = Duration::from_secs(5);
const DB_READ_WAIT: Duration = Duration::from_secs(5);
const GATE_WAIT: Duration = Duration::from_secs(120);
static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// 한도 — 기본값은 설계 값(5 MiB·4096·512 MiB·2만 개·30초·동시 디코드 2)
#[derive(Debug, Clone)]
pub struct ImageLimits {
    pub max_download_bytes: u64,
    pub max_dim: u32,
    pub quota_bytes: u64,
    pub max_files: u32,
    pub fetch_timeout: Duration,
    pub decode_concurrency: usize,
}

impl Default for ImageLimits {
    fn default() -> Self {
        Self {
            max_download_bytes: 5 * 1024 * 1024,
            max_dim: 4096,
            quota_bytes: 512 * 1024 * 1024,
            max_files: 20_000,
            fetch_timeout: Duration::from_secs(30),
            decode_concurrency: 2,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredImage {
    pub image_id: ImageId,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum ImageError {
    #[error("unknown image source")]
    UnknownSource,
    #[error("invalid image reference")]
    InvalidRef,
    #[error("offline")]
    Offline,
    #[error("image download timed out")]
    Timeout,
    #[error("image server returned status {0}")]
    HttpStatus(u16),
    #[error("image server redirected")]
    Redirect,
    #[error("image is too large")]
    TooLarge,
    #[error("unsupported image format")]
    UnsupportedFormat,
    #[error("image dimensions are too large")]
    DimensionsTooLarge,
    #[error("image could not be decoded")]
    Decode,
    #[error("image could not be encoded")]
    Encode,
    #[error("plugin is not installed")]
    NotInstalled,
    #[error("unsafe plugin data path")]
    UnsafePath,
    #[error("image pipeline is busy")]
    Busy,
    #[error("plugin image I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("plugin image database error: {0}")]
    Db(String),
}

impl From<mam_db::PoolError> for ImageError {
    fn from(e: mam_db::PoolError) -> Self {
        Self::Db(e.to_string())
    }
}

impl From<rusqlite::Error> for ImageError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Db(e.to_string())
    }
}

fn layout_err(e: LayoutError) -> ImageError {
    match e {
        LayoutError::Io(e) => ImageError::Io(e),
        _ => ImageError::UnsafePath,
    }
}

/// 동시 디코드 상한 — 계수기 + Condvar
struct DecodeGate {
    running: Mutex<usize>,
    freed: Condvar,
    max: usize,
}

struct GateGuard<'a>(&'a DecodeGate);

impl DecodeGate {
    fn new(max: usize) -> Self {
        Self {
            running: Mutex::new(0),
            freed: Condvar::new(),
            max: max.max(1),
        }
    }

    fn acquire(&self, wait: Duration) -> Option<GateGuard<'_>> {
        let deadline = Instant::now() + wait;
        let mut n = self.running.lock().unwrap_or_else(|p| p.into_inner());
        while *n >= self.max {
            let remain = deadline.saturating_duration_since(Instant::now());
            if remain.is_zero() {
                return None;
            }
            n = self
                .freed
                .wait_timeout(n, remain)
                .unwrap_or_else(|p| p.into_inner())
                .0;
        }
        *n += 1;
        Some(GateGuard(self))
    }
}

impl Drop for GateGuard<'_> {
    fn drop(&mut self) {
        *self.0.running.lock().unwrap_or_else(|p| p.into_inner()) -= 1;
        self.0.freed.notify_one();
    }
}

/// 트랜잭션 결과 — 커밋 뒤 지울 파일 목록과 반환할 이미지
struct Committed {
    stored: StoredImage,
    to_delete: Vec<ImageId>,
}

pub struct PluginImageStore {
    pool: Arc<DbPool>,
    clock: SharedClock,
    layout: PluginDataLayout,
    sources: ImageSourceRegistry,
    fetcher: Arc<dyn ImageFetcher>,
    limits: ImageLimits,
    gate: DecodeGate,
    /// 플러그인별 잠금 — 같은 플러그인의 "파일 쓰기 → 행 기록"과 정리가 겹치지 않게 한다 (다른 플러그인은 막지 않는다).
    /// 맵 잠금은 항목을 꺼내는 동안만 쥔다
    plugins: Mutex<HashMap<String, Arc<PluginSlot>>>,
    /// 시험 전용 — 정리가 폴더를 훑기 직전에 부른다 (이 시점에 DB 쓰기 연결을 쥐고 있지 않음을 확인하는 데 쓴다)
    scan_hook: Option<Arc<dyn Fn() + Send + Sync>>,
}

/// 플러그인 하나의 잠금 — 값은 "이 프로세스에서 정리를 마쳤는가"
struct PluginSlot {
    reconciled: Mutex<bool>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl PluginImageStore {
    pub fn new(
        pool: Arc<DbPool>,
        clock: SharedClock,
        layout: PluginDataLayout,
        fetcher: Arc<dyn ImageFetcher>,
        limits: ImageLimits,
    ) -> Self {
        let gate = DecodeGate::new(limits.decode_concurrency);
        Self {
            pool,
            clock,
            layout,
            sources: ImageSourceRegistry::default(),
            fetcher,
            limits,
            gate,
            plugins: Mutex::new(HashMap::new()),
            scan_hook: None,
        }
    }

    /// 시험 전용 — 정리의 폴더 훑기 직전 훅
    #[doc(hidden)]
    #[must_use]
    pub fn with_scan_hook(mut self, hook: impl Fn() + Send + Sync + 'static) -> Self {
        self.scan_hook = Some(Arc::new(hook));
        self
    }

    fn plugin_slot(&self, plugin_id: &str) -> Arc<PluginSlot> {
        Arc::clone(
            lock(&self.plugins)
                .entry(plugin_id.to_owned())
                .or_insert_with(|| {
                    Arc::new(PluginSlot {
                        reconciled: Mutex::new(false),
                    })
                }),
        )
    }

    pub fn sources(&self) -> &ImageSourceRegistry {
        &self.sources
    }

    pub fn layout(&self) -> &PluginDataLayout {
        &self.layout
    }

    /// 받아서 저장한다 (이미 있으면 받지 않고 바로 반환). 블로킹 — 작업 스레드에서만
    pub fn fetch_and_store(
        &self,
        plugin_id: &str,
        source: &str,
        source_ref: &str,
    ) -> Result<StoredImage, ImageError> {
        self.layout
            .plugin_dir(plugin_id)
            .map_err(|_| ImageError::UnsafePath)?;
        self.reconcile_once(plugin_id);
        let src = self.sources.get(source).ok_or(ImageError::UnknownSource)?;
        if let Some(found) = self.lookup(plugin_id, source, source_ref)? {
            return Ok(found);
        }
        let url = src
            .resolve(source_ref)
            .map_err(|_| ImageError::InvalidRef)?;

        let sanitized = {
            let _slot = self.gate.acquire(GATE_WAIT).ok_or(ImageError::Busy)?;
            let bytes = self
                .fetcher
                .get(
                    &url,
                    self.limits.max_download_bytes,
                    self.limits.fetch_timeout,
                )
                .map_err(|e| match e {
                    FetchError::Offline => ImageError::Offline,
                    FetchError::Timeout => ImageError::Timeout,
                    FetchError::Status(c) => ImageError::HttpStatus(c),
                    FetchError::Redirect => ImageError::Redirect,
                    FetchError::TooLarge => ImageError::TooLarge,
                    FetchError::Other => {
                        ImageError::Io(std::io::Error::other("image download failed"))
                    }
                })?;
            if bytes.len() as u64 > self.limits.max_download_bytes {
                return Err(ImageError::TooLarge);
            }
            sanitize_to_webp(&bytes, self.limits.max_dim).map_err(|e| match e {
                SanitizeError::UnsupportedFormat => ImageError::UnsupportedFormat,
                SanitizeError::TooLarge { .. } => ImageError::DimensionsTooLarge,
                SanitizeError::Decode => ImageError::Decode,
                SanitizeError::Encode => ImageError::Encode,
            })?
            // 원본 바이트는 여기서 버린다
        };
        let image_id = ImageId::from_webp(&sanitized.webp);
        // 파일 쓰기 ~ 행 기록 구간은 같은 플러그인의 정리와 겹치지 않는다 (쓰는 파일이 "행 없는 파일"로 지워지지 않게)
        let slot = self.plugin_slot(plugin_id);
        let _write_guard = lock(&slot.reconciled);
        self.write_file(plugin_id, &image_id, &sanitized.webp)?;

        let committed = self.commit_row(
            plugin_id,
            source,
            source_ref,
            &image_id,
            sanitized.webp.len() as u64,
            (sanitized.width, sanitized.height),
        );
        match committed {
            Ok(c) => {
                for old in &c.to_delete {
                    if let Err(e) = self.layout.remove_image_file(plugin_id, old) {
                        tracing::warn!(plugin_id, kind = ?e.kind(), "replaced plugin image file not removed");
                    }
                }
                Ok(c.stored)
            }
            Err(e) => {
                self.discard_unreferenced(plugin_id, &image_id);
                Err(e)
            }
        }
    }

    /// 이미지를 지운다 — 플러그인 잠금 안에서 행 삭제 트랜잭션 → 커밋 뒤 confined 파일 삭제 (정리·철회·캐시 비우기용).
    /// 행이 이미 지워져 있어도(호출자가 같은 트랜잭션에서 지운 경우) 파일은 지운다. 지운 파일 수(없던 파일은 세지 않음)를 돌려준다.
    /// 같은 `image_id` 를 동시에 새로 받는 쓰기가 있으면 그 잠금과 겹치지 않는다(받는 쪽은 잠금 안에서 파일·행을 기록한다)
    pub fn remove_images(&self, plugin_id: &str, ids: &[ImageId]) -> Result<usize, ImageError> {
        self.layout
            .plugin_dir(plugin_id)
            .map_err(|_| ImageError::UnsafePath)?;
        if ids.is_empty() {
            return Ok(0);
        }
        let slot = self.plugin_slot(plugin_id);
        let _guard = lock(&slot.reconciled);
        let (pid, owned) = (plugin_id.to_owned(), ids.to_vec());
        self.pool
            .write_until(Priority::Low, Instant::now() + DB_WRITE_WAIT, move |conn| {
                let tx = conn.transaction()?;
                if let Some(plugin_ref) = mam_db::plugin_registry::lookup(&tx, &pid)? {
                    for id in &owned {
                        db_images::delete(&tx, plugin_ref, id.as_str())?;
                    }
                }
                tx.commit()?;
                Ok(())
            })?;
        let mut removed = 0;
        for id in ids {
            let existed = self
                .layout
                .image_file(plugin_id, id)
                .ok()
                .is_some_and(|p| fs::symlink_metadata(p).is_ok());
            match self.layout.remove_image_file(plugin_id, id) {
                Ok(()) => removed += usize::from(existed),
                Err(e) => {
                    tracing::warn!(plugin_id, kind = ?e.kind(), "plugin image file not removed")
                }
            }
        }
        Ok(removed)
    }

    /// 행과 파일(일반 파일, 저장 크기와 같음)이 모두 있는가 — `image_id` 로 확인한다(`find_by_source` 에 기대지 않는다)
    pub fn contains_image(&self, plugin_id: &str, image_id: &ImageId) -> Result<bool, ImageError> {
        self.layout
            .plugin_dir(plugin_id)
            .map_err(|_| ImageError::UnsafePath)?;
        let row = self
            .pool
            .read_until(Instant::now() + DB_READ_WAIT, |conn| {
                let Some(plugin_ref) = mam_db::plugin_registry::lookup(conn, plugin_id)? else {
                    return Ok(None);
                };
                Ok(db_images::find_by_id(conn, plugin_ref, image_id.as_str())?)
            })?;
        let Some(row) = row else { return Ok(false) };
        if self.layout.check_chain(plugin_id, true).is_err() {
            return Err(ImageError::UnsafePath);
        }
        let path = self
            .layout
            .image_file(plugin_id, image_id)
            .map_err(layout_err)?;
        Ok(fs::symlink_metadata(&path).is_ok_and(|m| {
            m.is_file() && !crate::plugin_files::is_reparse_point(&m) && m.len() == row.bytes
        }))
    }

    /// 받지 않고 DB·파일만 본다 — 행과 파일(일반 파일, 저장 크기와 같음)이 모두 있을 때만 `Some`
    pub fn lookup(
        &self,
        plugin_id: &str,
        source: &str,
        source_ref: &str,
    ) -> Result<Option<StoredImage>, ImageError> {
        self.layout
            .plugin_dir(plugin_id)
            .map_err(|_| ImageError::UnsafePath)?;
        let row = self
            .pool
            .read_until(Instant::now() + DB_READ_WAIT, |conn| {
                let Some(plugin_ref) = mam_db::plugin_registry::lookup(conn, plugin_id)? else {
                    return Ok(None);
                };
                Ok(db_images::find_by_source(
                    conn, plugin_ref, source, source_ref,
                )?)
            })?;
        let Some(row) = row else { return Ok(None) };
        let Some(image_id) = ImageId::parse(&row.image_id) else {
            return Ok(None);
        };
        if self.layout.check_chain(plugin_id, true).is_err() {
            return Err(ImageError::UnsafePath);
        }
        let path = self
            .layout
            .image_file(plugin_id, &image_id)
            .map_err(layout_err)?;
        let intact = fs::symlink_metadata(&path).is_ok_and(|m| {
            m.is_file() && !crate::plugin_files::is_reparse_point(&m) && m.len() == row.bytes
        });
        Ok(intact.then_some(StoredImage {
            image_id,
            width: row.width,
            height: row.height,
            bytes: row.bytes,
        }))
    }

    /// `(총 바이트, 파일 수)` — 레지스트리 행이 없으면 `(0, 0)`
    pub fn usage(&self, plugin_id: &str) -> Result<(u64, u32), ImageError> {
        Ok(self
            .pool
            .read_until(
                Instant::now() + DB_READ_WAIT,
                |conn| match mam_db::plugin_registry::lookup(conn, plugin_id)? {
                    Some(plugin_ref) => Ok(db_images::usage(conn, plugin_ref)?),
                    None => Ok((0, 0)),
                },
            )?)
    }

    /// 플러그인별 첫 호출에서 한 번 — 임시 파일·고아 파일·고아 행 정리. 실패하면 경고만 하고 다음 호출에서 다시 시도한다.
    /// 플러그인별 잠금 아래에서 돈다 — 같은 플러그인의 쓰기 구간만 기다리고 다른 플러그인·DB 쓰기 연결은 막지 않는다
    fn reconcile_once(&self, plugin_id: &str) {
        let slot = self.plugin_slot(plugin_id);
        let mut reconciled = lock(&slot.reconciled);
        if *reconciled {
            return;
        }
        match self.reconcile_locked(plugin_id) {
            Ok(()) => *reconciled = true,
            Err(e) => tracing::warn!(plugin_id, error = %e, "plugin image reconcile failed"),
        }
    }

    /// ① 행 읽기(읽기 연결) → ② 폴더 훑기·파일 삭제(DB 없이) → ③ 파일 없는 행 삭제(짧은 쓰기 트랜잭션)
    fn reconcile_locked(&self, plugin_id: &str) -> Result<(), ImageError> {
        let id = plugin_id.to_owned();
        let snapshot = self
            .pool
            .read_until(Instant::now() + DB_READ_WAIT, move |conn| {
                Ok(load_rows(conn, &id))
            })??;
        if let Some(hook) = &self.scan_hook {
            hook();
        }
        let scan = scan_and_remove_files(
            &self.layout,
            plugin_id,
            &snapshot.row_ids,
            SystemTime::now(),
        )?;
        let has_missing = snapshot.plugin_ref.is_some()
            && !scan.truncated
            && snapshot.row_ids.iter().any(|i| !scan.present.contains(i));
        if has_missing {
            self.pool.write_until(
                Priority::Low,
                Instant::now() + DB_WRITE_WAIT,
                move |conn| {
                    let tx = conn.transaction()?;
                    let res = delete_missing_rows(&tx, &snapshot, &scan);
                    if res.is_ok() {
                        tx.commit()?;
                    }
                    Ok(res)
                },
            )??;
        }
        Ok(())
    }

    /// 임시 파일 → 같은 폴더의 `<image_id>.webp` (내용 주소 — 같은 내용이 이미 있으면 임시 파일만 지운다)
    fn write_file(
        &self,
        plugin_id: &str,
        image_id: &ImageId,
        webp: &[u8],
    ) -> Result<(), ImageError> {
        let dir = self
            .layout
            .ensure_images_dir(plugin_id)
            .map_err(layout_err)?;
        let dest = self
            .layout
            .image_file(plugin_id, image_id)
            .map_err(layout_err)?;
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = dir.join(format!(".{image_id}.{}.{seq}.tmp", std::process::id()));
        let written = (|| -> std::io::Result<()> {
            let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
            f.write_all(webp)?;
            f.sync_data()
        })();
        if let Err(e) = written {
            let _ = fs::remove_file(&tmp);
            return Err(e.into());
        }
        let same = fs::symlink_metadata(&dest).is_ok_and(|m| {
            m.is_file()
                && !crate::plugin_files::is_reparse_point(&m)
                && m.len() == webp.len() as u64
        });
        if same {
            let _ = fs::remove_file(&tmp);
            return Ok(());
        }
        fs::rename(&tmp, &dest).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            ImageError::Io(e)
        })
    }

    /// 9단계 — 한 트랜잭션: 설치 확인 → 레지스트리 ensure → 옛 행 교체 → 같은 이미지 재사용 → 용량 → 삽입
    fn commit_row(
        &self,
        plugin_id: &str,
        source: &str,
        source_ref: &str,
        image_id: &ImageId,
        bytes: u64,
        (width, height): (u32, u32),
    ) -> Result<Committed, ImageError> {
        let now = self.clock.now_ms();
        let (pid, src, sref, iid) = (
            plugin_id.to_owned(),
            source.to_owned(),
            source_ref.to_owned(),
            image_id.clone(),
        );
        let limits = self.limits.clone();
        self.pool
            .write_until(Priority::Low, Instant::now() + DB_WRITE_WAIT, move |conn| {
                let tx = conn.transaction()?;
                let res = (|| -> Result<Committed, ImageError> {
                    if plugin_settings::get(&tx, INSTALLED, &pid)?.is_none() {
                        return Err(ImageError::NotInstalled);
                    }
                    let plugin_ref =
                        mam_db::plugin_registry::ensure(&tx, &pid).map_err(|e| match e {
                            plugin_settings::PutError::Db(e) => ImageError::Db(e.to_string()),
                            plugin_settings::PutError::Id(_) => ImageError::UnsafePath,
                        })?;
                    let mut to_delete = Vec::new();
                    // 같은 원천 식별자의 옛 행이 다른 내용이면 교체
                    if let Some(old) = db_images::find_by_source(&tx, plugin_ref, &src, &sref)?
                        && old.image_id != iid.as_str()
                    {
                        db_images::delete(&tx, plugin_ref, &old.image_id)?;
                        to_delete.extend(ImageId::parse(&old.image_id));
                    }
                    // 같은 바이트가 이미 있으면(다른 식별자) 그 행을 돌려준다 — 새 행 없음.
                    // 규칙(ADR-B4, 행 모델은 바꾸지 않는다): 같은 바이트의 두 번째 `source_ref` 는 행을 만들지 않는다 —
                    // `find_by_source` 는 첫 식별자로만 찾으므로, 호출자는 반환된 `image_id` 를 기억해야 한다
                    // (TMDB: `tmdb_cache.poster_image_id`). 기억한 `image_id` 로는 `contains_image` 로 행·파일을 확인한다
                    if let Some(existing) = db_images::find_by_id(&tx, plugin_ref, iid.as_str())? {
                        return Ok(Committed {
                            stored: StoredImage {
                                image_id: iid.clone(),
                                width: existing.width,
                                height: existing.height,
                                bytes: existing.bytes,
                            },
                            to_delete,
                        });
                    }
                    to_delete.extend(quota::make_room(&tx, plugin_ref, &iid, bytes, &limits)?);
                    db_images::insert(
                        &tx,
                        plugin_ref,
                        &NewImage {
                            image_id: iid.as_str(),
                            source: &src,
                            source_ref: &sref,
                            bytes,
                            width,
                            height,
                            fetched_at: now,
                        },
                    )?;
                    Ok(Committed {
                        stored: StoredImage {
                            image_id: iid.clone(),
                            width,
                            height,
                            bytes,
                        },
                        to_delete,
                    })
                })();
                // 오류면 tx 를 커밋하지 않고 버려 롤백한다
                match res {
                    Ok(c) => {
                        tx.commit()?;
                        Ok(Ok(c))
                    }
                    Err(e) => Ok(Err(e)),
                }
            })?
    }

    /// 11단계 — 행이 이 `image_id` 를 참조하지 않을 때만 방금 쓴 파일을 지운다 (참조를 확인할 수 없으면 reconcile 에 맡긴다)
    fn discard_unreferenced(&self, plugin_id: &str, image_id: &ImageId) {
        let referenced = self.pool.read_until(Instant::now() + DB_READ_WAIT, |conn| {
            match mam_db::plugin_registry::lookup(conn, plugin_id)? {
                Some(r) => Ok(db_images::find_by_id(conn, r, image_id.as_str())?.is_some()),
                None => Ok(false),
            }
        });
        if matches!(referenced, Ok(false))
            && let Err(e) = self.layout.remove_image_file(plugin_id, image_id)
        {
            tracing::warn!(plugin_id, kind = ?e.kind(), "unreferenced plugin image file not removed");
        }
    }
}
