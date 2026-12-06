//! 구성 결과의 외부 메타 `ref` (명세 §4.5·§17.3) — 검증은 DB 접근 전에, 쓰기는 `record_member` 와 **같은 트랜잭션**에서 한다.
//!
//! 위치별 허용 형태: `path[0].ref` = 없음·`null`·`{source:"tmdb", type, id, review?}`, `path[1].ref` = 없음·`null`·`{source:"tmdb", season}`,
//! `path[2..]` 불가, 최상위 `ref` = 없음·`null`·`{source:"tmdb", season, episode?}`. 생략 = 이전 값 유지, `null` = 연결 없음(자동 연결은 `state='unlinked'`·`tmdb_id` NULL 행으로 기록 — 행 없음은
//! "판단 전" 이다. 시즌 번호는 삭제. 사용자 고정 연결은 불변). `path[0].ref.type` 은 노드 분류가 아니라 플러그인이 고른 결과의 종류이고, 유효 연결이 `movie` 이면
//! 저장된 시즌·회차 번호는 남기되 시즌 요청은 만들지 않는다(`tv` 로 바뀌면 다음 기록·보수 패스가 다시 요청한다).
//! 이 파일에 SQL 문자열은 없다(`mam_db::tmdb`).

use mam_db::plugin_struct::KEY_SEP;
use mam_db::tmdb::MediaType;
use mam_db::tmdb::links::{LinkState, link_get, link_upsert_auto};
use mam_db::tmdb::refs::{
    episode_ref_delete, episode_ref_upsert, season_ref_delete, season_ref_get, season_ref_upsert,
};
use mam_db::tmdb::requests::ReqState;
use mam_core::tmdb::reqspec::{self, NodeRef, SETTLE_MS};
use mam_core::tmdb::{query, store};
use rusqlite::Transaction;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use crate::record::RecordError;

/// 절대 상한 — `tmdb_*` CHECK 와 같다
const MAX_TMDB_ID: i64 = i32::MAX as i64;
const MAX_SEASON: i64 = 1000;
const MAX_EPISODE: i64 = 10_000;

fn invalid() -> RecordError {
    RecordError::OutputInvalid("invalid ref")
}

/// 키가 없음 / `null` / 값 — `Option<Option<Value>>` 로 받는다
pub(crate) type RawRef = Option<Option<Value>>;

