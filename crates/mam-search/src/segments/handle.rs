//! 구간 검색용 공유 핸들 — `SearchHandle` 과 같은 구조(RwLock + 세대 + 교체 잠금)다.
//! 재구축이 디렉터리를 교체하는 짧은 구간에만 검색을 막고, 교체 뒤 새 리더로 바꾸며 세대를 올린다.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use tantivy::IndexReader;

use super::index::SegmentIndex;
use super::schema::SegFields;

pub(crate) struct Live {
    pub reader: IndexReader,
    pub fields: SegFields,
}

pub(crate) struct Slot {
    pub live: Option<Live>,
    pub generation: u64,
}

impl Slot {
    fn publish(&mut self, index: Option<&SegmentIndex>) {
        self.live = index.map(|i| Live {
            reader: i.reader.clone(),
            fields: i.fields,
        });
        self.generation += 1;
    }
}

/// 재구축이 디렉터리를 교체하는 동안 쥐는 쓰기 잠금.
pub(crate) struct SwapGuard<'a>(RwLockWriteGuard<'a, Slot>);

impl SwapGuard<'_> {
    pub(crate) fn publish(&mut self, index: Option<&SegmentIndex>) {
        self.0.publish(index);
    }
}

/// 복제 가능한 구간 검색 핸들.
#[derive(Clone)]
pub struct SegmentHandle {
    inner: Arc<RwLock<Slot>>,
}

impl Default for SegmentHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl SegmentHandle {
    pub fn new() -> Self {
        // 세대는 프로세스 사이에서도 겹치지 않게 시작 시각(ms)에서 시작한다 (옛 커서가 새 색인에 맞는 것을 막는다)
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(1, |d| d.as_millis() as u64);
        let seed = (now_ms << 20) | (COUNTER.fetch_add(1, Ordering::Relaxed) & 0xf_ffff);
        Self {
            inner: Arc::new(RwLock::new(Slot {
                live: None,
                generation: seed,
            })),
        }
    }

    /// 이미 연 색인을 직접 검색하는 핸들 (시험·도구용).
    pub fn for_index(index: &SegmentIndex) -> Self {
        let h = Self::new();
        h.publish(Some(index));
        h
    }

    pub(crate) fn read(&self) -> RwLockReadGuard<'_, Slot> {
        self.inner.read().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn publish(&self, index: Option<&SegmentIndex>) {
        self.inner
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .publish(index);
    }

    /// 검색을 막고 리더를 놓는다 (진행 중인 검색이 끝나기를 기다린다).
    pub(crate) fn begin_swap(&self) -> SwapGuard<'_> {
        let mut g = self.inner.write().unwrap_or_else(|e| e.into_inner());
        g.live = None;
        SwapGuard(g)
    }

    /// 현재 세대. 재구축·교체마다 올라간다 (페이지 커서가 이 값에 묶인다).
    pub fn generation(&self) -> u64 {
        self.read().generation
    }

    /// 검색할 색인이 있는가 (최초 구축 전·재구축 교체 실패 시 false).
    pub fn is_ready(&self) -> bool {
        self.read().live.is_some()
    }
}
