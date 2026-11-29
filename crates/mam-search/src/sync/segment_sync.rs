//! 구간 색인 동기화 — 자산 색인 워커(`SyncWorker`)가 같은 Outbox 배치로 구간 색인도 갱신한다 (ADR-1).
//!
//! - 갱신: 자산 색인이 `Applied` 인 자산만 구간을 자산 단위로 교체하고, 삭제·비활성 자산은 구간을 지운다.
//!   `Stale`·이미 반영된 자산은 구간도 건드리지 않는다 (역전 방지의 정본은 `index_progress('fulltext')`).
//! - **실패 격리**: 구간 쪽 오류는 배치 실패로 올리지 않는다 — 경고 + 구간 rollback + `dirty` + 재구축 표지.
//!   자산 색인 진행률·이벤트 `done` 은 그대로고, 워커가 유휴일 때 `maintain` 이 SQLite 에서 재구축한다.
//! - 재구축 조건: 열기 실패·메타 불일치 / 재구축 표지 / 이번 기동에 자산 색인이 재구축됨 / `dirty` /
//!   색인이 비었는데 SQLite 에 색인 대상 구간이 있음(업데이트 후 첫 기동). 문서 수 비교는 하지 않는다.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};

use rusqlite::Connection;

use super::rebuild::{remove_dir, rename, sibling};
use super::segment_load::{ALL_SEGMENTS_SQL, any_segment, row_of};
use super::{Result, SyncError};
use crate::error::SearchError;
use crate::segments::{
    SegmentHandle, SegmentIndex, SegmentOptions, SegmentRow, SegmentUpsert, clean_text,
};

/// 구간 색인 재구축 사유.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SegmentRebuildReason {
    /// 재구축 표지(`segments.rebuild-requested`)가 있었다 (이전 실행의 구간 쓰기 실패 등).
    Requested,
    /// 형식·분석기·스키마 버전 불일치.
    Mismatch(String),
    /// 열 수 없음 — 메타·세그먼트 손상 등.
    OpenFailed(String),
    /// 이번 기동에서 자산 색인이 재구축됐다 (백업 복원·분석기 버전 상승 연쇄).
    FulltextRebuilt,
    /// 실행 중 구간 쓰기가 실패했다.
    Dirty,
    /// 색인이 비어 있는데 SQLite 에 색인할 구간이 있다 (업데이트 뒤 첫 기동).
    EmptyWithData,
}

#[derive(Clone, Debug)]
pub struct SegmentRebuildReport {
    pub reason: SegmentRebuildReason,
    /// 색인한 구간 문서 수.
    pub docs: u64,
}

/// 자산 색인 워커에 붙는 구간 색인.
pub struct SegmentSync {
    dir: PathBuf,
    options: SegmentOptions,
    handle: SegmentHandle,
    index: Mutex<Option<SegmentIndex>>,
    dirty: AtomicBool,
    /// 연속 재구축 실패 횟수와 다음 시도 가능 시각(UTC ms) - 실패가 계속되면 지수 백오프(5초 -> 최대 10분)로 전체 재구축을 반복하지 않는다
    failures: AtomicU32,
    next_attempt_ms: AtomicI64,
    /// 재구축 시도 횟수 (시험·진단용)
    attempts: AtomicU64,
}

/// 재구축 실패 뒤 첫 재시도까지의 대기와 상한.
const BACKOFF_INITIAL_MS: i64 = 5_000;
const BACKOFF_MAX_MS: i64 = 600_000;

