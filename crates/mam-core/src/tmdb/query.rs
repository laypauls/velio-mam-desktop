//! 호스트 쪽 쿼리 가드와 캐시·요청 키 조립 (명세 §5.2·§5.3).
//!
//! 목적: 플러그인 결함이 경로·파일 이름을 그대로 TMDB 로 보내는 것을 막는다. 연도 파라미터는 쓰지 않는다(Q13).

use unicode_normalization::UnicodeNormalization;

use mam_db::tmdb::MediaType;

pub const MAX_QUERY_CHARS: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryReject {
    Empty,
    TooLong,
    ControlChar,
    PathLike,
    FileName,
}

const MEDIA_EXTS: [&str; 12] = [
    "mkv", "mp4", "avi", "mov", "wmv", "ts", "m2ts", "webm", "flv", "mpg", "mpeg", "m4v",
];

/// NFKC → trim → 연속 공백 1개 → 1..=100자, 제어문자·`/`·`\`·드라이브 접두·미디어 확장자 끝 거부. 통과한 정리 문자열을 돌려준다
pub fn validate_query(raw: &str) -> Result<String, QueryReject> {
    let nfkc: String = raw.nfkc().collect();
    let collapsed = nfkc.split_whitespace().collect::<Vec<_>>().join(" ");
    let n = collapsed.chars().count();
    if n == 0 {
        return Err(QueryReject::Empty);
    }
    if n > MAX_QUERY_CHARS {
        return Err(QueryReject::TooLong);
    }
    if collapsed.chars().any(char::is_control) {
        return Err(QueryReject::ControlChar);
    }
    if collapsed.contains(['/', '\\']) {
        return Err(QueryReject::PathLike);
    }
    let b = collapsed.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        return Err(QueryReject::PathLike);
    }
    if let Some((_, ext)) = collapsed.rsplit_once('.')
        && MEDIA_EXTS.iter().any(|e| ext.eq_ignore_ascii_case(e))
    {
        return Err(QueryReject::FileName);
    }
    Ok(collapsed)
}

/// 캐시 키·요청 본문에 쓰는 정규형 — 검증을 통과한 문자열의 소문자
pub fn normalize(validated: &str) -> String {
    validated.to_lowercase()
}

/// 검색 `s1:multi:{lang}:{norm}` (명세 §17 — tv·movie 분리 검색 키는 없다)
pub fn search_key(lang: &str, norm: &str) -> String {
    format!("s1:multi:{lang}:{norm}")
}

/// 상세 `d1:{tv|movie}:{id}:{lang}` — id 는 종류별 이름공간이다
pub fn detail_key(media: MediaType, id: i64, lang: &str) -> String {
    format!("d1:{}:{id}:{lang}", media.as_str())
}

/// 시즌 `n1:{id}:{season}:{lang}`
pub fn season_key(tv_id: i64, season: i64, lang: &str) -> String {
    format!("n1:{tv_id}:{season}:{lang}")
}

/// 포스터 요청 `p1:{w342/<파일명>}` (요청 키만 — 결과는 `plugin_images`)
pub fn poster_key(source_ref: &str) -> String {
    format!("p1:{source_ref}")
}

/// 상세 키의 같은 작품 모든 언어 범위 `[lo, hi)` — `d1:tv:1399:` ~ `d1:tv:1399;`
pub fn detail_key_range(media: MediaType, id: i64) -> (String, String) {
    (
        format!("d1:{}:{id}:", media.as_str()),
        format!("d1:{}:{id};", media.as_str()),
    )
}
