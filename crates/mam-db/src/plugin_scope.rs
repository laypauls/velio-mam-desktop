//! 플러그인 자동 처리 범위 (`plugin_scopes`·`plugin_scope_folders`) — 콘텐츠 전체 또는 선택한 관리 폴더.
//!
//! 규칙: 행 없음 = 전체(기존 동작). `folders` 모드에서 폴더 행이 0개(선택 폴더가 모두 제거됨)이면 자동 처리를 하지 않는다 —
//! 전체로 되돌리지 않는다. 읽기([`get_scope`]·[`in_scope`])는 [`plugin_registry::lookup`] 만 쓰고 레지스트리 행을 만들지 않으며,
//! 쓰기([`set_scope`])만 `ensure` 한다. 범위는 수동 실행(메뉴 명령·내보내기)에 적용하지 않는다.
//!
//! 자산의 폴더 소속은 저장하지 않고 **활성 위치**(`detached_at IS NULL`)의 경로 키 범위로 계산한다
//! (같은 볼륨 + 폴더 루트 키 범위, 루트 `''` = 볼륨 전체 — `scan::folders` 의 숨김 폴더 판정과 같은 식).
//! 관리 폴더는 서로 겹치지 않으므로 활성 위치 1개는 최대 1개 폴더에 속한다.

use rusqlite::{Connection, Transaction, params};

use crate::plugin_registry;
use crate::plugin_settings::{InvalidPluginId, PutError};

/// 범위 조건 SQL 조각 — `?1` = `plugin_ref`, `a` = `media_assets` 별칭. 작업 질의(`FEED_SQL`·`RUN_ALL_SQL`)와
/// 실행 시점 확인([`in_scope`])이 같은 식을 쓴다. 범위 행이 없거나 `all` 이면 첫 항(비상관 서브쿼리)에서 끝난다.
#[macro_export]
macro_rules! asset_in_scope {
    () => {
        "(NOT EXISTS (SELECT 1 FROM plugin_scopes ps WHERE ps.plugin_ref = ?1 AND ps.mode = 'folders')
   OR EXISTS (SELECT 1 FROM plugin_scope_folders sf
              JOIN managed_folders f ON f.folder_id = sf.folder_id
              JOIN file_locations l ON l.asset_id = a.asset_id AND l.detached_at IS NULL AND l.volume_id = f.volume_id
              WHERE sf.plugin_ref = ?1
                AND (f.path_key = '' OR (l.path_key >= f.path_key || '/' AND l.path_key < f.path_key || '0'))))"
    };
}
pub(crate) use asset_in_scope;

/// 실행 시점 확인 질의 — `?1` = plugin_ref, `?2` = asset_id
pub const IN_SCOPE_SQL: &str = concat!(
    "SELECT 1 FROM media_assets a WHERE a.asset_id = ?2 AND ",
    asset_in_scope!()
);

pub const MODE_SQL: &str = "SELECT mode FROM plugin_scopes WHERE plugin_ref = ?1";
pub const FOLDERS_SQL: &str =
    "SELECT folder_id FROM plugin_scope_folders WHERE plugin_ref = ?1 ORDER BY folder_id";

/// 플러그인 적용 범위
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Scope {
    /// 콘텐츠 전체 (기본값)
    #[default]
    All,
    /// 선택한 관리 폴더 (정렬·중복 제거). 빈 목록은 읽기에서만 나온다(자동 처리 중지) — 쓰기는 거부한다.
    Folders(Vec<i64>),
}

#[derive(Debug, thiserror::Error)]
pub enum ScopeError {
    /// `folders` 모드에 폴더가 하나도 없다
    #[error("scope needs at least one folder")]
    Empty,
    /// 없는 폴더이거나 등록 해제 중(`enabled = 0`)인 폴더
    #[error("unknown or removing folder")]
    UnknownFolder,
    #[error(transparent)]
    Id(#[from] InvalidPluginId),
    #[error(transparent)]
    Db(#[from] rusqlite::Error),
}

impl From<PutError> for ScopeError {
    fn from(e: PutError) -> Self {
        match e {
            PutError::Db(e) => Self::Db(e),
            PutError::Id(e) => Self::Id(e),
        }
    }
}

/// 현재 범위 — 레지스트리·범위 행이 없으면 `All` (행을 만들지 않는다)
pub fn get_scope(conn: &Connection, plugin_id: &str) -> rusqlite::Result<Scope> {
    use rusqlite::OptionalExtension;
    let Some(plugin_ref) = plugin_registry::lookup(conn, plugin_id)? else {
        return Ok(Scope::All);
    };
    let mode: Option<String> = conn
        .prepare_cached(MODE_SQL)?
        .query_row([plugin_ref], |r| r.get(0))
        .optional()?;
    if mode.as_deref() != Some("folders") {
        return Ok(Scope::All);
    }
    let ids = conn
        .prepare_cached(FOLDERS_SQL)?
        .query_map([plugin_ref], |r| r.get::<_, i64>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Scope::Folders(ids))
}

/// 범위를 바꾼다 (호출자의 쓰기 트랜잭션). `All` 은 범위 행을 지운다(폴더 행은 CASCADE).
/// `Folders` 는 빈 목록·없는 폴더·등록 해제 중 폴더를 거부하고, 전부 통과해야 쓴다.
pub fn set_scope(
    tx: &Transaction<'_>,
    plugin_id: &str,
    scope: &Scope,
    now: i64,
) -> Result<(), ScopeError> {
    let ids = match scope {
        Scope::All => {
            if let Some(plugin_ref) = plugin_registry::lookup(tx, plugin_id)? {
                tx.prepare_cached("DELETE FROM plugin_scopes WHERE plugin_ref = ?1")?
                    .execute([plugin_ref])?;
            }
            return Ok(());
        }
        Scope::Folders(ids) => {
            let mut ids = ids.clone();
            ids.sort_unstable();
            ids.dedup();
            ids
        }
    };
    if ids.is_empty() {
        return Err(ScopeError::Empty);
    }
    let mut exists =
        tx.prepare_cached("SELECT 1 FROM managed_folders WHERE folder_id = ?1 AND enabled = 1")?;
    for id in &ids {
        if !exists.exists([id])? {
            return Err(ScopeError::UnknownFolder);
        }
    }
    drop(exists);
    let plugin_ref = plugin_registry::ensure(tx, plugin_id)?;
    tx.prepare_cached(
        "INSERT INTO plugin_scopes (plugin_ref, mode, updated_at) VALUES (?1, 'folders', ?2)
         ON CONFLICT (plugin_ref) DO UPDATE SET mode = 'folders', updated_at = excluded.updated_at",
    )?
    .execute(params![plugin_ref, now])?;
    tx.prepare_cached("DELETE FROM plugin_scope_folders WHERE plugin_ref = ?1")?
        .execute([plugin_ref])?;
    let mut ins = tx.prepare_cached(
        "INSERT INTO plugin_scope_folders (plugin_ref, folder_id) VALUES (?1, ?2)",
    )?;
    for id in ids {
        ins.execute(params![plugin_ref, id])?;
    }
    Ok(())
}

/// 자산이 플러그인의 자동 처리 범위 안인가 (실행기가 호출 직전에 확인). 레지스트리 행이 없으면 `true`(= 전체).
pub fn in_scope(conn: &Connection, plugin_id: &str, asset_id: i64) -> rusqlite::Result<bool> {
    let Some(plugin_ref) = plugin_registry::lookup(conn, plugin_id)? else {
        return Ok(true);
    };
    conn.prepare_cached(IN_SCOPE_SQL)?
        .exists(params![plugin_ref, asset_id])
}
