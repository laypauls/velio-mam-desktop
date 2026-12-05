//! 라이브러리 그룹 — 사용자가 이름을 정하고 관리 폴더를 연결하는 **표시용 묶음** (V37, 명세 §2·§3).
//!
//! 원본 파일·분류(플러그인 결과)·검색 색인과 무관하다. 그룹은 관리 폴더 연결만 가지며, 자산의 그룹 소속은 저장하지 않고
//! 활성 위치의 경로 키 범위로 **조회 시점**에 계산한다 ([`ranges`]). 숨김·제거 중 폴더는 소속에서 빠지고 연결은 유지한다.
//!
//! - [`ranges`]: 그룹 -> `(volume_id, 경로 범위)` 목록 (구성 집계·갤러리 필터가 쓴다)
//! - [`store`]: SQL 상수와 트랜잭션 보조 함수
//! - `counts`: 폴더별 자산 수 캐시
//!
//! 쓰기는 `Priority::High`·`Immediate` 트랜잭션이고 outbox·revision 을 쓰지 않는다. 오류는 [`IngestError`]
//! (`InvalidInput`·`AlreadyRegistered`·`NotFound`).

mod counts;
pub mod ranges;
pub mod store;

use std::collections::HashMap;
use std::sync::Arc;

use mam_db::{DbPool, Priority};
use rusqlite::{Connection, TransactionBehavior, params};
use serde::Serialize;
use unicode_normalization::UnicodeNormalization;

pub use ranges::{FolderRange, ranges};

use crate::SharedClock;
use crate::scan::IngestError;

/// 그룹 이름 최대 글자 수 (NFC·trim 뒤)
pub const MAX_NAME_CHARS: usize = 64;
/// 그룹 하나에 연결할 수 있는 폴더 수 상한
pub const MAX_FOLDERS: usize = 500;

/// IPC 로 나가는 그룹 한 개
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryGroupView {
    pub group_id: i64,
    pub name: String,
    pub sort_order: i64,
    /// 연결 관리 폴더 (제거 중 제외, 숨김 포함) — 오름차순
    pub folder_ids: Vec<i64>,
    /// 숨김·제거 중 제외 연결 폴더의 자산 수 (활성 위치 + present) = 그룹 갤러리 기본 필터 total
    pub asset_count: i64,
}

/// 그룹 서비스 — 폴더별 자산 수 캐시를 가진다
pub struct LibraryGroups {
    pool: Arc<DbPool>,
    clock: SharedClock,
    counts: counts::FolderCounts,
}

/// 표시용 이름: 앞뒤 공백 제거 + NFC. 비어 있거나 64자를 넘거나 제어 문자가 있으면 `InvalidInput("name")`
fn clean_name(raw: &str) -> Result<String, IngestError> {
    let name: String = raw.trim().nfc().collect();
    if name.is_empty()
        || name.chars().count() > MAX_NAME_CHARS
        || name.chars().any(char::is_control)
    {
        return Err(IngestError::InvalidInput("name"));
    }
    Ok(name)
}

impl LibraryGroups {
    pub fn new(pool: Arc<DbPool>, clock: SharedClock) -> Self {
        Self {
            pool,
            clock,
            counts: counts::FolderCounts::default(),
        }
    }

