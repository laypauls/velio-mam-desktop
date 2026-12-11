//! 한 배치 안의 구간 쓰기 묶음 + `SyncWorker` 연결 지점 (`attach_segments`·`maintain_segments`).

use std::path::Path;

use rusqlite::Connection;

use super::Result;
use super::segment_sync::{SegmentRebuildReport, SegmentSync};
use super::worker::SyncWorker;
use crate::segments::{SegmentHandle, SegmentOptions, SegmentRow, SegmentUpsert};

/// 한 배치 안의 구간 쓰기 묶음 — 오류를 삼켜 `failed` 로 표시한다 (자산 색인 배치를 실패시키지 않는다).
pub(super) struct SegmentBatch<'a> {
    sync: Option<&'a SegmentSync>,
    touched: bool,
    failed: bool,
}

impl<'a> SegmentBatch<'a> {
    pub(super) fn new(sync: Option<&'a SegmentSync>) -> Self {
        Self {
            sync,
            touched: false,
            failed: false,
        }
    }

    /// `f` 가 `true`(색인을 실제로 바꿨다)를 돌려줄 때만 commit 대상(`touched`)이 된다.
    fn run(&mut self, f: impl FnOnce(&SegmentSync) -> Result<bool>) {
        let Some(sync) = self.sync else { return };
        if self.failed {
            return;
        }
        match f(sync) {
            Ok(changed) => self.touched |= changed,
            Err(e) => self.fail(&e.to_string()),
        }
    }

    fn fail(&mut self, why: &str) {
        let Some(sync) = self.sync else { return };
        tracing::warn!(error = %why, "segment index update failed; it will be rebuilt from SQLite");
        sync.rollback();
        sync.mark_dirty();
        self.failed = true;
    }

    pub(super) fn replace(&mut self, asset_id: u64, revision: u64, rows: Option<&Vec<SegmentRow>>) {
        let rows = rows.map_or(&[][..], Vec::as_slice);
        self.run(|s| {
            s.replace_asset(asset_id, revision, rows)
                .map(|r| r == SegmentUpsert::Applied)
        });
    }

    pub(super) fn delete(&mut self, asset_id: u64) {
        self.run(|s| s.delete_asset(asset_id));
    }

    /// 자산 색인 배치가 성공했으면 구간을 commit 하고, 실패했으면 버린다.
    pub(super) fn finish(mut self, asset_batch_ok: bool) {
        let Some(sync) = self.sync else { return };
        if self.failed || !self.touched {
            return;
        }
        if !asset_batch_ok {
            sync.rollback();
            return;
        }
        if let Err(e) = sync.commit() {
            self.fail(&e.to_string());
        }
    }

    /// 배치를 중단한다 (자산 색인 writer 가 poisoned 등) — 대기 중인 구간 변경을 버린다.
    pub(super) fn abandon(self) {
        if let (Some(sync), true) = (self.sync, self.touched && !self.failed) {
            sync.rollback();
        }
    }
}

impl SyncWorker {
    /// 구간 색인을 열어 이 워커에 붙인다 (필요하면 SQLite 에서 재구축). `fulltext_rebuilt` = 이번 기동에서 자산 색인이 재구축됐는가.
    pub fn attach_segments(
        &mut self,
        read: &Connection,
        dir: &Path,
        handle: SegmentHandle,
        options: SegmentOptions,
        fulltext_rebuilt: bool,
    ) -> Result<Option<SegmentRebuildReport>> {
        let (sync, report) = SegmentSync::open(read, dir, handle, options, fulltext_rebuilt)?;
        self.segments = Some(sync);
        Ok(report)
    }

    /// 붙어 있는 구간 색인 (없으면 `None`).
    pub fn segments(&self) -> Option<&SegmentSync> {
        self.segments.as_ref()
    }

    /// 유휴 점검 — 구간 색인이 `dirty` 면 재구축한다.
    pub fn maintain_segments(&self, read: &Connection) -> Result<Option<SegmentRebuildReport>> {
        match &self.segments {
            Some(s) => s.maintain(read),
            None => Ok(None),
        }
    }
}
