//! 전송 범위 판정 — TMDB 요청은 **어떤 라이브러리 그룹 트리에든 표시되는 1단 노드**의 자산에서 나온 것만 보낸다 (명세 §17.4, E4).
//!
//! 자산 A 가 플러그인 P 에 적격 ⇔ P 의 구성 v 하나에서 ① 소속 행이 있고 사용자 개별 이동 없음 ② 배치(`eff`)가 실제 노드(NULL·-1 아님)
//! ③ 표시 조건 충족(present·숨김·플러그인 범위) ④ 활성 위치가 **그룹 범위 합집합** 안 ⑤ v 의 `minMembers` 가 1 이거나, 1 초과면
//! 그 그룹 집계 캐시가 이미 있고 그 안에서 노드가 보일 때(없으면 계산하지 않는다 — 그룹 집계를 부르지 않는다).
//!
//! 워커는 [`GroupScopeProbe`] 만 안다. 제품 구현 [`DbGroupScope`] 는 범위 합집합을 메모리에 정렬해 이진 탐색하고(승격 패스마다 1회 적재),
//! 점 조회(`ASSET_PLACEMENT_SQL`)로 소속·배치를 확인한다. 그룹 변경 알림(`scope_changed`)은 `src-tauri` 가 배선한다 (B4).

use std::sync::{Arc, Mutex};

use mam_db::{DbPool, plugin_registry};
use rusqlite::{Connection, OptionalExtension, params};

use crate::keyrange::key_range;
use crate::plugin_struct::placement::ASSET_PLACEMENT_SQL;
use crate::plugin_struct::{StructParams, StructService};

/// 그룹 범위 전체 — 승격 패스마다 1회. `CROSS JOIN` 은 조인 순서 고정 힌트다(연결 행 SCAN → 폴더 PK SEARCH — 없으면 폴더 표 SCAN 을 고른다). 관리 폴더는 겹치지 않지만 합집합으로 병합해 겹쳐도 안전하게 한다
pub const GROUP_RANGES_ALL_SQL: &str = "SELECT DISTINCT f.folder_id, f.volume_id, f.path_key
FROM library_group_folders gf CROSS JOIN managed_folders f ON f.folder_id = gf.folder_id
WHERE f.hidden = 0 AND f.enabled = 1";

/// 노드 기원 요청 — `?1` = node_id, `?2` = 상한. 노드와 그 직계 자식의 소속 자산
pub const NODE_MEMBER_PROBE_SQL: &str = "SELECT m.asset_id FROM plugin_struct_members m WHERE m.node_id = ?1
UNION ALL
SELECT m.asset_id FROM plugin_struct_nodes c JOIN plugin_struct_members m ON m.node_id = c.node_id WHERE c.parent_id = ?1
LIMIT ?2";

/// 1단 노드 id — `?1` plugin_ref, `?2` provider_ref, `?3` key_path (`uq_pstruct_nodes_path`)
pub const NODE_ID_SQL: &str = "SELECT node_id FROM plugin_struct_nodes
WHERE plugin_ref = ?1 AND provider_ref = ?2 AND key_path = ?3 AND depth = 1";

/// 그룹 변경 깨움 — 그룹 밖으로 미뤄 둔 요청을 바로 다시 판정하게 한다 (`?1` = now)
pub const WAKE_SCOPE_SQL: &str = "UPDATE tmdb_requests SET next_at = ?1
WHERE state = 'deferred' AND reason = 'scope' AND next_at > ?1";

/// 노드 기원 요청의 탐침 상한
pub const PROBE_LIMIT: i64 = 1_000;

/// `scope` 로 미뤄 둔 요청을 지금 다시 판정하게 한다. 깨운 행 수
pub fn wake_scope_deferred(conn: &Connection, now: i64) -> rusqlite::Result<usize> {
    conn.prepare_cached(WAKE_SCOPE_SQL)?.execute([now])
}

pub trait GroupScopeProbe: Send + Sync {
    /// 자산이 이 플러그인의 어떤 구성에서 그룹에 표시되는 1단 노드 소속인가
    fn asset_eligible(&self, plugin_id: &str, asset_id: i64) -> bool;
    /// 노드 기원 요청 — 노드(또는 직계 자식)의 소속 자산 중 하나라도 적격인가
    fn node_eligible(&self, plugin_id: &str, provider_id: &str, key_path: &str) -> bool;
    /// 승격 패스 시작·끝 — 사이에는 그룹 범위를 한 번만 읽어 재사용해도 된다 (기본: 호출마다 읽는다)
    fn begin_pass(&self) {}
    fn end_pass(&self) {}
}

/// 플러그인의 구성 provider 와 manifest 값 (주입 — 제품은 설치된 manifest 에서 얻는다)
pub trait StructParamsSource: Send + Sync {
    fn providers(&self, plugin_id: &str) -> Vec<(String, StructParams)>;
}

/// `volume_id` 별로 정렬·병합한 `[lo, hi)` 범위
#[derive(Debug, Default, Clone)]
pub struct Ranges(Vec<(i64, String, String)>);