/// `failures` 번째 연속 실패 뒤의 대기 (ms): 5초, 10초, 20초 ... 최대 10분.
fn backoff_ms(failures: u32) -> i64 {
    BACKOFF_INITIAL_MS
        .saturating_mul(1i64 << failures.saturating_sub(1).min(20))
        .min(BACKOFF_MAX_MS)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn marker_path(dir: &Path) -> PathBuf {
    sibling(dir, "rebuild-requested")
}

/// 다음 기동이 구간 색인을 재구축하도록 표지를 남긴다 (멱등).
pub fn request_segments_rebuild(dir: &Path) -> std::io::Result<()> {
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(marker_path(dir), b"")
}

impl SegmentSync {
    fn lock(&self) -> std::sync::MutexGuard<'_, Option<SegmentIndex>> {
        self.index.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 구간 색인을 열고(필요하면 SQLite 에서 재구축) 핸들에 게시한다. 빈 색인은 재구축 여부가 정해질 때까지 게시하지 않는다.
    pub fn open(
        read: &Connection,
        dir: &Path,
        handle: SegmentHandle,
        options: SegmentOptions,
        fulltext_rebuilt: bool,
    ) -> Result<(Self, Option<SegmentRebuildReport>)> {
        let forced = marker_path(dir).is_file();
        let make = |index: Option<SegmentIndex>| Self {
            dir: dir.to_path_buf(),
            options: options.clone(),
            handle: handle.clone(),
            index: Mutex::new(index),
            dirty: AtomicBool::new(false),
            failures: AtomicU32::new(0),
            next_attempt_ms: AtomicI64::new(0),
            attempts: AtomicU64::new(0),
        };
        let (sync, reason) = match SegmentIndex::open_or_create(dir, options.clone()) {
            Ok(index) => {
                let usable_now = index.num_docs() > 0;
                if usable_now {
                    handle.publish(Some(&index));
                }
                let reason = if forced {
                    Some(SegmentRebuildReason::Requested)
                } else if fulltext_rebuilt {
                    Some(SegmentRebuildReason::FulltextRebuilt)
                } else if !usable_now && any_segment(read).unwrap_or(true) {
                    Some(SegmentRebuildReason::EmptyWithData)
                } else {
                    if !usable_now {
                        handle.publish(Some(&index));
                    }
                    None
                };
                (make(Some(index)), reason)
            }
            Err(SearchError::IndexMismatch(m)) => {
                (make(None), Some(SegmentRebuildReason::Mismatch(m)))
            }
            // 열 수 없는 사유(손상·잠금·I/O)는 모두 재구축 대상이다 - 실패해도 세션 동안 붙여 두고 유휴 점검이 다시 시도한다
            Err(e) => (
                make(None),
                Some(SegmentRebuildReason::OpenFailed(e.to_string())),
            ),
        };
        let report = match reason {
            Some(r) => match sync.rebuild(read, r, now_ms()) {
                Ok(report) => Some(report),
                Err(e) => {
                    tracing::warn!(%e, "segment index rebuild failed at startup; it will be retried");
                    None
                }
            },
            None => None,
        };
        Ok((sync, report))
    }

    pub fn handle(&self) -> SegmentHandle {
        self.handle.clone()
    }

    /// commit 된 구간 문서 수 (색인이 없으면 0).
    pub fn num_docs(&self) -> u64 {
        self.lock().as_ref().map_or(0, SegmentIndex::num_docs)
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty.load(Ordering::Relaxed)
    }

    /// 구간 색인이 SQLite 와 어긋났을 수 있다고 표시한다 (재구축 표지도 남겨 재시작 뒤에도 이어진다).
    pub fn mark_dirty(&self) {
        self.dirty.store(true, Ordering::Relaxed);
        if let Err(e) = request_segments_rebuild(&self.dir) {
            tracing::warn!(%e, "cannot write the segments rebuild marker");
        }
    }

    fn with_index<T>(&self, f: impl FnOnce(&SegmentIndex) -> crate::error::Result<T>) -> Result<T> {
        let guard = self.lock();
        let index = guard.as_ref().ok_or(SyncError::IndexUnavailable)?;
        Ok(f(index)?)
    }

    pub fn replace_asset(
        &self,
        asset_id: u64,
        revision: u64,
        rows: &[SegmentRow],
    ) -> Result<SegmentUpsert> {
        self.with_index(|i| i.replace_asset(asset_id, revision, rows))
    }

    /// 지울 문서가 있어 변경했으면 `true`.
    pub fn delete_asset(&self, asset_id: u64) -> Result<bool> {
        self.with_index(|i| i.delete_asset(asset_id))
    }

    pub fn commit(&self) -> Result<()> {
        self.with_index(SegmentIndex::commit)
    }

    pub fn rollback(&self) {
        if let Some(i) = self.lock().as_ref() {
            i.rollback();
        }
    }

    /// 시험 전용: 다음 `n` 번의 구간 commit 을 실패시킨다.
    #[doc(hidden)]
    pub fn inject_commit_failures(&self, n: u32) {
        if let Some(i) = self.lock().as_ref() {
            i.inject_commit_failures(n);
        }
    }

    /// 유휴 점검 — `dirty` 면 SQLite 에서 재구축한다 (현재 시각 기준 [`Self::maintain_at`]).
    pub fn maintain(&self, read: &Connection) -> Result<Option<SegmentRebuildReport>> {
        self.maintain_at(read, now_ms())
    }

    /// 유휴 점검 — `dirty` 이고 다음 시도 시각(`next_attempt_ms`)이 지났을 때만 재구축한다. 실패하면 `dirty`·표지를 유지하고
    /// 연속 실패 횟수에 따라 다음 시도를 늦춘다 (5초 x 2^(실패-1), 최대 10분) - 계속 실패하는 전체 재구축이 Outbox 를 굶기지 않게 한다.
    pub fn maintain_at(
        &self,
        read: &Connection,
        now_ms: i64,
    ) -> Result<Option<SegmentRebuildReport>> {
        if !self.is_dirty() || now_ms < self.next_attempt_ms.load(Ordering::Relaxed) {
            return Ok(None);
        }
        self.rebuild(read, SegmentRebuildReason::Dirty, now_ms)
            .map(Some)
    }

    /// 연속 재구축 실패 횟수.
    pub fn consecutive_failures(&self) -> u32 {
        self.failures.load(Ordering::Relaxed)
    }

    /// 다음 재구축을 시도할 수 있는 시각 (UTC ms, 0 = 바로).
    pub fn next_attempt_ms(&self) -> i64 {
        self.next_attempt_ms.load(Ordering::Relaxed)
    }

    /// 지금까지의 재구축 시도 횟수.
    pub fn rebuild_attempts(&self) -> u64 {
        self.attempts.load(Ordering::Relaxed)
    }

    /// SQLite 의 전사 구간으로 새 폴더에 전부 색인한 뒤 교체한다.
    /// **재구축 표지는 시작할 때 쓰고 성공했을 때만 지운다** - 교체 실패나 앱 종료로 중단돼도 다음 기동이 이어서 재구축한다.
    fn rebuild(
        &self,
        read: &Connection,
        reason: SegmentRebuildReason,
        now_ms: i64,
    ) -> Result<SegmentRebuildReport> {
        self.attempts.fetch_add(1, Ordering::Relaxed);
        self.dirty.store(true, Ordering::Relaxed);
        if let Err(e) = request_segments_rebuild(&self.dir) {
            tracing::warn!(%e, "cannot write the segments rebuild marker");
        }
        match self.rebuild_inner(read) {
            Ok(docs) => {
                self.dirty.store(false, Ordering::Relaxed);
                self.failures.store(0, Ordering::Relaxed);
                self.next_attempt_ms.store(0, Ordering::Relaxed);
                let _ = std::fs::remove_file(marker_path(&self.dir));
                Ok(SegmentRebuildReport { reason, docs })
            }
            Err(e) => {
                let n = self
                    .failures
                    .fetch_add(1, Ordering::Relaxed)
                    .saturating_add(1);
                let delay = backoff_ms(n);
                self.next_attempt_ms
                    .store(now_ms.saturating_add(delay), Ordering::Relaxed);
                Err(e)
            }
        }
    }

    fn rebuild_inner(&self, read: &Connection) -> Result<u64> {
        let tmp = sibling(&self.dir, "rebuild");
        let old = sibling(&self.dir, "old");
        remove_dir(&tmp)?;
        remove_dir(&old)?;
        let docs = match self.build_into(read, &tmp) {
            Ok(d) => d,
            Err(e) => {
                let _ = remove_dir(&tmp);
                return Err(e);
            }
        };
        // 검색을 잠깐 막고 폴더를 교체한 뒤 새 리더를 게시한다 (세대 증가)
        let mut swap = self.handle.begin_swap();
        let mut guard = self.lock();
        let swapped = self.swap_dirs(&mut guard, &tmp, &old);
        swap.publish(guard.as_ref());
        drop(guard);
        drop(swap);
        swapped?;
        let _ = remove_dir(&old); // 실패해도 다음 재구축이 지운다
        Ok(docs)
    }

    fn build_into(&self, read: &Connection, dir: &Path) -> Result<u64> {
        let index = SegmentIndex::open_or_create(dir, self.options.clone())?;
        let snapshot = read.unchecked_transaction()?;
        let mut docs = 0u64;
        {
            let mut stmt = snapshot.prepare(ALL_SEGMENTS_SQL)?;
            let mut rows = stmt.query([])?;
            let mut current: Option<(u64, u64, Vec<SegmentRow>)> = None;
            while let Some(row) = rows.next()? {
                let asset_id = u64::try_from(row.get::<_, i64>(0)?).unwrap_or(0);
                let revision = u64::try_from(row.get::<_, i64>(1)?).unwrap_or(0);
                let seg = row_of(row, 2)?;
                if clean_text(&seg.text).is_some() {
                    docs += 1;
                }
                match &mut current {
                    Some((id, _, segs)) if *id == asset_id => segs.push(seg),
                    _ => {
                        if let Some((id, rev, segs)) = current.take() {
                            index.add_unguarded(id, rev, &segs)?;
                        }
                        current = Some((asset_id, revision, vec![seg]));
                    }
                }
            }
            if let Some((id, rev, segs)) = current.take() {
                index.add_unguarded(id, rev, &segs)?;
            }
        }
        snapshot.commit()?;
        index.commit()?;
        index.close_waiting_for_merges()?;
        Ok(docs)
    }

    /// 기존 색인의 mmap·잠금을 풀고 `<dir>` 를 `<dir>.old` 로, 새 폴더를 `<dir>` 로 옮긴 뒤 다시 연다.
    fn swap_dirs(&self, slot: &mut Option<SegmentIndex>, tmp: &Path, old: &Path) -> Result<()> {
        *slot = None;
        let reopen = |slot: &mut Option<SegmentIndex>| {
            *slot = SegmentIndex::open_or_create(&self.dir, self.options.clone()).ok();
        };
        if self.dir.exists()
            && let Err(e) = rename(&self.dir, old)
        {
            reopen(slot);
            let _ = remove_dir(tmp);
            return Err(e.into());
        }
        if let Err(e) = rename(tmp, &self.dir) {
            if old.exists() {
                let _ = rename(old, &self.dir);
            }
            reopen(slot);
            let _ = remove_dir(tmp);
            return Err(e.into());
        }
        *slot = Some(SegmentIndex::open_or_create(
            &self.dir,
            self.options.clone(),
        )?);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn t_moment_23_backoff_doubles_from_5s_and_caps_at_10_minutes_without_overflow() {
        assert_eq!(backoff_ms(1), 5_000);
        assert_eq!(backoff_ms(2), 10_000);
        assert_eq!(backoff_ms(3), 20_000);
        assert_eq!(backoff_ms(7), 320_000);
        assert_eq!(backoff_ms(8), 600_000);
        assert_eq!(backoff_ms(1_000), 600_000);
        assert_eq!(backoff_ms(0), 5_000);
        assert_eq!(backoff_ms(u32::MAX), 600_000);
    }
}
