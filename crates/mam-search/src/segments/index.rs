//! 구간 색인 열기·교체·삭제·commit. `SearchIndex` 와 같은 실패 계약(commit 실패 = 배치 폐기)을 따른다.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard};

use tantivy::collector::TopDocs;
use tantivy::directory::MmapDirectory;
use tantivy::query::TermQuery;
use tantivy::schema::IndexRecordOption;
use tantivy::{Index, IndexReader, IndexWriter, Order, ReloadPolicy, Term, doc};

use super::schema::{SegFields, build_schema, check_or_write_meta};
use super::{SegmentRow, clean_text};
use crate::analyzer;
use crate::error::{Result, SearchError};
use crate::korean;
use crate::retry_dir::{RetryDirectory, RetryPolicy};

/// writer 자원.
#[derive(Clone, Debug)]
pub struct SegmentOptions {
    pub writer_heap_bytes: usize,
    pub writer_threads: usize,
}

impl Default for SegmentOptions {
    fn default() -> Self {
        Self {
            writer_heap_bytes: 100_000_000,
            writer_threads: 2,
        }
    }
}

impl SegmentOptions {
    /// 테스트용 — 자원을 줄인다.
    pub fn small() -> Self {
        Self {
            writer_heap_bytes: 15_000_000,
            writer_threads: 1,
        }
    }
}

/// `replace_asset` 결과.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SegmentUpsert {
    Applied,
    /// 구간이 없는 자산이고 색인에도 그 자산의 문서가 없다 - 아무것도 하지 않았다 (commit 이 필요 없다).
    Unchanged,
    /// 이미 더 높은 revision 의 구간이 색인(또는 commit 대기)돼 있어 무시했다.
    Stale {
        indexed_revision: u64,
    },
}

struct WriterState {
    writer: IndexWriter,
    poisoned: bool,
    /// commit 전 이 배치에서 반영한 asset_id -> revision (0 = 삭제)
    pending: HashMap<u64, u64>,
}

pub struct SegmentIndex {
    pub(crate) reader: IndexReader,
    pub(crate) fields: SegFields,
    state: Mutex<WriterState>,
    /// 시험 전용: 0 이 아니면 다음 commit 이 (writer 를 건드리지 않고) 실패한다.
    fail_commits: AtomicU32,
}

impl SegmentIndex {
    /// 디렉터리의 구간 색인을 열고 없으면 만든다. 쓰기 잠금을 즉시 획득한다. 다른 형식·분석기·스키마 버전이면
    /// `IndexMismatch` (재구축 필요).
    pub fn open_or_create(dir: &Path, options: SegmentOptions) -> Result<Self> {
        korean::ensure_ready()?;
        std::fs::create_dir_all(dir)?;
        check_or_write_meta(dir)?;
        let (schema, fields) = build_schema();
        let mmap = MmapDirectory::open(dir)?;
        let wrapped = RetryDirectory::new(Box::new(mmap), RetryPolicy::default());
        let index = Index::open_or_create(wrapped, schema)?;
        analyzer::register(&index);
        let reader = index
            .reader_builder()
            .reload_policy(ReloadPolicy::Manual)
            .try_into()?;
        let writer = index
            .writer_with_num_threads(options.writer_threads.max(1), options.writer_heap_bytes)?;
        Ok(Self {
            reader,
            fields,
            state: Mutex::new(WriterState {
                writer,
                poisoned: false,
                pending: HashMap::new(),
            }),
            fail_commits: AtomicU32::new(0),
        })
    }

