//! 플러그인 데이터(`plugin_kv`·`plugin_tasks`·`plugin_scopes`·`plugin_scope_folders`·`plugin_enrich_tasks`) 정리 — 설치되지 않은 플러그인의 행을 배치로 지운다.
//!
//! 데이터 소유자는 레지스트리(`plugins`)에서 찾는다 — 모든 데이터 행은 FK 로 레지스트리에 닿는다. 레지스트리 행은 지우지 않는다.
//! 질의 형태가 계약이다(`crates/mam-db/tests/plugins_eqp.rs` 가 인덱스 사용을 확인): 부분 인덱스는 질의 조건에
//! `asset_id IS [NOT] NULL` 이 있어야 쓰이므로 KV 는 자산 행·전역 행을 따로 훑는다. 배치마다 짧은 트랜잭션이라
//! 쓰기 연결을 오래 잡지 않는다 (호출자가 쓰기 우선순위를 정한다).

use std::collections::BTreeSet;

use rusqlite::{Connection, params};

use crate::enrich_tasks::{self, HAS_BY_NODE_PLUGIN_SQL, HAS_BY_PLUGIN_SQL};
use crate::plugin_images::{DELETE_IMAGES_SQL, HAS_IMAGES_SQL, images_table_exists};
use crate::plugin_registry;
use crate::tmdb;

/// 한 번에 지우는 최대 행 수
pub const BATCH: usize = 5_000;

/// 세 표(레지스트리·KV·작업)가 모두 있는가 — V26 이전 스키마의 복원 DB(마이그레이션 전)에는 없다
pub fn tables_exist(conn: &Connection) -> rusqlite::Result<bool> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('plugins', 'plugin_kv', 'plugin_tasks')",
        [],
        |r| r.get(0),
    )?;
    Ok(n == 3)
}

/// 범위 표(V34)가 있는가 - V26~V33 스키마의 복원 DB(마이그레이션 전)에는 없다
pub fn scope_tables_exist(conn: &Connection) -> rusqlite::Result<bool> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('plugin_scopes', 'plugin_scope_folders')",
        [],
        |r| r.get(0),
    )?;
    Ok(n == 2)
}

/// 구성 표(V35) 다섯 개가 모두 있는가 - V26~V34 스키마의 복원 DB(마이그레이션 전)에는 없다
pub fn struct_tables_exist(conn: &Connection) -> rusqlite::Result<bool> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN
           ('plugin_struct_nodes', 'plugin_struct_members', 'plugin_struct_overrides', 'plugin_struct_remaps', 'plugin_struct_gens')",
        [],
        |r| r.get(0),
    )?;
    Ok(n == 5)
}

/// 데이터 존재 확인 질의 (플러그인당 세 번 — 각각 첫 행에서 멈춘다)
pub const HAS_KV_GLOBAL_SQL: &str =
    "SELECT 1 FROM plugin_kv WHERE plugin_ref = ?1 AND asset_id IS NULL LIMIT 1";
pub const HAS_KV_ASSET_SQL: &str =
    "SELECT 1 FROM plugin_kv WHERE plugin_ref = ?1 AND asset_id IS NOT NULL LIMIT 1";
pub const HAS_TASKS_SQL: &str = "SELECT 1 FROM plugin_tasks WHERE plugin_ref = ?1 LIMIT 1";
pub const HAS_SCOPE_SQL: &str = "SELECT 1 FROM plugin_scopes WHERE plugin_ref = ?1 LIMIT 1";
/// 구성 데이터 존재 확인 (V35) — 노드·소속·수정 (재매핑은 노드 없이 존재할 수 없고, 세대 행은 쓰기와 함께만 생긴다)
pub const HAS_STRUCT_SQL: &str = "SELECT 1 FROM plugin_struct_nodes WHERE plugin_ref = ?1 LIMIT 1";
pub const HAS_STRUCT_MEMBERS_SQL: &str =
    "SELECT 1 FROM plugin_struct_members WHERE plugin_ref = ?1 LIMIT 1";
pub const HAS_STRUCT_OVERRIDES_SQL: &str =
    "SELECT 1 FROM plugin_struct_overrides WHERE plugin_ref = ?1 LIMIT 1";
