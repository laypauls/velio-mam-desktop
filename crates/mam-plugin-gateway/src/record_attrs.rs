//! 구성 결과의 `attrs` (명세 §2.2) — `shape` 를 선언한 구성 provider 전용 구조 정보. **`meta.tmdb` 권한과 무관하게** 저장한다
//! (권한이 없어도 시즌·회차 번호가 사라지지 않게). 검증은 DB 접근 전에, 쓰기는 `record_member` 와 **같은 트랜잭션**에서 한다.
//!
//! 위치별 허용 형태 (허용 키·깊이는 `mam_plugin_manifest::ShapeDef` 가 정한다 — `series`):
//!
//! | 위치 | 생략 | `null` | 객체 |
//! |---|---|---|---|
//! | `path[1].attrs` | 저장값 유지 | 시즌 번호 삭제 | `{season}` upsert |
//! | 최상위 `attrs` | 회차 행 삭제 | 회차 행 삭제 | `{season, episode?}` upsert |
//!
//! 저장 위치는 `tmdb_season_refs`(노드 `path[1]`)·`tmdb_episode_refs`(자산) — 구성 플러그인 키(ADR-G). 레거시 `ref` 와 같은 위치에
//! 함께 쓸 수 없다(`OutputInvalid`). 이 파일에 SQL 문자열은 없다(`mam_db::tmdb::refs`).

use mam_db::plugin_struct::KEY_SEP;
use mam_db::tmdb::refs::{
    episode_ref_delete, episode_ref_upsert, season_ref_delete, season_ref_upsert,
};
use mam_plugin_manifest::shape_def;
use rusqlite::Transaction;
use serde_json::Value;

use crate::record::RecordError;
use crate::record_ref::{RawRef, Refs, Tri};

const MAX_SEASON: i64 = 1000;
const MAX_EPISODE: i64 = 10_000;

fn invalid(m: &'static str) -> RecordError {
    RecordError::OutputInvalid(m)
}

/// 검증을 마친 `attrs`. `shape` 를 선언한 provider 의 결과에만 있다 — 생략도 값이다(최상위 생략 = 회차 행 삭제)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Attrs {
    /// `path[1].attrs` — 생략 `Keep` / `null` `Clear` / 객체 `Set`
    pub season: Tri<i64>,
    /// 최상위 `attrs` 객체 `(season, episode)` — 생략·`null` 이면 `None`(그 자산의 회차 행 삭제)
    pub episode: Option<(i64, Option<i64>)>,
}

impl Attrs {
    /// 아무 `attrs` 도 내지 않은 결과 (`null` 구성 밖 결과 포함)
    pub(crate) fn omitted() -> Self {
        Self {
            season: Tri::Keep,
            episode: None,
        }
    }
}

/// 한 위치의 `(attrs, ref)` 키 존재 여부 — 값은 `RawRef`(키 없음 / `null` / 값)
pub(crate) type Pos<'a> = (&'a RawRef, &'a RawRef);

/// 객체 → `(season, episode)`. 허용 키 밖·정수 아님·범위 밖·`season` 없음은 거부한다
fn read(v: &Value, allowed: &[&str]) -> Result<(i64, Option<i64>), RecordError> {
    let obj = v.as_object().ok_or_else(|| invalid("invalid attrs"))?;
    let (mut season, mut episode) = (None, None);
    for (key, val) in obj {
        if !allowed.contains(&key.as_str()) {
            return Err(invalid("unknown attrs key"));
        }
        // 정수만 — 실수(`1.5`, `1.0`)·문자열·범위 밖은 거부
        let n = val.as_i64().ok_or_else(|| invalid("invalid attrs value"))?;
        let (slot, max) = match key.as_str() {
            "season" => (&mut season, MAX_SEASON),
            "episode" => (&mut episode, MAX_EPISODE),
            _ => return Err(invalid("unknown attrs key")),
        };
        if !(0..=max).contains(&n) {
            return Err(invalid("attrs value out of range"));
        }
        *slot = Some(n);
    }
    Ok((
        season.ok_or_else(|| invalid("attrs.season required"))?,
        episode,
    ))
}

