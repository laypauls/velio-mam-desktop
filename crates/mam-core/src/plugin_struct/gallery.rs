//! 구성 노드 갤러리 페이지 (명세 §2.4) — Tantivy 를 거치지 않는 SQLite 경로.
//!
//! 일반 노드는 `(rank, sort_key, asset_id)` 키셋, 가상 노드(분류되지 않음·확인 필요)는 `asset_id` 키셋이다.
//! `rank` = 소속의 배치 위치가 열린 노드의 표시 하위 트리(전위 순회, [`Census::visible_subtree`])에서 차지하는 위치 —
//! 소속의 `sort_key` 는 **자기 노드 안**의 순서이고, 노드 간 순서는 트리 표시 순서다 (열린 노드 자신의 소속이 먼저).
//! 커서는 `"st1:" + base64url(json {"r": rank, "s": sort_key, "a": asset_id, "o": 항목의 전역 0-기준 위치})` 이다 — `r` 은 명세의
//! `s`·`a` 에 더한 값(같은 트리 순서에서만 의미 — 가상 노드는 0)이고, `o` 는 커서만으로 페이지의 `start_offset` 을 돌려주기 위한 값이다.
//! `at` 은 OFFSET 이다. 정·역 방향을 모두 지원한다.
//! `total` 은 필터를 반영한 건수다 — 기본 필터면 [`Census`] 값, 아니면 `count.rs` 의 COUNT 질의.

use rusqlite::{Connection, ToSql};
use serde::{Deserialize, Serialize};

use super::StructParams;
use super::census::Census;
use super::placement::{
    NODE_PAGE_AFTER_GROUP_SQL, NODE_PAGE_AFTER_SQL, NODE_PAGE_BEFORE_GROUP_SQL,
    NODE_PAGE_BEFORE_SQL, NODE_PAGE_FIRST_GROUP_SQL, NODE_PAGE_FIRST_SQL,
};
use crate::scan::IngestError;

/// 커서 접두어 — 다른 형식(Tantivy 커서)이 들어오면 `InvalidInput`
pub const CURSOR_PREFIX: &str = "st1:";

/// 선택한 노드
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeSel {
    Node(i64),
    /// 분류되지 않음 — 구성 밖(`null`·수정으로 제외)·minMembers 미만 노드의 자산
    Unclassified,
    /// 확인 필요 — 신뢰도 < minConfidence (수정 없음)
    Review,
}

/// 페이지 요청
#[derive(Debug, Clone)]
pub struct PageRequest {
    pub sel: NodeSel,
    pub limit: usize,
    pub cursor: Option<String>,
    /// `true` 는 `cursor` 앞쪽 페이지 (커서 필수)
    pub backward: bool,
    /// 전역 0-기준 위치로 바로 가기 — `cursor` 와 함께 쓸 수 없다
    pub at: Option<i64>,
    /// 파일 없음(`presence = 'missing'`) 포함
    pub include_missing: bool,
    /// `Some` 이면 이 볼륨(온라인)의 위치만 — `includeOffline = false`. `None` = 제한 없음
    pub online_volumes: Option<Vec<i64>>,
    /// 요청의 미디어 종류 필터 (비면 전체). manifest `assetKinds` 와의 교집합만 쓴다
    pub media_types: Vec<String>,
}