pub const HAS_STRUCT_GENS_SQL: &str =
    "SELECT 1 FROM plugin_struct_gens WHERE plugin_ref = ?1 LIMIT 1";

/// 구성 데이터 삭제 질의 (V35) — `?1` = plugin_ref, `?2` = 배치 크기. **이 순서가 FK 위반 없이 지울 수 있는 유일한 순서다**
/// (소속·수정·재매핑이 노드를 참조한다 — 모두 NO ACTION). 앞 세 문장은 배치 제한이 있고, 노드·세대 문장은
/// 앞 세 문장이 0행을 돌려줄 때(= 참조가 모두 사라졌을 때)만 실행한다 ([`delete_plugin_batch`]).
pub const DELETE_STRUCT_SQLS: [&str; 5] = [
    "DELETE FROM plugin_struct_remaps WHERE from_node_id IN
       (SELECT from_node_id FROM plugin_struct_remaps WHERE plugin_ref = ?1 LIMIT ?2)",
    "DELETE FROM plugin_struct_overrides WHERE (plugin_ref, provider_ref, asset_id) IN
       (SELECT plugin_ref, provider_ref, asset_id FROM plugin_struct_overrides WHERE plugin_ref = ?1 LIMIT ?2)",
    "DELETE FROM plugin_struct_members WHERE (plugin_ref, provider_ref, asset_id) IN
       (SELECT plugin_ref, provider_ref, asset_id FROM plugin_struct_members WHERE plugin_ref = ?1 LIMIT ?2)",
    // 깊은 노드부터 — depth DESC 접두 배치라 부모가 뽑히면 그 자식은 항상 같은/앞 배치에 들어 있다
    "DELETE FROM plugin_struct_nodes WHERE node_id IN
       (SELECT node_id FROM plugin_struct_nodes WHERE plugin_ref = ?1 ORDER BY depth DESC LIMIT ?2)",
    "DELETE FROM plugin_struct_gens WHERE plugin_ref = ?1",
];

/// 범위 행 삭제 질의 (플러그인당 폴더 수만큼이라 배치 제한이 없다 - 폴더 행을 먼저 지우고 범위 행을 지운다)
pub const DELETE_SCOPE_SQLS: [&str; 2] = [
    "DELETE FROM plugin_scope_folders WHERE plugin_ref = ?1",
    "DELETE FROM plugin_scopes WHERE plugin_ref = ?1",
];

/// 두 표에 행이 있는 모든 플러그인 ID (설치 여부와 무관) — 레지스트리를 훑으며 플러그인마다 존재 확인
pub fn data_plugin_ids(conn: &Connection) -> rusqlite::Result<BTreeSet<String>> {
    let mut ids = BTreeSet::new();
    let scopes = scope_tables_exist(conn)?;
    let structs = struct_tables_exist(conn)?;
    let images = images_table_exists(conn)?;
    let tmdb = tmdb::tables_exist(conn)?;
    let enrich = enrich_tasks::tables_exist(conn)?;
    for (plugin_ref, plugin_id) in plugin_registry::all(conn)? {
        let mut probes: Vec<&str> = vec![HAS_KV_GLOBAL_SQL, HAS_KV_ASSET_SQL, HAS_TASKS_SQL];
        if scopes {
            probes.push(HAS_SCOPE_SQL);
        }
        if structs {
            probes.extend([
                HAS_STRUCT_SQL,
                HAS_STRUCT_MEMBERS_SQL,
                HAS_STRUCT_OVERRIDES_SQL,
                HAS_STRUCT_GENS_SQL,
            ]);
        }
        if images {
            probes.push(HAS_IMAGES_SQL);
        }
        if tmdb {
            probes.extend(tmdb::HAS_SQLS);
        }
        if enrich {
            probes.extend([HAS_BY_PLUGIN_SQL, HAS_BY_NODE_PLUGIN_SQL]);
        }
        for sql in probes {
            if conn.prepare_cached(sql)?.exists([plugin_ref])? {
                ids.insert(plugin_id);
                break;
            }
        }
    }
    Ok(ids)
}