/// 검증 (DB 전). `shape` = 구성 provider 가 선언한 형태 — 없으면 `attrs` 키(`null` 포함)가 하나라도 있는 결과를 거부한다.
/// `steps` = 경로 단계별, `top` = 최상위. 위치 위반(허용 깊이 밖·최상위 아님)·같은 위치의 `attrs`+`ref`·모르는 키·범위 밖 값은 `OutputInvalid`.
/// 돌려주는 `None` = 이 provider 는 `attrs` 를 쓰지 않는다 (`shape` 없음)
pub(crate) fn parse_attrs(
    steps: &[Pos<'_>],
    top: Pos<'_>,
    shape: Option<&str>,
) -> Result<Option<Attrs>, RecordError> {
    let any = top.0.is_some() || steps.iter().any(|(a, _)| a.is_some());
    let Some(shape) = shape else {
        return if any {
            Err(invalid("attrs requires a shape"))
        } else {
            Ok(None)
        };
    };
    let def = shape_def(shape).ok_or_else(|| invalid("unknown shape"))?;
    let node_keys = |depth: usize| -> Vec<&'static str> {
        def.node_attrs
            .iter()
            .filter(|(d, _)| usize::from(*d) == depth)
            .map(|(_, k)| *k)
            .collect()
    };
    for (i, (attrs, r)) in steps.iter().enumerate() {
        if attrs.is_none() {
            continue;
        }
        if node_keys(i + 1).is_empty() {
            return Err(invalid("attrs position"));
        }
        if r.is_some() {
            return Err(invalid("attrs and ref at the same position"));
        }
    }
    if top.0.is_some() && top.1.is_some() {
        return Err(invalid("attrs and ref at the same position"));
    }
    // 시즌 번호는 깊이 2 노드(`path[1]`)의 attrs — 형태가 정한 키 중 `season` 만 값을 갖는다
    let season = match steps.get(1).map(|(a, _)| *a) {
        None | Some(None) => Tri::Keep,
        Some(Some(None)) => Tri::Clear,
        Some(Some(Some(v))) => Tri::Set(read(v, &node_keys(2))?.0),
    };
    let episode = match top.0 {
        Some(Some(v)) => Some(read(v, def.member_attrs)?),
        _ => None,
    };
    Ok(Some(Attrs { season, episode }))
}

/// 시즌 번호·회차 번호 — `attrs` 와 레거시 `ref` 에서 합친 값 (같은 위치에는 둘 중 하나만 있다)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Numbers {
    pub season: Tri<i64>,
    pub episode: Option<(i64, Option<i64>)>,
}

/// `attrs` 가 있는 위치는 `attrs`, 나머지는 `ref` 의 값. 최상위가 둘 다 없으면 `episode = None`(회차 행 삭제)
pub(crate) fn merge(refs: &Refs, attrs: Option<&Attrs>) -> Numbers {
    let season = match attrs {
        Some(a) if a.season != Tri::Keep => a.season,
        _ => refs.season,
    };
    let episode = attrs.and_then(|a| a.episode).or(refs.episode);
    Numbers { season, episode }
}

/// 번호 쓰기의 결과 — 보강 작업을 다시 걸지 판단하는 정보
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NumbersChange {
    /// 시즌 번호가 새로 생겼거나 값이 바뀌었다 (삭제·같은 값 재기록은 `false`)
    pub season_changed: bool,
}

/// 회차 행(자산)과 시즌 번호(노드 `path[1]`)를 쓴다 — 값이 같으면 다시 쓰지 않는다. `keys` = 경로 key 들 (비면 시즌은 쓸 곳이 없다)
pub(crate) fn apply_numbers(
    tx: &Transaction<'_>,
    owner: (i64, i64),
    asset_id: i64,
    keys: &[&str],
    n: &Numbers,
    now: i64,
) -> Result<NumbersChange, RecordError> {
    let (pr, vr) = owner;
    match n.episode {
        Some((s, e)) => {
            episode_ref_upsert(tx, pr, vr, asset_id, s, e, now)?;
        }
        None => {
            episode_ref_delete(tx, pr, vr, asset_id)?;
        }
    }
    let mut change = NumbersChange::default();
    let k2 = keys
        .first()
        .zip(keys.get(1))
        .map(|(k1, k2)| format!("{k1}{KEY_SEP}{k2}"));
    match (n.season, &k2) {
        (Tri::Set(s), Some(k2)) => {
            change.season_changed = season_ref_upsert(tx, pr, vr, k2, s, now)? > 0;
        }
        (Tri::Clear, Some(k2)) => {
            season_ref_delete(tx, pr, vr, k2)?;
        }
        _ => {}
    }
    Ok(change)
}
