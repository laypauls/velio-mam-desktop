//! 얼굴 기능의 공유 상태 — DB 풀·경로·인물 대표 벡터 캐시. 실행기(작업 스레드)와 편집 API(command 스레드)가 함께 쓴다.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use mam_db::{DbError, DbPool, Priority};
use rusqlite::Connection;

use super::types::Result;
use crate::SharedClock;

/// 인물 하나의 대표 벡터 — 구성원 벡터의 합. 코사인은 `dot(v, sum) / |sum|`.
#[derive(Debug, Clone)]
pub(crate) struct Centroid {
    pub person_id: i64,
    pub sum: Vec<f32>,
    pub norm: f32,
}

impl Centroid {
    pub fn new(person_id: i64, sum: Vec<f32>) -> Self {
        let norm = norm_of(&sum);
        Self {
            person_id,
            sum,
            norm,
        }
    }

    pub fn cosine(&self, v: &[f32]) -> f32 {
        if self.norm <= 0.0 || self.sum.len() != v.len() {
            return 0.0;
        }
        dot(&self.sum, v) / self.norm
    }

    pub fn add(&mut self, v: &[f32]) {
        for (s, x) in self.sum.iter_mut().zip(v) {
            *s += x;
        }
        self.norm = norm_of(&self.sum);
    }
}

pub(crate) fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

pub(crate) fn norm_of(v: &[f32]) -> f32 {
    dot(v, v).sqrt()
}

pub struct FaceHub {
    pub(crate) pool: Arc<DbPool>,
    pub(crate) clock: SharedClock,
    /// `MAMData` 루트 — 벡터는 `<root>/faces/<model_id>/raw.f16`
    pub(crate) data_root: PathBuf,
    /// `MAMData/cache` — 얼굴 조각은 `<cache>/faces/...`
    pub(crate) cache_root: PathBuf,
    /// 인물 대표 벡터 캐시 (None = 다음 사용 때 DB 에서 읽는다). 편집·삭제가 비운다
    centroids: Mutex<Option<Vec<Centroid>>>,
    /// 벡터 파일 쓰기·삭제를 직렬화한다 (모두 삭제가 쓰는 중인 파일을 지우지 않게)
    pub(crate) file_lock: Mutex<()>,
}

impl FaceHub {
    pub fn new(
        pool: Arc<DbPool>,
        clock: SharedClock,
        data_root: PathBuf,
        cache_root: PathBuf,
    ) -> Arc<Self> {
        Arc::new(Self {
            pool,
            clock,
            data_root,
            cache_root,
            centroids: Mutex::new(None),
            file_lock: Mutex::new(()),
        })
    }

    pub fn pool(&self) -> &Arc<DbPool> {
        &self.pool
    }

    pub(crate) fn write<T: Send + 'static>(
        &self,
        priority: Priority,
        f: impl FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.pool.write(priority, move |c| Ok::<_, DbError>(f(c)))?
    }

    pub(crate) fn read<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        self.pool.read(|c| Ok::<_, DbError>(f(c)))?
    }

    /// 대표 벡터 캐시를 비운다 — 편집·삭제 뒤, 그리고 실패한 쓰기 뒤에 부른다.
    pub fn invalidate_centroids(&self) {
        *self.lock_centroids() = None;
    }

    pub(crate) fn lock_centroids(&self) -> MutexGuard<'_, Option<Vec<Centroid>>> {
        self.centroids.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 캐시가 비었으면 DB 에서 읽어 채운다 (대표 벡터가 있는 인물만).
    pub(crate) fn ensure_centroids(
        &self,
        conn: &Connection,
        guard: &mut Option<Vec<Centroid>>,
    ) -> Result<()> {
        if guard.is_some() {
            return Ok(());
        }
        let mut stmt = conn.prepare(
            "SELECT person_id, centroid FROM persons WHERE centroid IS NOT NULL AND face_count > 0",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?)))?;
        let mut list = Vec::new();
        for row in rows {
            let (id, blob) = row?;
            list.push(Centroid::new(id, super::person::decode_centroid(&blob)));
        }
        *guard = Some(list);
        Ok(())
    }
}

impl FaceHub {
    /// 벡터 파일 루트 (`<MAMData>/faces`)
    pub(crate) fn vectors_root(&self) -> PathBuf {
        super::store::vectors_dir(&self.data_root)
    }
}
