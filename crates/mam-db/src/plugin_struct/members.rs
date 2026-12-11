//! 구성 소속 — 자산별 원래 경로 노드 upsert와 구성별 세대(`plugin_struct_gens`) 증가.
//!
//! 소속은 플러그인이 돌려준 **원래** 노드다(재매핑·수정 적용 전). 배치 위치는 조회 시점에 계산한다(`mam_core::plugin_struct`).

use rusqlite::{Connection, OptionalExtension, Transaction, params};

use super::StructError;
use super::nodes::{get_owned, prune_chain};

/// 소속 한 건의 내용
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MemberRecord<'a> {
    /// `None` = 플러그인이 `null`(구성 밖)을 돌려줬다
    pub node_id: Option<i64>,
    /// 정렬 키 (생략 = `""`)
    pub sort_key: &'a str,
    pub label: Option<&'a str>,
    /// 0.0..=1.0 (범위 밖·NaN 은 `Invalid`)
    pub confidence: f64,
    /// 처리 시점 활성 위치의 `(volume_id, dir_key)` — 활성 위치가 없으면 `None` (형제 재처리 판정용)
    pub seen: Option<(i64, &'a str)>,
}

/// 구성 세대 +1 — 구성 데이터를 쓰는 모든 트랜잭션이 호출한다 (집계 캐시 지문)
pub fn bump_generation(
    tx: &Transaction<'_>,
    plugin_ref: i64,
    provider_ref: i64,
) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "INSERT INTO plugin_struct_gens (plugin_ref, provider_ref, generation) VALUES (?1, ?2, 1)
         ON CONFLICT (plugin_ref, provider_ref) DO UPDATE SET generation = generation + 1",
    )?
    .execute([plugin_ref, provider_ref])?;
    Ok(())
}

/// 구성 세대 (행 없음 = 0)
pub fn generation(conn: &Connection, plugin_ref: i64, provider_ref: i64) -> rusqlite::Result<i64> {
    Ok(conn
        .prepare_cached(
            "SELECT generation FROM plugin_struct_gens WHERE plugin_ref = ?1 AND provider_ref = ?2",
        )?
        .query_row([plugin_ref, provider_ref], |r| r.get(0))
        .optional()?
        .unwrap_or(0))
}

/// 소속을 upsert 한다. 원래 노드가 바뀌었으면 옛 노드를 `prune_chain` 으로 정리하고, 세대를 올린다.
/// 노드가 이 구성의 것이 아니면 `NotFound`. 돌려주는 값 = 이전 소속의 노드 (`None` = 이전 행 없음, `Some(None)` = 구성 밖이었다).
pub fn record_member(
    tx: &Transaction<'_>,
    plugin_ref: i64,
    provider_ref: i64,
    asset_id: i64,
    rec: &MemberRecord<'_>,
    now: i64,
) -> Result<Option<Option<i64>>, StructError> {
    if !rec.confidence.is_finite() || !(0.0..=1.0).contains(&rec.confidence) {
        return Err(StructError::Invalid("confidence"));
    }
    if let Some(n) = rec.node_id {
        get_owned(tx, plugin_ref, provider_ref, n)?;
    }
    let previous: Option<Option<i64>> = tx
        .prepare_cached(
            "SELECT node_id FROM plugin_struct_members WHERE plugin_ref = ?1 AND provider_ref = ?2 AND asset_id = ?3",
        )?
        .query_row(params![plugin_ref, provider_ref, asset_id], |r| r.get(0))
        .optional()?;
    let (seen_volume, seen_dir) = match rec.seen {
        Some((v, d)) => (Some(v), Some(d)),
        None => (None, None),
    };
    tx.prepare_cached(
        "INSERT INTO plugin_struct_members
           (plugin_ref, provider_ref, asset_id, node_id, sort_key, label, confidence, seen_volume_id, seen_dir_key, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT (plugin_ref, provider_ref, asset_id) DO UPDATE SET
           node_id = excluded.node_id, sort_key = excluded.sort_key, label = excluded.label,
           confidence = excluded.confidence, seen_volume_id = excluded.seen_volume_id,
           seen_dir_key = excluded.seen_dir_key, updated_at = excluded.updated_at",
    )?
    .execute(params![
        plugin_ref,
        provider_ref,
        asset_id,
        rec.node_id,
        rec.sort_key,
        rec.label,
        rec.confidence,
        seen_volume,
        seen_dir,
        now
    ])?;
    if let Some(Some(old)) = previous
        && Some(old) != rec.node_id
    {
        prune_chain(tx, old)?;
    }
    bump_generation(tx, plugin_ref, provider_ref)?;
    Ok(previous)
}
