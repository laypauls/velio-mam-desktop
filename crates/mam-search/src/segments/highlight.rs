//! 하이라이트 위치 계산 — SnippetGenerator(조각·HTML)를 쓰지 않고 분석기 토큰 범위를 직접 쓴다.
//! 위치는 **NFKC 정규화된 텍스트** 안의 UTF-16 코드 유닛 `[시작, 끝)` 이다 (JS 문자열 인덱스와 같다).

use std::collections::HashSet;

use crate::analyzer::{Kind, tokenize};
use crate::error::Result;

/// `normalized`(이미 `preprocess::normalize` 를 거친 텍스트) 안에서 질의 토큰과 같은 형태소의 범위.
/// 겹치거나 맞닿은 범위는 합친다.
pub fn highlight_ranges(normalized: &str, query_tokens: &HashSet<String>) -> Result<Vec<[u32; 2]>> {
    if query_tokens.is_empty() || normalized.is_empty() {
        return Ok(Vec::new());
    }
    // 바이트 위치 -> UTF-16 위치 (문자 경계마다 한 번에 계산)
    let mut utf16_at = vec![0u32; normalized.len() + 1];
    let mut acc = 0u32;
    for (i, c) in normalized.char_indices() {
        for slot in utf16_at.iter_mut().skip(i).take(c.len_utf8()) {
            *slot = acc;
        }
        acc += c.len_utf16() as u32;
    }
    utf16_at[normalized.len()] = acc;

    let mut ranges: Vec<[u32; 2]> = tokenize(Kind::Korean, normalized)?
        .into_iter()
        .filter(|(t, from, to)| query_tokens.contains(t) && from < to && *to <= normalized.len())
        .map(|(_, from, to)| [utf16_at[from], utf16_at[to]])
        .collect();
    ranges.sort_unstable();
    let mut merged: Vec<[u32; 2]> = Vec::with_capacity(ranges.len());
    for r in ranges {
        match merged.last_mut() {
            Some(last) if r[0] <= last[1] => last[1] = last[1].max(r[1]),
            _ => merged.push(r),
        }
    }
    Ok(merged)
}