/// serde `deserialize_with` — 키가 있으면 `Some(..)`(값이 `null` 이면 `Some(None)`), 없으면 `default` 의 `None`
pub(crate) fn double_option<'de, D: Deserializer<'de>>(d: D) -> Result<RawRef, D::Error> {
    Option::<Value>::deserialize(d).map(Some)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tri<T> {
    /// 생략 — 저장된 값 유지
    Keep,
    /// `null` — 자동 연결은 unlinked 행으로, 시즌 번호는 삭제
    Clear,
    Set(T),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WorkRef {
    pub media: MediaType,
    pub id: i64,
    pub review: bool,
}

/// 검증을 마친 `ref` 묶음. 최상위 `ref` 가 없거나 `null` 이면 `episode` 는 `None`(그 자산의 회차 행 삭제)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Refs {
    pub work: Tri<WorkRef>,
    pub season: Tri<i64>,
    pub episode: Option<(i64, Option<i64>)>,
}

impl Default for Refs {
    fn default() -> Self {
        Self {
            work: Tri::Keep,
            season: Tri::Keep,
            episode: None,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawWork {
    source: String,
    #[serde(rename = "type")]
    kind: String,
    id: i64,
    review: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSeason {
    source: String,
    season: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEpisode {
    source: String,
    season: i64,
    episode: Option<i64>,
}

fn work(v: &Value) -> Result<WorkRef, RecordError> {
    let raw: RawWork = serde_json::from_value(v.clone()).map_err(|_| invalid())?;
    let media = MediaType::parse(&raw.kind).ok_or_else(invalid)?;
    if raw.source != "tmdb" || !(1..=MAX_TMDB_ID).contains(&raw.id) {
        return Err(invalid());
    }
    Ok(WorkRef {
        media,
        id: raw.id,
        review: raw.review.unwrap_or(false),
    })
}

fn season(v: &Value) -> Result<i64, RecordError> {
    let raw: RawSeason = serde_json::from_value(v.clone()).map_err(|_| invalid())?;
    if raw.source != "tmdb" || !(0..=MAX_SEASON).contains(&raw.season) {
        return Err(invalid());
    }
    Ok(raw.season)
}

fn episode(v: &Value) -> Result<(i64, Option<i64>), RecordError> {
    let raw: RawEpisode = serde_json::from_value(v.clone()).map_err(|_| invalid())?;
    let ok = raw.source == "tmdb"
        && (0..=MAX_SEASON).contains(&raw.season)
        && raw.episode.is_none_or(|e| (0..=MAX_EPISODE).contains(&e));
    if ok {
        Ok((raw.season, raw.episode))
    } else {
        Err(invalid())
    }
}

fn tri<T>(
    raw: Option<&RawRef>,
    parse: fn(&Value) -> Result<T, RecordError>,
) -> Result<Tri<T>, RecordError> {
    match raw {
        None | Some(None) => Ok(Tri::Keep),
        Some(Some(None)) => Ok(Tri::Clear),
        Some(Some(Some(v))) => parse(v).map(Tri::Set),
    }
}

/// 검증 (DB 전). 어디에든 `ref` 키(`null` 포함)가 있는데 `meta.tmdb` 가 허용되지 않았으면 모양을 보기 전에 거부한다
pub(crate) fn parse_refs(
    steps: &[&RawRef],
    top: &RawRef,
    meta_allowed: bool,
) -> Result<Refs, RecordError> {
    let present = top.is_some() || steps.iter().any(|r| r.is_some());
    if !present {
        return Ok(Refs::default());
    }
    if !meta_allowed {
        return Err(RecordError::OutputInvalid("ref requires meta.tmdb"));
    }
    if steps.iter().skip(2).any(|r| r.is_some()) {
        return Err(invalid());
    }
    let work = tri(steps.first().copied(), work)?;
    let season = tri(steps.get(1).copied(), season)?;
    if let (Tri::Set(w), Tri::Set(_)) = (work, season)
        && w.media == MediaType::Movie
    {
        return Err(invalid());
    }
    let episode = match top {
        Some(Some(v)) => Some(self::episode(v)?),
        _ => None,
    };
    Ok(Refs {
        work,
        season,
        episode,
    })
}

/// 쓰기에 필요한 맥락 — `lang` 이 `None` 이면(TMDB 서비스 없음) 요청 행은 만들지 않고 연결·번호만 쓴다
pub(crate) struct RefWrite<'a> {
    pub plugin_ref: i64,
    pub provider_ref: i64,
    pub provider: &'a str,
    pub asset_id: i64,
    pub keys: &'a [&'a str],
    pub lang: Option<&'static str>,
    pub now: i64,
}

fn join(parent: &str, key: &str) -> String {
    format!("{parent}{KEY_SEP}{key}")
}

/// 연결·시즌/회차 번호를 쓰고 필요한 상세·시즌 요청을 `deferred(settle)` 로 넣는다. `refs` 없이도(`Refs::default`) 회차 행은 정리한다
pub(crate) fn apply_refs(tx: &Transaction<'_>, w: &RefWrite<'_>, refs: &Refs) -> Result<(), RecordError> {
    let (pr, vr, now) = (w.plugin_ref, w.provider_ref, w.now);
    match refs.episode {
        Some((s, e)) => {
            episode_ref_upsert(tx, pr, vr, w.asset_id, s, e, now)?;
        }
        None => {
            episode_ref_delete(tx, pr, vr, w.asset_id)?;
        }
    }
    let Some(k1) = w.keys.first().copied() else {
        return Ok(());
    };
    let k2 = w.keys.get(1).map(|k| join(k1, k));
    match refs.work {
        Tri::Keep => {}
        Tri::Clear => {
            // `null` = "연결 없음" 판단 — 행을 지우면 "판단 전"(행 없음)과 구분되지 않는다. 같은 값이면 쓰지 않고 사용자 고정은 덮지 않는다
            link_upsert_auto(tx, pr, vr, k1, LinkState::Unlinked, None, now)?;
        }
        Tri::Set(t) => {
            let state = if t.review {
                LinkState::Review
            } else {
                LinkState::Linked
            };
            link_upsert_auto(tx, pr, vr, k1, state, Some((t.media, t.id)), now)?;
        }
    }
    match (refs.season, &k2) {
        (Tri::Set(s), Some(k2)) => {
            season_ref_upsert(tx, pr, vr, k2, s, now)?;
        }
        (Tri::Clear, Some(k2)) => {
            season_ref_delete(tx, pr, vr, k2)?;
        }
        _ => {}
    }
    if refs.work == Tri::Keep && refs.season == Tri::Keep {
        return Ok(());
    }
    let Some(lang) = w.lang else {
        return Ok(());
    };
    // 유효 연결 = 사용자 고정이 있으면 그것, 없으면 방금 쓴 자동 연결. 요청은 `linked` 일 때만 (review 는 포스터·상세를 받지 않는다)
    let target = link_get(tx, pr, vr, k1)?
        .filter(|l| l.state == LinkState::Linked)
        .and_then(|l| l.target);
    let Some((media, id)) = target else {
        return Ok(());
    };
    let node = NodeRef {
        p: w.provider.to_owned(),
        k: k1.to_owned(),
    };
    let settle = now + SETTLE_MS;
    if matches!(refs.work, Tri::Set(_))
        && store::read(tx, pr, &query::detail_key(media, id, lang), now)?.is_none()
        && let Some(spec) = reqspec::detail(media, id, lang, Some(&node), false)
    {
        spec.insert(tx, pr, ReqState::Deferred, settle, now)?;
    }
    // 시즌 요청 — `tv` 연결일 때만. 영화면 저장된 시즌 번호는 남기고 요청만 건너뛴다
    if media == MediaType::Tv
        && let Some(k2) = &k2
        && let Some(n) = season_ref_get(tx, pr, vr, k2)?
        && store::read(tx, pr, &query::season_key(id, n, lang), now)?.is_none()
        && let Some(spec) = reqspec::season(id, n, lang, Some(&node), false)
    {
        spec.insert(tx, pr, ReqState::Deferred, settle, now)?;
    }
    Ok(())
}
