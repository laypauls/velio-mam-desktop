//! 장면 검색의 순수 함수 — 구간 병합·파일 묶음 정렬·페이지·커서 (I/O 없음, 설계 §2 3·5·6).

use std::hash::{Hash, Hasher};

/// 이 간격(ms) 이하로 떨어진 인접 구간은 한 장면으로 합친다.
pub(crate) const MERGE_GAP_MS: i64 = 2_000;
/// 합친 장면의 최대 길이(ms).
pub(crate) const MERGE_SPAN_MS: i64 = 60_000;
/// 사이에 비일치 구간이 있을 때의 텍스트 구분자.
const SEP_ADJACENT: &str = " ";
const SEP_GAP: &str = " … ";

/// 색인 적중 한 구간 (`text` 는 NFKC 정규화된 문자열, `highlights` 는 그 안의 UTF-16 범위).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RawHit {
    pub asset_id: u64,
    pub seq: u64,
    pub start_ms: i64,
    pub end_ms: i64,
    pub score: f32,
    pub text: String,
    pub highlights: Vec<[u32; 2]>,
}

/// 병합된 장면.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Moment {
    pub asset_id: u64,
    pub start_ms: i64,
    pub end_ms: i64,
    pub score: f32,
    pub text: String,
    pub highlights: Vec<[u32; 2]>,
    last_seq: u64,
}

impl Moment {
    pub(crate) fn len_ms(&self) -> i64 {
        self.end_ms - self.start_ms
    }
}

fn utf16_len(s: &str) -> u32 {
    s.encode_utf16().count() as u32
}

impl From<RawHit> for Moment {
    fn from(h: RawHit) -> Self {
        Self {
            asset_id: h.asset_id,
            start_ms: h.start_ms,
            end_ms: h.end_ms,
            score: h.score,
            last_seq: h.seq,
            text: h.text,
            highlights: h.highlights,
        }
    }
}

impl Moment {
    /// `next`(같은 자산, 더 뒤) 를 합친다. 점수는 최대, 텍스트는 seq 연속이면 공백 / 아니면 ` … `, 하이라이트는 오프셋을 옮긴다.
    fn absorb(&mut self, next: RawHit) {
        let sep = if next.seq == self.last_seq + 1 {
            SEP_ADJACENT
        } else {
            SEP_GAP
        };
        let shift = utf16_len(&self.text) + utf16_len(sep);
        self.text.push_str(sep);
        self.text.push_str(&next.text);
        self.highlights
            .extend(next.highlights.iter().map(|r| [r[0] + shift, r[1] + shift]));
        self.end_ms = self.end_ms.max(next.end_ms);
        self.score = self.score.max(next.score);
        self.last_seq = next.seq;
    }

    fn can_absorb(&self, next: &RawHit) -> bool {
        next.start_ms - self.end_ms <= MERGE_GAP_MS && next.end_ms - self.start_ms <= MERGE_SPAN_MS
    }
}

/// 자산·시작 시각 순으로 훑으며 인접 구간을 합친다 (간격 ≤ 2초, 합친 길이 ≤ 60초).
pub(crate) fn merge(mut hits: Vec<RawHit>) -> Vec<Moment> {
    hits.sort_by(|a, b| (a.asset_id, a.start_ms, a.seq).cmp(&(b.asset_id, b.start_ms, b.seq)));
    let mut out: Vec<Moment> = Vec::with_capacity(hits.len());
    for h in hits {
        match out.last_mut() {
            Some(cur) if cur.asset_id == h.asset_id && cur.can_absorb(&h) => cur.absorb(h),
            _ => out.push(h.into()),
        }
    }
    out
}

/// 한 파일의 장면 묶음 (장면은 시각 오름차순).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FileGroup {
    pub asset_id: u64,
    pub moments: Vec<Moment>,
    pub max_score: f32,
}