/// 한 플러그인의 행을 최대 `limit` 개씩(표마다) 지운다. 지운 행 수 합계 — 0 이면 더 없다 (레지스트리에 없으면 0).
pub fn delete_plugin_batch(
    conn: &Connection,
    plugin_id: &str,
    limit: usize,
) -> rusqlite::Result<usize> {
    let Some(plugin_ref) = plugin_registry::lookup(conn, plugin_id)? else {
        return Ok(0);
    };
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let mut total = 0;
    for sql in DELETE_SQLS {
        total += conn.execute(sql, params![plugin_ref, limit])?;
    }
    if struct_tables_exist(conn)? {
        // 앞 세 문장(재매핑·수정·소속)이 지운 수 합이 0 일 때만 노드·세대를 지운다 — 참조가 남은 노드는 FK 가 막는다
        let mut refs = 0;
        for sql in &DELETE_STRUCT_SQLS[..3] {
            refs += conn.execute(sql, params![plugin_ref, limit])?;
        }
        total += refs;
        if refs == 0 {
            total += conn.execute(DELETE_STRUCT_SQLS[3], params![plugin_ref, limit])?;
            total += conn.execute(DELETE_STRUCT_SQLS[4], [plugin_ref])?;
        }
    }
    if images_table_exists(conn)? {
        total += conn.execute(DELETE_IMAGES_SQL, params![plugin_ref, limit])?;
    }
    if tmdb::tables_exist(conn)? {
        total += tmdb::delete_all_batch(
            conn,
            plugin_ref,
            usize::try_from(limit).unwrap_or(usize::MAX),
        )?;
    }
    if enrich_tasks::tables_exist(conn)? {
        // 보강 작업 — 이 플러그인이 보강자(E)인 행과 이 플러그인이 대상 구성인 행 양쪽 (노드 대기자는 CASCADE)
        let limit = usize::try_from(limit).unwrap_or(usize::MAX);
        total += enrich_tasks::delete_by_plugin(conn, plugin_ref, limit)?;
        total += enrich_tasks::delete_by_node_plugin(conn, plugin_ref, limit)?;
    }
    if scope_tables_exist(conn)? {
        for sql in DELETE_SCOPE_SQLS {
            total += conn.execute(sql, [plugin_ref])?;
        }
    }
    Ok(total)
}

/// 배치 삭제 질의 (시험이 EXPLAIN QUERY PLAN 으로 확인)
pub const DELETE_SQLS: [&str; 3] = [
    "DELETE FROM plugin_kv WHERE rowid IN
       (SELECT rowid FROM plugin_kv WHERE plugin_ref = ?1 AND asset_id IS NOT NULL LIMIT ?2)",
    "DELETE FROM plugin_kv WHERE rowid IN
       (SELECT rowid FROM plugin_kv WHERE plugin_ref = ?1 AND asset_id IS NULL LIMIT ?2)",
    "DELETE FROM plugin_tasks WHERE task_id IN
       (SELECT task_id FROM plugin_tasks WHERE plugin_ref = ?1 LIMIT ?2)",
];

/// `installed` 에 없는 플러그인의 KV·작업·범위 행을 모두 지운다 (`BATCH` 행씩 배치마다 커밋 — 멱등, 중단 후 다시 호출해도 된다).
/// 표가 없으면(구 스키마) 아무것도 하지 않는다. 지운 행 수를 돌려준다.
pub fn purge_uninstalled(
    conn: &Connection,
    installed: &BTreeSet<String>,
) -> rusqlite::Result<usize> {
    purge_uninstalled_with(conn, installed, BATCH)
}

/// [`purge_uninstalled`] 의 배치 크기 지정판 (시험이 작은 배치로 반복 경로를 확인한다)
pub fn purge_uninstalled_with(
    conn: &Connection,
    installed: &BTreeSet<String>,
    batch: usize,
) -> rusqlite::Result<usize> {
    if !tables_exist(conn)? {
        return Ok(0);
    }
    let mut removed = 0;
    for id in data_plugin_ids(conn)?.difference(installed) {
        loop {
            let tx = conn.unchecked_transaction()?;
            let n = delete_plugin_batch(&tx, id, batch)?;
            tx.commit()?;
            if n == 0 {
                break;
            }
            removed += n;
        }
    }
    Ok(removed)
}

