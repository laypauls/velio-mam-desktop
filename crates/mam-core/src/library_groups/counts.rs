//! 폴더별 자산 수 캐시 (명세 §3.2) — 한 폴더가 여러 그룹에 연결돼 있어도 한 번만 센다.
//!
//! 키 = 폴더 범위, 도장 = `(MAX(search_outbox.event_id), 숨김 폴더 id 목록 해시)`. 위치 추가·삭제·presence 변화는 outbox 이벤트를
//! 남기므로 도장이 바뀌면 다시 센다 (`plugin_struct::cache::fingerprint` 와 같은 근거). 캐시는 결과를 바꾸지 않는다.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Mutex;

use rusqlite::Connection;

use super::ranges::FolderRange;
use super::store::FOLDER_COUNT_SQL;

/// 보관 상한 — 넘으면 비운다 (관리 폴더는 수십 개라 평소에는 닿지 않는다)
const MAX_ENTRIES: usize = 1024;

/// `(MAX(outbox event_id), 숨김 폴더 목록 해시)`
pub(super) type Stamp = (i64, u64);

#[derive(Default)]
pub(super) struct FolderCounts {
    map: Mutex<HashMap<FolderRange, (Stamp, i64)>>,
}

/// 지금의 도장 — PK 인덱스 끝 조회 + 숨김 폴더 목록 (1ms 미만)
pub(super) fn stamp(conn: &Connection) -> rusqlite::Result<Stamp> {
    let outbox: i64 = conn
        .prepare_cached("SELECT COALESCE(MAX(event_id), 0) FROM search_outbox")?
        .query_row([], |r| r.get(0))?;
    let hidden: Vec<i64> = conn
        .prepare_cached(
            "SELECT folder_id FROM managed_folders WHERE hidden = 1 ORDER BY folder_id",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let mut h = DefaultHasher::new();
    hidden.hash(&mut h);
    Ok((outbox, h.finish()))
}

impl FolderCounts {
    /// 폴더 하나의 자산 수 — 도장이 같으면 캐시
    pub(super) fn count(
        &self,
        conn: &Connection,
        stamp: Stamp,
        range: &FolderRange,
    ) -> rusqlite::Result<i64> {
        if let Some((s, n)) = self.lock().get(range)
            && *s == stamp
        {
            return Ok(*n);
        }
        let n: i64 = conn.prepare_cached(FOLDER_COUNT_SQL)?.query_row(
            rusqlite::params![range.volume_id, range.lo, range.hi],
            |r| r.get(0),
        )?;
        let mut map = self.lock();
        if map.len() >= MAX_ENTRIES {
            map.clear();
        }
        map.insert(range.clone(), (stamp, n));
        Ok(n)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<FolderRange, (Stamp, i64)>> {
        self.map.lock().unwrap_or_else(|p| p.into_inner())
    }
}