impl Ranges {
    fn load(conn: &Connection) -> rusqlite::Result<Self> {
        let mut stmt = conn.prepare_cached(GROUP_RANGES_ALL_SQL)?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(1)?, r.get::<_, String>(2)?)))?;
        let mut v: Vec<(i64, String, String)> = Vec::new();
        for row in rows {
            let (vol, key) = row?;
            let (lo, hi) = key_range(&key);
            v.push((vol, lo, hi));
        }
        v.sort();
        let mut merged: Vec<(i64, String, String)> = Vec::new();
        for (vol, lo, hi) in v {
            match merged.last_mut() {
                Some((v0, _, h0)) if *v0 == vol && lo < *h0 => {
                    if hi > *h0 {
                        *h0 = hi;
                    }
                }
                _ => merged.push((vol, lo, hi)),
            }
        }
        Ok(Self(merged))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// `(volume_id, path_key)` 가 합집합 안인가 — 이진 탐색
    pub fn contains(&self, volume_id: i64, path_key: &str) -> bool {
        let idx = self
            .0
            .partition_point(|(v, lo, _)| (*v, lo.as_str()) <= (volume_id, path_key));
        idx > 0 && {
            let (v, _, hi) = &self.0[idx - 1];
            *v == volume_id && path_key < hi.as_str()
        }
    }
}

/// 제품 구현 — mam-core SQL 로 직접 판정한다 (그룹 집계를 부르지 않는다)
pub struct DbGroupScope {
    pool: Arc<DbPool>,
    params: Arc<dyn StructParamsSource>,
    /// `minMembers > 1` 구성용 — 이미 계산된 그룹 집계 캐시만 본다 (없으면 `None` 으로 보수적 처리)
    census: Option<Arc<StructService>>,
    pass: Mutex<Option<Arc<Ranges>>>,
}

impl DbGroupScope {
    pub fn new(
        pool: Arc<DbPool>,
        params: Arc<dyn StructParamsSource>,
        census: Option<Arc<StructService>>,
    ) -> Self {
        Self {
            pool,
            params,
            census,
            pass: Mutex::new(None),
        }
    }

    fn ranges(&self, conn: &Connection) -> rusqlite::Result<Arc<Ranges>> {
        let cached = self.pass.lock().unwrap_or_else(|p| p.into_inner()).clone();
        match cached {
            Some(r) => Ok(r),
            None => Ok(Arc::new(Ranges::load(conn)?)),
        }
    }

    /// 한 구성에서 자산이 적격인가
    fn eligible_in(
        &self,
        conn: &Connection,
        ranges: &Ranges,
        plugin_ref: i64,
        provider: (i64, &StructParams),
        asset_id: i64,
    ) -> rusqlite::Result<bool> {
        let (vr, sp) = provider;
        let kinds = sp.kinds_json();
        let mut stmt = conn.prepare_cached(ASSET_PLACEMENT_SQL)?;
        let rows = stmt.query_map(
            params![plugin_ref, vr, sp.min_confidence, kinds, 0_i64, asset_id],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, bool>(2)?,
                    r.get::<_, Option<i64>>(3)?,
                ))
            },
        )?;
        for row in rows {
            let (volume, path_key, moved, eff) = row?;
            let Some(node) = eff.filter(|n| *n > 0 && !moved) else {
                continue;
            };
            if !ranges.contains(volume, &path_key) {
                continue;
            }
            if sp.min_members <= 1 {
                return Ok(true);
            }
            let peek = self.census.as_ref().and_then(|s| {
                s.peek_group_visible(plugin_ref, vr, sp, node)
                    .ok()
                    .flatten()
            });
            if peek == Some(true) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn check(
        &self,
        plugin_id: &str,
        work: impl FnOnce(
            &Connection,
            &Ranges,
            i64,
            Vec<(i64, StructParams, String)>,
        ) -> rusqlite::Result<bool>,
    ) -> bool {
        let providers = self.params.providers(plugin_id);
        if providers.is_empty() {
            return false;
        }
        let id = plugin_id.to_owned();
        let res = self.pool.read(|conn| {
            let ranges = self.ranges(conn)?;
            if ranges.is_empty() {
                return Ok(false);
            }
            let Some(pr) = plugin_registry::lookup(conn, &id)? else {
                return Ok(false);
            };
            let mut resolved = Vec::new();
            for (name, sp) in providers {
                if let Some(vr) = plugin_registry::lookup_provider(conn, pr, &name)? {
                    resolved.push((vr, sp, name));
                }
            }
            Ok(work(conn, &ranges, pr, resolved)?)
        });
        // 읽기 실패는 닫힘 쪽 — 보내지 않는다
        res.unwrap_or(false)
    }
}

impl GroupScopeProbe for DbGroupScope {
    fn asset_eligible(&self, plugin_id: &str, asset_id: i64) -> bool {
        self.check(plugin_id, |conn, ranges, pr, providers| {
            for (vr, sp, _) in &providers {
                if self.eligible_in(conn, ranges, pr, (*vr, sp), asset_id)? {
                    return Ok(true);
                }
            }
            Ok(false)
        })
    }

    fn node_eligible(&self, plugin_id: &str, provider_id: &str, key_path: &str) -> bool {
        let key = key_path.to_owned();
        self.check(plugin_id, |conn, ranges, pr, providers| {
            let Some((vr, sp, _)) = providers.iter().find(|(_, _, n)| n == provider_id) else {
                return Ok(false);
            };
            let node: Option<i64> = conn
                .prepare_cached(NODE_ID_SQL)?
                .query_row(params![pr, vr, key], |r| r.get(0))
                .optional()?;
            let Some(node) = node else { return Ok(false) };
            let mut stmt = conn.prepare_cached(NODE_MEMBER_PROBE_SQL)?;
            let assets: Vec<i64> = stmt
                .query_map(params![node, PROBE_LIMIT], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            for a in assets {
                if self.eligible_in(conn, ranges, pr, (*vr, sp), a)? {
                    return Ok(true);
                }
            }
            Ok(false)
        })
    }

    fn begin_pass(&self) {
        let loaded = self.pool.read(|c| Ok(Ranges::load(c)?)).ok().map(Arc::new);
        *self.pass.lock().unwrap_or_else(|p| p.into_inner()) = loaded;
    }

    fn end_pass(&self) {
        *self.pass.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }
}