/// 구성 데이터 삭제 질의 — 한 구성 한정판 (`?1` = plugin_ref, `?2` = provider_ref, `?3` = 배치 크기). 순서·FK 이유는 [`DELETE_STRUCT_SQLS`] 와 같다.
/// 앞 세 문장(재매핑·수정·소속)이 0행일 때만 노드 문장을 실행한다.
pub const DELETE_PROVIDER_STRUCT_SQLS: [&str; 4] = [
    "DELETE FROM plugin_struct_remaps WHERE from_node_id IN
       (SELECT from_node_id FROM plugin_struct_remaps WHERE plugin_ref = ?1 AND provider_ref = ?2 LIMIT ?3)",
    "DELETE FROM plugin_struct_overrides WHERE (plugin_ref, provider_ref, asset_id) IN
       (SELECT plugin_ref, provider_ref, asset_id FROM plugin_struct_overrides WHERE plugin_ref = ?1 AND provider_ref = ?2 LIMIT ?3)",
    "DELETE FROM plugin_struct_members WHERE (plugin_ref, provider_ref, asset_id) IN
       (SELECT plugin_ref, provider_ref, asset_id FROM plugin_struct_members WHERE plugin_ref = ?1 AND provider_ref = ?2 LIMIT ?3)",
    "DELETE FROM plugin_struct_nodes WHERE node_id IN
       (SELECT node_id FROM plugin_struct_nodes WHERE plugin_ref = ?1 AND provider_ref = ?2 ORDER BY depth DESC LIMIT ?3)",
];
const DELETE_PROVIDER_GENS_SQL: &str =
    "DELETE FROM plugin_struct_gens WHERE plugin_ref = ?1 AND provider_ref = ?2";
const PROVIDERS_OF_SQL: &str =
    "SELECT provider_ref, name FROM plugin_providers WHERE plugin_ref = ?1 ORDER BY provider_ref";

/// 설치·업그레이드로 manifest 에서 사라진 구성의 파생 데이터(소속·수정·재매핑·노드·세대)를 지운다.
/// `declared` = 새 manifest 가 선언한 **구성(structure) provider id**. 레지스트리에 있으나 여기 없는 provider 가 대상이다.
///
/// 호출자의 트랜잭션 안에서 실행한다 — `limit` 행씩 반복하지만 커밋하지 않으므로 오류가 나면 호출자가 설치 전체를 롤백한다.
/// **레지스트리 행(`plugins`·`plugin_providers`)은 지우지 않는다** (db.md §2 — 같은 구성이 돌아오면 같은 ref 재사용).
/// 구성 표가 없거나 레지스트리에 플러그인이 없으면 0. 지운 행 수를 돌려준다.
pub fn purge_removed_struct_providers(
    tx: &Connection,
    plugin_id: &str,
    declared: &BTreeSet<String>,
    limit: usize,
) -> rusqlite::Result<usize> {
    if !struct_tables_exist(tx)? {
        return Ok(0);
    }
    let Some(plugin_ref) = plugin_registry::lookup(tx, plugin_id)? else {
        return Ok(0);
    };
    let removed: Vec<i64> = {
        let mut st = tx.prepare_cached(PROVIDERS_OF_SQL)?;
        st.query_map([plugin_ref], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?
        .filter_map(|r| match r {
            Ok((vr, name)) if !declared.contains(&name) => Some(Ok(vr)),
            Ok(_) => None,
            Err(e) => Some(Err(e)),
        })
        .collect::<Result<_, _>>()?
    };
    let limit = i64::try_from(limit.max(1)).unwrap_or(i64::MAX);
    let mut total = 0;
    for vr in removed {
        loop {
            let mut refs = 0;
            for sql in &DELETE_PROVIDER_STRUCT_SQLS[..3] {
                refs += tx
                    .prepare_cached(sql)?
                    .execute(params![plugin_ref, vr, limit])?;
            }
            if refs > 0 {
                total += refs;
                continue;
            }
            let nodes = tx
                .prepare_cached(DELETE_PROVIDER_STRUCT_SQLS[3])?
                .execute(params![plugin_ref, vr, limit])?;
            if nodes == 0 {
                break;
            }
            total += nodes;
        }
        total += tx
            .prepare_cached(DELETE_PROVIDER_GENS_SQL)?
            .execute(params![plugin_ref, vr])?;
    }
    Ok(total)
}
