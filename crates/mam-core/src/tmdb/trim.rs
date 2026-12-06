//! 응답 → 축소 DTO (명세 §5.5·§17) — 호스트가 쓰는 필드만 남기고 문자열은 정리·길이 제한한다.
//! 필수 필드(`results` 배열·상세 `id`)가 없으면 `None` (호출자가 `InvalidResponse` 로 바꾼다).

use serde_json::Value;

use mam_db::tmdb::MediaType;

pub use super::dto::{Candidate, Detail, Episode, SearchBody, Season, SeasonSummary};

pub const MAX_RESULTS: usize = 20;
const MAX_GENRES: usize = 8;
const MAX_SEASONS: usize = 100;
const MAX_EPISODES: usize = 400;
const MAX_CAST: usize = 10;

fn is_format_char(c: char) -> bool {
    matches!(c as u32, 0xAD | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2064 | 0x2066..=0x206F | 0xFEFF)
}

/// 제어 문자·줄/문단 구분자 → 공백, 서식 문자 제거, 양끝 공백 제거, `max` 자로 자른다
pub fn clean_text(s: &str, max: usize) -> String {
    let cleaned: String = s
        .chars()
        .filter(|c| !is_format_char(*c))
        .map(|c| {
            if c.is_control() || c == '\u{2028}' || c == '\u{2029}' {
                ' '
            } else {
                c
            }
        })
        .collect();
    cleaned.trim().chars().take(max).collect()
}

fn text(v: &Value, key: &str, max: usize) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .map(|s| clean_text(s, max))
        .unwrap_or_default()
}

fn int(v: &Value, key: &str) -> Option<i64> {
    v.get(key).and_then(Value::as_i64)
}

fn float(v: &Value, key: &str) -> f64 {
    v.get(key)
        .and_then(Value::as_f64)
        .filter(|f| f.is_finite())
        .unwrap_or(0.0)
}

/// TMDB id 범위 (`tmdb_links` CHECK 와 같다)
fn valid_id(id: i64) -> bool {
    (1..=i64::from(i32::MAX)).contains(&id)
}

/// `YYYY-MM-DD` 앞 4자리 → 연도
fn year_of(date: &str) -> Option<i32> {
    let y: i32 = date.get(..4)?.parse().ok()?;
    (1800..=2200).contains(&y).then_some(y)
}

fn countries(v: &Value) -> Vec<String> {
    v.get("origin_country")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .filter(|c| {
                    (1..=8).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_alphabetic())
                })
                .take(5)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// `/3/search/multi` 응답 → page 1 중 `media_type ∈ {tv, movie}` 만 최대 20개. `results` 가 배열이 아니면 `None`
pub fn search_multi(body: &Value) -> Option<Vec<Candidate>> {
    let results = body.get("results")?.as_array()?;
    let mut out = Vec::new();
    for item in results {
        let Some(media) = item
            .get("media_type")
            .and_then(Value::as_str)
            .and_then(MediaType::parse)
        else {
            continue; // person·그 밖·media_type 없음
        };
        let Some(id) = int(item, "id").filter(|id| valid_id(*id)) else {
            continue;
        };
        let (t, o, d) = match media {
            MediaType::Tv => ("name", "original_name", "first_air_date"),
            MediaType::Movie => ("title", "original_title", "release_date"),
        };
        out.push(Candidate {
            id,
            media_type: media,
            title: text(item, t, 200),
            original_title: text(item, o, 200),
            original_language: text(item, "original_language", 8),
            year: item.get(d).and_then(Value::as_str).and_then(year_of),
            origin_country: countries(item),
            vote_count: int(item, "vote_count").unwrap_or(0).max(0),
            popularity: float(item, "popularity"),
        });
        if out.len() == MAX_RESULTS {
            break;
        }
    }
    Some(out)
}

/// 상세 응답 → [`Detail`]. 요청한 `id` 와 응답 `id` 가 다르면 `None`
pub fn detail(body: &Value, media: MediaType, want_id: i64) -> Option<Detail> {
    if int(body, "id")? != want_id {
        return None;
    }
    let (t, o, d) = match media {
        MediaType::Tv => ("name", "original_name", "first_air_date"),
        MediaType::Movie => ("title", "original_title", "release_date"),
    };
    let genres = body
        .get("genres")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|g| text(g, "name", 40))
                .filter(|n| !n.is_empty())
                .take(MAX_GENRES)
                .collect()
        })
        .unwrap_or_default();
    let seasons = body
        .get("seasons")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|s| {
                    Some(SeasonSummary {
                        season_number: int(s, "season_number")
                            .filter(|n| (0..=1000).contains(n))?,
                        episode_count: int(s, "episode_count").unwrap_or(0).max(0),
                        name: text(s, "name", 200),
                    })
                })
                .take(MAX_SEASONS)
                .collect()
        })
        .unwrap_or_default();
    let cast = body
        .pointer("/credits/cast")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|c| text(c, "name", 100))
                .filter(|n| !n.is_empty())
                .take(MAX_CAST)
                .collect()
        })
        .unwrap_or_default();
    Some(Detail {
        id: want_id,
        media_type: media,
        title: text(body, t, 200),
        original_title: text(body, o, 200),
        year: body.get(d).and_then(Value::as_str).and_then(year_of),
        genres,
        overview: text(body, "overview", 2000),
        vote_average: float(body, "vote_average"),
        vote_count: int(body, "vote_count").unwrap_or(0).max(0),
        number_of_seasons: int(body, "number_of_seasons").filter(|n| (0..=1000).contains(n)),
        seasons,
        poster_path: body
            .get("poster_path")
            .and_then(Value::as_str)
            .and_then(super::image_source::poster_file),
        cast,
    })
}

/// 시즌 응답 → [`Season`]
pub fn season(body: &Value, want_season: i64) -> Option<Season> {
    let n = int(body, "season_number").unwrap_or(want_season);
    if n != want_season {
        return None;
    }
    let episodes = body
        .get("episodes")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|e| {
                    Some(Episode {
                        episode_number: int(e, "episode_number")
                            .filter(|n| (0..=10_000).contains(n))?,
                        name: text(e, "name", 200),
                        air_date: e
                            .get("air_date")
                            .and_then(Value::as_str)
                            .map(|s| clean_text(s, 10))
                            .filter(|s| !s.is_empty()),
                    })
                })
                .take(MAX_EPISODES)
                .collect()
        })
        .unwrap_or_default();
    Some(Season {
        season_number: n,
        episodes,
    })
}