/// 페이지 결과 — `ids` 는 정렬 순서. 항목 구성(`hydrate_page`)은 호출자 몫이다
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructPage {
    pub ids: Vec<i64>,
    pub total: i64,
    pub next_cursor: Option<String>,
    pub prev_cursor: Option<String>,
    /// `ids[0]` 의 전역 0-기준 위치
    pub start_offset: i64,
    pub generation: i64,
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Cursor {
    pub(super) r: i64,
    pub(super) s: String,
    pub(super) a: i64,
    pub(super) o: i64,
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn b64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..=chunk.len() {
            out.push(B64[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
    }
    out
}

fn b64_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0;
    for c in text.bytes() {
        let v = B64.iter().position(|b| *b == c)? as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    (bits < 6).then_some(out)
}

pub(super) fn encode_cursor(rank: i64, sort_key: &str, asset_id: i64, offset: i64) -> String {
    let json = serde_json::to_vec(&Cursor {
        r: rank,
        s: sort_key.to_owned(),
        a: asset_id,
        o: offset,
    })
    .unwrap_or_default();
    format!("{CURSOR_PREFIX}{}", b64_encode(&json))
}

pub(super) fn decode_cursor(text: &str) -> Result<Cursor, IngestError> {
    let body = text
        .strip_prefix(CURSOR_PREFIX)
        .ok_or(IngestError::InvalidInput("cursor"))?;
    let bytes = b64_decode(body).ok_or(IngestError::InvalidInput("cursor"))?;
    let cursor: Cursor =
        serde_json::from_slice(&bytes).map_err(|_| IngestError::InvalidInput("cursor"))?;
    (cursor.o >= 0 && cursor.r >= 0)
        .then_some(cursor)
        .ok_or(IngestError::InvalidInput("cursor"))
}

/// manifest 종류와 요청 종류의 교집합 (요청이 비면 manifest 전체)
pub(super) fn kinds_json(params: &StructParams, requested: &[String]) -> Option<String> {
    let manifest: Vec<String> = serde_json::from_str(&params.kinds_json()).unwrap_or_default();
    let kinds: Vec<&String> = manifest
        .iter()
        .filter(|k| requested.is_empty() || requested.contains(k))
        .collect();
    (!kinds.is_empty()).then(|| serde_json::to_string(&kinds).unwrap_or_default())
}

pub(super) fn ids_json(ids: &[i64]) -> String {
    serde_json::to_string(ids).unwrap_or_else(|_| "[]".to_owned())
}

/// 페이지 한 개를 읽는다. 노드가 표시 노드가 아니면(작은 1단 노드·숨김 폴더에만 있음·없음) `NotFound`.
/// `group` = 그룹 범위 JSON (있으면 그룹 거름 질의 — 마지막 번호 인자). 집계 `census` 는 같은 범위의 것이어야 한다.
#[allow(clippy::too_many_arguments)]
pub(super) fn page(
    conn: &Connection,
    plugin_ref: i64,
    provider_ref: i64,
    census: &Census,
    params: &StructParams,
    req: &PageRequest,
    total: i64,
    group: Option<&str>,
) -> Result<StructPage, IngestError> {
    if req.limit == 0 || req.limit > 5_000 {
        return Err(IngestError::InvalidInput("limit"));
    }
    if req.cursor.is_some() && req.at.is_some() {
        return Err(IngestError::InvalidInput("at"));
    }
    if req.backward && req.cursor.is_none() {
        return Err(IngestError::InvalidInput("direction"));
    }
    if req.at.is_some_and(|a| a < 0) {
        return Err(IngestError::InvalidInput("at"));
    }
    let cursor = req.cursor.as_deref().map(decode_cursor).transpose()?;

    // 선택 노드 -> 집합 (합계 `total` 은 호출자가 필터를 반영해 계산해 넘긴다 — `count.rs`)
    let sets: Option<(String, String)> = match req.sel {
        NodeSel::Node(n) => {
            let s = census.visible_subtree(n).ok_or(IngestError::NotFound)?;
            let b = census.origin_set(&s);
            Some((ids_json(&b), ids_json(&s)))
        }
        NodeSel::Unclassified | NodeSel::Review => None,
    };
    let generation = census.generation();
    let empty = |start: i64| StructPage {
        ids: Vec::new(),
        total,
        next_cursor: None,
        prev_cursor: None,
        start_offset: start,
        generation,
    };
    let Some(kinds) = kinds_json(params, &req.media_types) else {
        return Ok(empty(0)); // 요청 종류가 manifest 종류와 겹치지 않는다
    };
    if req.at.is_some_and(|a| a >= total) {
        return Ok(empty(req.at.unwrap_or(0)));
    }
    let online = req.online_volumes.as_deref().map(ids_json);
    // 가상 노드(분류되지 않음·확인 필요) — id 목록 또는 SQL 키셋 (`virtual_nodes.rs`)
    if !matches!(req.sel, NodeSel::Node(_)) {
        return super::virtual_nodes::page(
            conn,
            plugin_ref,
            provider_ref,
            census,
            params,
            req,
            cursor.as_ref(),
            &kinds,
            online.as_deref(),
            total,
            group,
        );
    }
    let limit = i64::try_from(req.limit).unwrap_or(i64::MAX);
    let fetch = limit + 1;

    // 질의 선택: (SQL, 추가 바인딩)
    let at = req.at.unwrap_or(0);
    let after_id = cursor.as_ref().map_or(0, |c| c.a);
    let after_rank = cursor.as_ref().map_or(0, |c| c.r);
    let sort = cursor.as_ref().map_or("", |c| c.s.as_str());
    let include_missing = i64::from(req.include_missing);
    let mut binds: Vec<&dyn ToSql> = vec![
        &plugin_ref,
        &provider_ref,
        &params.min_confidence,
        &kinds,
        &include_missing,
        &online,
    ];
    let (set_b, set_s) = sets.unwrap_or_default();
    let sql = match (cursor.is_some(), req.backward) {
        (false, _) => {
            binds.extend::<[&dyn ToSql; 4]>([&set_b, &set_s, &fetch, &at]);
            if group.is_some() {
                NODE_PAGE_FIRST_GROUP_SQL
            } else {
                NODE_PAGE_FIRST_SQL
            }
        }
        (true, false) => {
            binds.extend::<[&dyn ToSql; 6]>([
                &set_b,
                &set_s,
                &after_rank,
                &sort,
                &after_id,
                &fetch,
            ]);
            if group.is_some() {
                NODE_PAGE_AFTER_GROUP_SQL
            } else {
                NODE_PAGE_AFTER_SQL
            }
        }
        (true, true) => {
            binds.extend::<[&dyn ToSql; 6]>([
                &set_b,
                &set_s,
                &after_rank,
                &sort,
                &after_id,
                &fetch,
            ]);
            if group.is_some() {
                NODE_PAGE_BEFORE_GROUP_SQL
            } else {
                NODE_PAGE_BEFORE_SQL
            }
        }
    };
    // 그룹 JSON 은 마지막 번호 인자 (첫 페이지 ?11, 다음·이전 ?13)
    if let Some(g) = &group {
        binds.push(g);
    }
    // (asset_id, sort_key, rank)
    let rows: Vec<(i64, String, i64)> = {
        let mut stmt = conn.prepare_cached(sql)?;
        let mapped = stmt.query_map(binds.as_slice(), |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        mapped.collect::<Result<_, _>>()?
    };

    Ok(finish(rows, req, cursor.as_ref(), at, total, generation))
}

/// 뒷처리 — 잘라내기·(역방향) 뒤집기·`start_offset`·다음/이전 커서. 노드·가상 노드 공용.
/// `rows` 는 `(asset_id, sort_key, rank)` 이고 `fetch = limit + 1` 행까지 담겨 있을 수 있다 (초과분은 `more` 신호)
pub(super) fn finish(
    mut rows: Vec<(i64, String, i64)>,
    req: &PageRequest,
    cursor: Option<&Cursor>,
    at: i64,
    total: i64,
    generation: i64,
) -> StructPage {
    let more = rows.len() > req.limit;
    rows.truncate(req.limit);
    let start_offset = match (cursor, req.backward) {
        (None, _) => at,
        (Some(c), false) => c.o + 1,
        (Some(c), true) => {
            rows.reverse();
            (c.o - rows.len() as i64).max(0)
        }
    };
    let cursor_at =
        |i: usize| encode_cursor(rows[i].2, &rows[i].1, rows[i].0, start_offset + i as i64);
    let next_cursor = match (rows.is_empty(), req.backward) {
        (true, _) => None,
        (false, false) => more.then(|| cursor_at(rows.len() - 1)),
        (false, true) => Some(cursor_at(rows.len() - 1)),
    };
    let prev_cursor = (!rows.is_empty() && start_offset > 0).then(|| cursor_at(0));
    StructPage {
        ids: rows.iter().map(|r| r.0).collect(),
        total,
        next_cursor,
        prev_cursor,
        start_offset,
        generation,
    }
}

#[cfg(test)]
mod tests {
    //! 분류: Happy / Validation (손상 커서) / Boundary (패딩 길이 0·1·2)
    use super::*;

    #[test]
    fn t_pstruct_13a_cursor_roundtrips_and_rejects_foreign_or_corrupt_text() {
        for sort in ["", "0000000001", "한글 정렬", "a\u{1f}b"] {
            let text = encode_cursor(3, sort, 42, 7);
            assert!(text.starts_with(CURSOR_PREFIX) && !text.contains('='));
            let c = decode_cursor(&text).unwrap();
            assert_eq!((c.r, c.s.as_str(), c.a, c.o), (3, sort, 42, 7));
        }
        for bad in [
            "",
            "st1:",
            "st1:***",
            "st2:abcd",
            "abcd",
            "st1:e30",
            "st1:eyJzIjoiIn0",
        ] {
            assert!(
                matches!(decode_cursor(bad), Err(IngestError::InvalidInput("cursor"))),
                "{bad}"
            );
        }
    }

    #[test]
    fn t_pstruct_13b_base64url_matches_known_vectors() {
        assert_eq!(b64_encode(b""), "");
        assert_eq!(b64_encode(b"f"), "Zg");
        assert_eq!(b64_encode(b"fo"), "Zm8");
        assert_eq!(b64_encode(b"foo"), "Zm9v");
        assert_eq!(b64_encode(&[0xfb, 0xff]), "-_8");
        assert_eq!(b64_decode("Zm9v").unwrap(), b"foo");
        assert_eq!(b64_decode("Zg").unwrap(), b"f");
        assert!(b64_decode("Z").is_none());
    }
}