    fn state(&self) -> MutexGuard<'_, WriterState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn ensure_usable(st: &WriterState) -> Result<()> {
        if st.poisoned {
            Err(SearchError::WriterPoisoned)
        } else {
            Ok(())
        }
    }

    fn committed_revision(&self, asset_id: u64) -> Result<Option<u64>> {
        let searcher = self.reader.searcher();
        let q = TermQuery::new(
            Term::from_field_u64(self.fields.asset_id, asset_id),
            IndexRecordOption::Basic,
        );
        let top = searcher.search(
            &q,
            &TopDocs::with_limit(1).order_by_u64_field("revision", Order::Desc),
        )?;
        Ok(top.first().and_then(|(rev, _)| *rev))
    }

    /// `asset_id` 의 구간을 전부 지우고 `rows` 로 교체한다 (자산 단위 - 재전사로 구간이 줄어도 잔존 없음).
    /// **revision 가드**: 이미 색인된 revision 이 더 높으면 아무것도 바꾸지 않는다. 같은 revision 은 멱등 재적용이다.
    /// 빈 텍스트 구간은 색인하지 않는다.
    pub fn replace_asset(
        &self,
        asset_id: u64,
        revision: u64,
        rows: &[SegmentRow],
    ) -> Result<SegmentUpsert> {
        let mut st = self.state();
        Self::ensure_usable(&st)?;
        let known = match st.pending.get(&asset_id) {
            Some(r) => Some(*r),
            None => self.committed_revision(asset_id)?,
        };
        if let Some(indexed_revision) = known.filter(|r| *r > revision) {
            return Ok(SegmentUpsert::Stale { indexed_revision });
        }
        // 색인할 구간이 없고 색인(commit·대기)에도 이 자산의 문서가 없으면 할 일이 없다 - 구간이 없는 이미지·무전사 자산이
        // 배치마다 구간 commit(fsync)·리더 재적재를 일으키지 않게 한다
        let nothing_to_index = rows.iter().all(|r| clean_text(&r.text).is_none());
        if nothing_to_index && known.is_none() {
            return Ok(SegmentUpsert::Unchanged);
        }
        self.replace_unguarded(&mut st, asset_id, revision, rows)?;
        Ok(SegmentUpsert::Applied)
    }

    /// 가드 없이 교체 - **빈 색인을 SQLite 로 재구축**할 때만 쓴다.
    pub fn add_unguarded(&self, asset_id: u64, revision: u64, rows: &[SegmentRow]) -> Result<()> {
        let mut st = self.state();
        Self::ensure_usable(&st)?;
        self.replace_unguarded(&mut st, asset_id, revision, rows)
    }

    fn replace_unguarded(
        &self,
        st: &mut WriterState,
        asset_id: u64,
        revision: u64,
        rows: &[SegmentRow],
    ) -> Result<()> {
        let f = &self.fields;
        st.writer
            .delete_term(Term::from_field_u64(f.asset_id, asset_id));
        for r in rows {
            let Some(text) = clean_text(&r.text) else {
                continue;
            };
            let d = doc!(
                f.asset_id => asset_id,
                f.seq => r.seq,
                f.start_ms => r.start_ms,
                f.end_ms => r.end_ms,
                f.text => text,
                f.revision => revision,
            );
            if let Err(e) = st.writer.add_document(d) {
                Self::discard_batch(st);
                return Err(e.into());
            }
        }
        st.pending.insert(asset_id, revision);
        Ok(())
    }

    /// `asset_id` 의 구간을 모두 삭제한다 (삭제 뒤 같은 배치의 재색인은 어떤 revision 이든 허용).
    /// 지울 문서가 있어 변경했으면 `true` (색인에도 대기 중에도 없으면 아무것도 하지 않고 `false`).
    pub fn delete_asset(&self, asset_id: u64) -> Result<bool> {
        let mut st = self.state();
        Self::ensure_usable(&st)?;
        if !st.pending.contains_key(&asset_id) && self.committed_revision(asset_id)?.is_none() {
            return Ok(false);
        }
        st.writer
            .delete_term(Term::from_field_u64(self.fields.asset_id, asset_id));
        st.pending.insert(asset_id, 0);
        Ok(true)
    }

    fn discard_batch(st: &mut WriterState) {
        st.pending.clear();
        if st.writer.rollback().is_err() {
            st.poisoned = true;
        }
    }

    /// 마지막 commit 이후의 변경을 버린다 (실패한 배치 정리).
    pub fn rollback(&self) {
        let mut st = self.state();
        if !st.poisoned {
            Self::discard_batch(&mut st);
        }
    }

    /// 대기 중인 변경을 commit 하고 검색에 반영한다. `Err` 이면 이번 배치는 버려진 것이다.
    pub fn commit(&self) -> Result<()> {
        let mut st = self.state();
        Self::ensure_usable(&st)?;
        if self
            .fail_commits
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok()
        {
            Self::discard_batch(&mut st);
            return Err(SearchError::Io(std::io::Error::other(
                "injected segment commit failure",
            )));
        }
        if let Err(e) = st.writer.commit() {
            Self::discard_batch(&mut st);
            return Err(e.into());
        }
        self.reader.reload()?;
        st.pending.clear();
        Ok(())
    }

    /// 시험 전용: 다음 `n` 번의 commit 을 실패시킨다.
    #[doc(hidden)]
    pub fn inject_commit_failures(&self, n: u32) {
        self.fail_commits.store(n, Ordering::SeqCst);
    }

    /// 미커밋 변경은 버리고 병합이 끝나기를 기다린 뒤 writer 를 닫는다 (재구축 직후 디렉터리 교체 전).
    pub fn close_waiting_for_merges(self) -> Result<()> {
        let st = self.state.into_inner().unwrap_or_else(|e| e.into_inner());
        if st.poisoned {
            return Err(SearchError::WriterPoisoned);
        }
        st.writer.wait_merging_threads()?;
        Ok(())
    }

    /// commit 된 살아 있는 구간 문서 수.
    pub fn num_docs(&self) -> u64 {
        self.reader.searcher().num_docs()
    }
}