    fn read<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, IngestError>,
    ) -> Result<T, IngestError> {
        self.pool.read(|c| Ok(f(c)))?
    }

    fn write<T, F>(&self, f: F) -> Result<T, IngestError>
    where
        T: Send + 'static,
        F: FnOnce(&mut rusqlite::Transaction<'_>, i64) -> Result<T, IngestError> + Send + 'static,
    {
        let now = self.clock.now_ms();
        self.pool.write(Priority::High, move |c| {
            Ok((|| {
                let mut tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let out = f(&mut tx, now)?;
                tx.commit()?;
                Ok(out)
            })())
        })?
    }

    /// 그룹 목록 (`sortOrder`, `groupId` 순) — 연결 폴더·자산 수를 질의 3개(도장·그룹·연결)와 폴더별 COUNT(캐시)로 만든다
    pub fn list(&self) -> Result<Vec<LibraryGroupView>, IngestError> {
        self.read(|c| self.views(c, None))
    }

    /// 그룹 하나 — 없으면 `NotFound`
    pub fn get(&self, group_id: i64) -> Result<LibraryGroupView, IngestError> {
        self.read(|c| {
            self.views(c, Some(group_id))?
                .into_iter()
                .next()
                .ok_or(IngestError::NotFound)
        })
    }

    /// 그룹 소속 범위 — `None` = 그룹 없음, `Some(빈 목록)` = 연결 0개·모두 숨김 ([`ranges::ranges`])
    pub fn ranges(&self, group_id: i64) -> Result<Option<Vec<FolderRange>>, IngestError> {
        self.read(|c| ranges::ranges(c, group_id))
    }

    fn views(
        &self,
        c: &Connection,
        only: Option<i64>,
    ) -> Result<Vec<LibraryGroupView>, IngestError> {
        let stamp = counts::stamp(c)?;
        let mut groups: Vec<(i64, String, i64)> = Vec::new();
        {
            let mut stmt = c.prepare_cached(if only.is_some() {
                store::ONE_SQL
            } else {
                store::LIST_SQL
            })?;
            let map = |r: &rusqlite::Row<'_>| Ok((r.get(0)?, r.get(1)?, r.get(2)?));
            let rows = match only {
                Some(id) => stmt.query_map([id], map)?,
                None => stmt.query_map([], map)?,
            };
            for row in rows {
                groups.push(row?);
            }
        }
        // 그룹 -> (폴더 id 전체, 소속 범위)
        let mut links: HashMap<i64, (Vec<i64>, Vec<FolderRange>)> = HashMap::new();
        {
            let mut stmt = c.prepare_cached(store::LINKS_SQL)?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            })?;
            for row in rows {
                let (group_id, folder_id, volume_id, path_key, hidden) = row?;
                if only.is_some_and(|id| id != group_id) {
                    continue;
                }
                let entry = links.entry(group_id).or_default();
                entry.0.push(folder_id);
                if hidden == 0 {
                    let (lo, hi) = crate::keyrange::key_range(&path_key);
                    entry.1.push(FolderRange {
                        folder_id,
                        volume_id,
                        lo,
                        hi,
                    });
                }
            }
        }
        let mut out = Vec::with_capacity(groups.len());
        for (group_id, name, sort_order) in groups {
            let (folder_ids, rs) = links.remove(&group_id).unwrap_or_default();
            let mut asset_count = 0i64;
            for r in &rs {
                asset_count += self.counts.count(c, stamp, r)?;
            }
            out.push(LibraryGroupView {
                group_id,
                name,
                sort_order,
                folder_ids,
                asset_count,
            });
        }
        Ok(out)
    }

    /// 그룹 만들기 — 이름은 NFC·소문자 기준으로 유일하다 (`AlreadyRegistered`). 폴더는 비어 있어도 된다
    pub fn create(&self, name: &str, folder_ids: &[i64]) -> Result<LibraryGroupView, IngestError> {
        let name = clean_name(name)?;
        let key = crate::userdata::name_key(&name);
        let ids = store::clean_folder_ids(folder_ids)?;
        let id = self.write(move |tx, now| {
            if store::name_taken(tx, &key, None)? {
                return Err(IngestError::AlreadyRegistered);
            }
            store::verify_folders(tx, &ids)?;
            tx.execute(
                "INSERT INTO library_groups (name, name_key, sort_order, created_at)
                 VALUES (?1, ?2, (SELECT COALESCE(MAX(sort_order), -1) + 1 FROM library_groups), ?3)",
                params![name, key, now],
            )
            .map_err(store::map_unique)?;
            let id = tx.last_insert_rowid();
            store::replace_links(tx, id, &ids)?;
            Ok(id)
        })?;
        self.get(id)
    }

    /// 수정 — 이름·폴더 중 준 것만 바꾼다 (폴더는 전체 교체). 둘 다 생략하면 현재 값을 돌려준다
    pub fn update(
        &self,
        group_id: i64,
        name: Option<&str>,
        folder_ids: Option<&[i64]>,
    ) -> Result<LibraryGroupView, IngestError> {
        let name = name.map(clean_name).transpose()?;
        let ids = folder_ids.map(store::clean_folder_ids).transpose()?;
        if name.is_none() && ids.is_none() {
            return self.get(group_id);
        }
        self.write(move |tx, _| {
            store::require_group(tx, group_id)?;
            if let Some(name) = &name {
                let key = crate::userdata::name_key(name);
                if store::name_taken(tx, &key, Some(group_id))? {
                    return Err(IngestError::AlreadyRegistered);
                }
                tx.execute(
                    "UPDATE library_groups SET name = ?2, name_key = ?3 WHERE group_id = ?1",
                    params![group_id, name, key],
                )
                .map_err(store::map_unique)?;
            }
            if let Some(ids) = &ids {
                store::verify_folders(tx, ids)?;
                store::replace_links(tx, group_id, ids)?;
            }
            Ok(())
        })?;
        self.get(group_id)
    }

    /// 그룹과 연결만 지운다 — 폴더·파일·분류는 그대로
    pub fn delete(&self, group_id: i64) -> Result<(), IngestError> {
        self.write(move |tx, _| {
            store::require_group(tx, group_id)?;
            tx.execute("DELETE FROM library_groups WHERE group_id = ?1", [group_id])?;
            Ok(())
        })
    }

    /// 재정렬 — `group_ids` 는 현재 그룹 전체의 순열이어야 한다 (아니면 `InvalidInput("groupIds")`). 순서는 0..n 으로 다시 매긴다
    pub fn reorder(&self, group_ids: &[i64]) -> Result<(), IngestError> {
        let wanted = group_ids.to_vec();
        self.write(move |tx, _| {
            let mut current: Vec<i64> = tx
                .prepare_cached("SELECT group_id FROM library_groups ORDER BY group_id")?
                .query_map([], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            let mut sorted = wanted.clone();
            sorted.sort_unstable();
            current.sort_unstable();
            if sorted != current {
                return Err(IngestError::InvalidInput("groupIds"));
            }
            let mut stmt =
                tx.prepare_cached("UPDATE library_groups SET sort_order = ?2 WHERE group_id = ?1")?;
            for (i, id) in wanted.iter().enumerate() {
                stmt.execute(params![id, i as i64])?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    //! 분류: Validation (이름 정리) / Boundary (64자·제어 문자)
    use super::*;

    #[test]
    fn t_libgrp_11a_clean_name_trims_nfc_and_rejects_empty_long_or_control() {
        assert_eq!(clean_name("  TV  ").unwrap(), "TV");
        // NFD 한글 -> NFC
        assert_eq!(clean_name("\u{1112}\u{1161}\u{11AB}").unwrap(), "\u{D55C}");
        assert!(clean_name("   ").is_err());
        assert!(clean_name("").is_err());
        assert!(clean_name("a\nb").is_err());
        assert!(clean_name(&"가".repeat(64)).is_ok());
        assert!(clean_name(&"가".repeat(65)).is_err());
    }
}
