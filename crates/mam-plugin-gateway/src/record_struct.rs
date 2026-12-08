//! 구성(structure) provider 반환값 기록 — 호스트가 검증해 **한 트랜잭션**으로 노드·소속·세대를 쓰고 작업을 완료한다(명세 §4.3).
//!
//! 구성 데이터는 검색 색인 대상이 아니므로 revision·`search_outbox` 를 쓰지 않는다 — 대신 구성 세대(`plugin_struct_gens`)를 올린다.
//! 반환값이 규칙을 어기면 DB 접근 전에 `OutputInvalid` 로 거르고 아무것도 쓰지 않는다. 쓰기 중 어느 단계든 실패하면 전부 롤백된다
//! (작업도 그대로). 이 파일에 SQL 문자열은 없다(위치 조회는 `mam_core::plugin_struct`, 쓰기는 `mam_db::plugin_struct`).

use mam_db::plugin_struct::StructError;
use mam_plugin_manifest::clean_text;
use serde::Deserialize;
use serde_json::Value;

use crate::record::RecordError;
use crate::record_attrs::{Attrs, parse_attrs};
use crate::record_ref::{RawRef, Refs, double_option, parse_refs};

/// manifest `structure` provider 의 호스트 검증 인자
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StructOpts {
    /// 경로 길이 상한 (1..=4)
    pub max_depth: u8,
    /// 선언한 `shape`(`mam_plugin_manifest::SHAPES` 의 이름) — 있어야 `attrs` 를 받는다. `meta.tmdb` 권한과 무관하다
    pub shape: Option<&'static str>,
}

const MAX_KEY_CHARS: usize = 128;
const MAX_TITLE_CHARS: usize = 200;
const MAX_SORT_CHARS: usize = 64;
const MAX_LABEL_CHARS: usize = 200;
/// 정수 `sort` 의 최댓값 — 10자리 0 채움 문자열로 저장한다
const MAX_SORT_INT: i64 = 999_999_999;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStep {
    key: String,
    title: String,
    sort: Option<Value>,
    #[serde(default, deserialize_with = "double_option")]
    r#ref: RawRef,
    #[serde(default, deserialize_with = "double_option")]
    attrs: RawRef,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStruct {
    path: Vec<RawStep>,
    sort: Option<Value>,
    label: Option<String>,
    confidence: Option<f64>,
    #[serde(default, deserialize_with = "double_option")]
    r#ref: RawRef,
    #[serde(default, deserialize_with = "double_option")]
    attrs: RawRef,
}

pub(crate) struct Step {
    pub(crate) key: String,
    pub(crate) title: String,
    pub(crate) sort: Option<String>,
}

/// 검증을 마친 반환값. `None` 경로 = 플러그인이 `null`(구성 밖)을 돌려줬다
pub(crate) struct Output {
    pub(crate) path: Option<Vec<Step>>,
    pub(crate) sort: String,
    pub(crate) label: Option<String>,
    pub(crate) confidence: f64,
    pub(crate) refs: Refs,
    /// `shape` 를 선언한 provider 만 `Some`
    pub(crate) attrs: Option<Attrs>,
}

fn invalid(m: &'static str) -> RecordError {
    RecordError::OutputInvalid(m)
}

fn sort_text(v: Option<&Value>) -> Result<Option<String>, RecordError> {
    match v {
        None => Ok(None),
        Some(Value::String(s)) => {
            if s.chars().count() > MAX_SORT_CHARS || s.chars().any(char::is_control) {
                Err(invalid("invalid sort"))
            } else {
                Ok(Some(s.clone()))
            }
        }
        // 정수만 — 실수(`1.5`, `1.0`)·음수·범위 밖은 거부
        Some(Value::Number(n)) => match n.as_i64() {
            Some(i) if (0..=MAX_SORT_INT).contains(&i) => Ok(Some(format!("{i:010}"))),
            _ => Err(invalid("invalid sort")),
        },
        Some(_) => Err(invalid("invalid sort")),
    }
}

fn parse_step(raw: &RawStep) -> Result<Step, RecordError> {
    let key = raw.key.trim();
    if key.is_empty() || key.chars().count() > MAX_KEY_CHARS || key.chars().any(|c| c.is_control())
    {
        return Err(invalid("invalid key"));
    }
    let title = clean_text(&raw.title).trim().to_owned();
    if title.is_empty() || title.chars().count() > MAX_TITLE_CHARS {
        return Err(invalid("invalid title"));
    }
    Ok(Step {
        key: key.to_owned(),
        title,
        sort: sort_text(raw.sort.as_ref())?,
    })
}

/// `meta_allowed` = 기록 시점에 `meta.tmdb` 가 허용됐는가 — `ref` 키가 하나라도 있는데 아니면 거부한다
pub(crate) fn parse_output(
    out: Value,
    opts: StructOpts,
    meta_allowed: bool,
) -> Result<Output, RecordError> {
    if out.is_null() {
        return Ok(Output {
            path: None,
            sort: String::new(),
            label: None,
            confidence: 1.0,
            refs: Refs::default(),
            attrs: opts.shape.map(|_| Attrs::omitted()),
        });
    }
    if !out.is_object() {
        return Err(invalid("output must be null or an object"));
    }
    let raw: RawStruct =
        serde_json::from_value(out).map_err(|_| invalid("unknown or malformed field"))?;
    if raw.path.is_empty() || raw.path.len() > usize::from(opts.max_depth) {
        return Err(invalid("path length out of range"));
    }
    // `attrs` 는 권한과 무관하다 — shape 선언·위치·키·범위를 먼저 본다 (같은 위치의 `ref` 와 함께 오면 거부)
    let positions: Vec<_> = raw.path.iter().map(|s| (&s.attrs, &s.r#ref)).collect();
    let attrs = parse_attrs(&positions, (&raw.attrs, &raw.r#ref), opts.shape)?;
    // 권한 없는 `ref` 는 모양보다 먼저 거부한다 (키 존재 여부만 본다)
    let step_refs: Vec<&RawRef> = raw.path.iter().map(|s| &s.r#ref).collect();
    let refs = parse_refs(&step_refs, &raw.r#ref, meta_allowed)?;
    let path = raw
        .path
        .iter()
        .map(parse_step)
        .collect::<Result<Vec<_>, _>>()?;
    let label = match raw.label {
        None => None,
        Some(l) => {
            let l = clean_text(&l).trim().to_owned();
            if l.chars().count() > MAX_LABEL_CHARS {
                return Err(invalid("label too long"));
            }
            (!l.is_empty()).then_some(l)
        }
    };
    let confidence = raw.confidence.unwrap_or(1.0);
    if !confidence.is_finite() || !(0.0..=1.0).contains(&confidence) {
        return Err(invalid("invalid confidence"));
    }
    Ok(Output {
        path: Some(path),
        sort: sort_text(raw.sort.as_ref())?.unwrap_or_default(),
        label,
        confidence,
        refs,
        attrs,
    })
}

pub(crate) fn struct_err(e: StructError) -> RecordError {
    match e {
        StructError::Db(e) => RecordError::Db(e.to_string()),
        StructError::QuotaExceeded => RecordError::QuotaExceeded,
        StructError::Invalid(_) => invalid("invalid path"),
        StructError::NotFound => RecordError::Db("struct node not found".to_owned()),
    }
}

#[cfg(test)]
#[path = "record_struct_tests.rs"]
mod tests;
