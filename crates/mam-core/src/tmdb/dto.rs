//! 축소 응답 DTO — 캐시 본문(JSON)과 IPC·게이트웨이가 읽는 형태 (명세 §5.5·§17). 변환(`trim`)과 D10 언어 보충 규칙을 함께 둔다.

use mam_db::tmdb::MediaType;
use serde::{Deserialize, Serialize};

/// TMDB 작품 종류 (`tv`·`movie`) ↔ 문자열 직렬화
mod media_str {
    use mam_db::tmdb::MediaType;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(m: &MediaType, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(m.as_str())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<MediaType, D::Error> {
        let s = String::deserialize(d)?;
        MediaType::parse(&s).ok_or_else(|| serde::de::Error::custom("unknown media type"))
    }
}

/// 검색 후보 (`type` = TMDB `media_type` — 노드 분류가 아니다)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    pub id: i64,
    #[serde(rename = "type", with = "media_str")]
    pub media_type: MediaType,
    pub title: String,
    pub original_title: String,
    pub original_language: String,
    pub year: Option<i32>,
    pub origin_country: Vec<String>,
    pub vote_count: i64,
    pub popularity: f64,
}

/// 캐시 본문 `{"results":[...]}`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchBody {
    pub results: Vec<Candidate>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeasonSummary {
    pub season_number: i64,
    pub episode_count: i64,
    pub name: String,
}

/// 상세 — `poster_path` 는 `/` 를 뗀 파일명 (`image_source` 정규식을 통과한 값만, 아니면 `None`)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Detail {
    pub id: i64,
    #[serde(rename = "type", with = "media_str")]
    pub media_type: MediaType,
    pub title: String,
    pub original_title: String,
    pub year: Option<i32>,
    pub genres: Vec<String>,
    pub overview: String,
    pub vote_average: f64,
    pub vote_count: i64,
    pub number_of_seasons: Option<i64>,
    pub seasons: Vec<SeasonSummary>,
    pub poster_path: Option<String>,
    pub cast: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Episode {
    pub episode_number: i64,
    pub name: String,
    pub air_date: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Season {
    pub season_number: i64,
    pub episodes: Vec<Episode>,
}

impl Detail {
    /// D10 — 제목·줄거리가 빈 필드만 `other`(en-US) 값으로 채운다. 채웠으면 `true`
    pub fn fill_blank_from(&mut self, other: &Detail) -> bool {
        let mut changed = false;
        if self.title.is_empty() && !other.title.is_empty() {
            self.title = other.title.clone();
            changed = true;
        }
        if self.overview.is_empty() && !other.overview.is_empty() {
            self.overview = other.overview.clone();
            changed = true;
        }
        changed
    }

    /// 보충이 필요한가 (`overview` 또는 제목이 빔)
    pub fn needs_fill(&self) -> bool {
        self.overview.is_empty() || self.title.is_empty()
    }
}

impl Season {
    /// D10 — 이름이 빈 회차만 `other` 의 같은 회차 이름으로 채운다
    pub fn fill_blank_from(&mut self, other: &Season) -> bool {
        let mut changed = false;
        for e in self.episodes.iter_mut().filter(|e| e.name.is_empty()) {
            if let Some(o) = other
                .episodes
                .iter()
                .find(|o| o.episode_number == e.episode_number && !o.name.is_empty())
            {
                e.name = o.name.clone();
                changed = true;
            }
        }
        changed
    }

    pub fn needs_fill(&self) -> bool {
        self.episodes.iter().any(|e| e.name.is_empty())
    }
}