/// 장면 길이 필터(병합 후)를 적용하고 파일별로 묶는다. 장면이 모두 걸러진 파일은 없앤다.
pub(crate) fn group_by_file(
    moments: Vec<Moment>,
    min_ms: Option<i64>,
    max_ms: Option<i64>,
) -> Vec<FileGroup> {
    let mut groups: Vec<FileGroup> = Vec::new();
    for m in moments {
        if min_ms.is_some_and(|min| m.len_ms() < min) || max_ms.is_some_and(|max| m.len_ms() > max)
        {
            continue;
        }
        match groups.last_mut() {
            Some(g) if g.asset_id == m.asset_id => {
                g.max_score = g.max_score.max(m.score);
                g.moments.push(m);
            }
            _ => groups.push(FileGroup {
                asset_id: m.asset_id,
                max_score: m.score,
                moments: vec![m],
            }),
        }
    }
    groups
}

/// 관련도 순: 묶음 최대 점수 내림차순, 같으면 asset_id 오름차순.
pub(crate) fn sort_by_relevance(groups: &mut [FileGroup]) {
    groups.sort_by(|a, b| {
        b.max_score
            .total_cmp(&a.max_score)
            .then(a.asset_id.cmp(&b.asset_id))
    });
}

/// 키 오름차순(같으면 asset_id). `key` 가 `None` 이면 맨 뒤.
pub(crate) fn sort_by_key_asc<K: Ord>(
    groups: &mut [FileGroup],
    key: impl Fn(&FileGroup) -> Option<K>,
) {
    groups.sort_by(|a, b| {
        let (ka, kb) = (key(a), key(b));
        match (ka, kb) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        }
        .then(a.asset_id.cmp(&b.asset_id))
    });
}

/// 키 내림차순(같으면 asset_id 오름차순). `key` 가 `None` 이면 맨 뒤.
pub(crate) fn sort_by_key_desc<K: Ord>(
    groups: &mut [FileGroup],
    key: impl Fn(&FileGroup) -> Option<K>,
) {
    groups.sort_by(|a, b| {
        let (ka, kb) = (key(a), key(b));
        match (ka, kb) {
            (Some(x), Some(y)) => y.cmp(&x),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        }
        .then(a.asset_id.cmp(&b.asset_id))
    });
}

/// 한 페이지 = 파일 묶음 `[offset, offset+limit)`. 묶음은 쪼개지지 않는다. (끝 위치, 다음 offset)
pub(crate) fn page_range(
    total_files: usize,
    offset: usize,
    limit: usize,
) -> (usize, Option<usize>) {
    let end = offset.saturating_add(limit).min(total_files);
    (end, (end < total_files).then_some(end))
}

/// 커서 = `m1.<구간 세대 hex>.<지문 hex>.<파일 offset hex>`.
pub(crate) fn encode_cursor(generation: u64, fingerprint: u64, offset: usize) -> String {
    format!("m1.{generation:x}.{fingerprint:x}.{offset:x}")
}

/// 형식이 맞지 않으면 `None`. 세대·지문 대조는 호출자가 한다.
pub(crate) fn decode_cursor(s: &str) -> Option<(u64, u64, usize)> {
    let mut it = s.split('.');
    if it.next()? != "m1" {
        return None;
    }
    let generation = u64::from_str_radix(it.next()?, 16).ok()?;
    let fingerprint = u64::from_str_radix(it.next()?, 16).ok()?;
    let offset = usize::from_str_radix(it.next()?, 16).ok()?;
    it.next()
        .is_none()
        .then_some((generation, fingerprint, offset))
}

/// 질의·필터·범위·정렬·모드·장면 길이의 지문 (같은 프로세스 안에서만 비교한다 — 세대가 시작 시각을 담는다).
pub(crate) fn fingerprint(parts: &[&str]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for p in parts {
        p.hash(&mut h);
        0xffu8.hash(&mut h);
    }
    h.finish()
}

#[cfg(test)]
#[path = "moment_merge_tests.rs"]
mod tests;
