//! 구성(structure) provider 반환값 기록 — 호스트가 검증해 **한 트랜잭션**으로 노드·소속·세대를 쓰고 작업을 완료한다(명세 §4.3).
//!
//! 구성 데이터는 검색 색인 대상이 아니므로 revision·`search_outbox` 를 쓰지 않는다 — 대신 구성 세대(`plugin_struct_gens`)를 올린다.
//! 반환값이 규칙을 어기면 DB 접근 전에 `OutputInvalid` 로 거르고 아무것도 쓰지 않는다. 쓰기 중 어느 단계든 실패하면 전부 롤백된다
//! (작업도 그대로). 이 파일에 SQL 문자열은 없다(위치 조회는 `mam_core::plugin_struct`, 쓰기는 `mam_db::plugin_struct`).

use std::time::Instant;

use mam_core::plugin_struct::siblings::dir_of;
use mam_core::purge::asset_is_active;
use mam_db::plugin_settings::{self, INSTALLED};
use mam_db::plugin_struct::StructError;
use mam_db::plugin_struct::members::{MemberRecord, record_member};
use mam_db::plugin_struct::nodes::{PathStep, ensure_path};
use mam_db::plugin_tasks::{self, with_immediate_tx};
use mam_db::{PoolError, Priority, plugin_registry};
use mam_plugin_manifest::clean_text;
use rusqlite::{OptionalExtension, Transaction};
use serde::Deserialize;
use serde_json::Value;

use crate::gateway::Gateway;
use crate::record::{Completion, RecordError, Recorded};

/// manifest `structure` provider 의 호스트 검증 인자
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StructOpts {
    /// 경로 길이 상한 (1..=4)
    pub max_depth: u8,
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
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStruct {
    path: Vec<RawStep>,
    sort: Option<Value>,
    label: Option<String>,
    confidence: Option<f64>,
}

struct Step {
    key: String,
    title: String,
    sort: Option<String>,
}

/// 검증을 마친 반환값. `None` 경로 = 플러그인이 `null`(구성 밖)을 돌려줬다
struct Output {
    path: Option<Vec<Step>>,
    sort: String,
    label: Option<String>,
    confidence: f64,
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

fn parse_output(out: Value, opts: StructOpts) -> Result<Output, RecordError> {
    if out.is_null() {
        return Ok(Output {
            path: None,
            sort: String::new(),
            label: None,
            confidence: 1.0,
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
    })
}

fn struct_err(e: StructError) -> RecordError {
    match e {
        StructError::Db(e) => RecordError::Db(e.to_string()),
        StructError::QuotaExceeded => RecordError::QuotaExceeded,
        StructError::Invalid(_) => invalid("invalid path"),
        StructError::NotFound => RecordError::Db("struct node not found".to_owned()),
    }
}

/// 쓰기 스레드로 옮겨 가는 입력 묶음
struct Job {
    plugin: String,
    provider: String,
    asset_id: i64,
    out: Output,
    completion: Completion,
    now: i64,
}

/// 처리 시점의 활성 위치 폴더 `(volume_id, dir_key)` — 활성 위치가 없으면 `None`
fn seen_dir(tx: &Transaction<'_>, asset_id: i64) -> rusqlite::Result<Option<(i64, String)>> {
    Ok(tx
        .prepare_cached(
            "SELECT volume_id, path_key FROM file_locations WHERE asset_id = ?1 AND detached_at IS NULL",
        )?
        .query_row([asset_id], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })
        .optional()?
        .map(|(v, k)| (v, dir_of(&k).to_owned())))
}

fn apply(tx: &Transaction<'_>, j: &Job) -> Result<Recorded, RecordError> {
    if plugin_settings::get(tx, INSTALLED, &j.plugin)?.is_none() {
        return Err(RecordError::NotInstalled);
    }
    if !asset_is_active(tx, j.asset_id)? {
        return Err(RecordError::AssetInactive);
    }
    let plugin_ref = plugin_registry::ensure(tx, &j.plugin).map_err(|e| match e {
        plugin_settings::PutError::Db(e) => RecordError::Db(e.to_string()),
        plugin_settings::PutError::Id(e) => RecordError::Db(e.to_string()),
    })?;
    let provider_ref = plugin_registry::ensure_provider(tx, plugin_ref, &j.provider)?;
    let node_id = match &j.out.path {
        Some(steps) => {
            let steps: Vec<PathStep<'_>> = steps
                .iter()
                .map(|s| PathStep {
                    key: &s.key,
                    title: &s.title,
                    sort_key: s.sort.as_deref(),
                })
                .collect();
            Some(ensure_path(tx, plugin_ref, provider_ref, &steps, j.now).map_err(struct_err)?)
        }
        None => None,
    };
    let seen = seen_dir(tx, j.asset_id)?;
    let rec = MemberRecord {
        node_id,
        sort_key: &j.out.sort,
        label: j.out.label.as_deref(),
        confidence: j.out.confidence,
        seen: seen.as_ref().map(|(v, d)| (*v, d.as_str())),
    };
    // 옛 노드 정리·구성 세대 +1 은 record_member 안에서 같은 트랜잭션으로 한다
    record_member(tx, plugin_ref, provider_ref, j.asset_id, &rec, j.now).map_err(struct_err)?;
    let Completion {
        task_id,
        processed_rev,
    } = j.completion;
    if !plugin_tasks::complete(tx, task_id, processed_rev, processed_rev, j.now)? {
        return Err(RecordError::TaskGone);
    }
    Ok(Recorded {
        kv_entries: 0,
        tags_added: 0,
        done_rev: processed_rev,
    })
}

impl Gateway {
    /// 구성 provider 반환값을 검증해 기록하고 작업을 완료한다 (한 `Priority::Low` 쓰기 트랜잭션, 마감 인지).
    ///
    /// 순서: 반환값 검증(DB 전) -> `plugin_installed` -> 자산 활성 -> 노드 ensure(재매핑 전파·상한) -> 소속 upsert(옛 노드 정리·세대 +1)
    /// -> `plugin_tasks::complete`. 반환값은 `null`(구성 밖) 또는 `{ path, sort?, label?, confidence? }`.
    pub fn record_structure_output(
        &self,
        plugin: &str,
        provider: &str,
        asset_id: i64,
        out: Value,
        completion: Completion,
        opts: StructOpts,
        deadline: Instant,
    ) -> Result<Recorded, RecordError> {
        let out = parse_output(out, opts)?;
        let job = Job {
            plugin: plugin.to_owned(),
            provider: provider.to_owned(),
            asset_id,
            out,
            completion,
            now: self.clock.now_ms(),
        };
        let wait = (Instant::now() + self.cfg.write_wait).min(deadline);
        let result = self.pool.write_until(Priority::Low, wait, move |c| {
            Ok(with_immediate_tx(c, |tx| apply(tx, &job)))
        });
        match result {
            Ok(inner) => inner,
            Err(PoolError::DeadlineExceeded) => Err(RecordError::Busy),
            Err(e) => Err(RecordError::Db(e.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    //! 분류: Validation / Boundary (DB 접근 전 검증 — 순수 함수). DB 를 쓰는 경로는 `tests/record_struct.rs`.
    use serde_json::json;

    use super::*;

    const OPTS: StructOpts = StructOpts { max_depth: 2 };

    fn ok(v: Value) -> Output {
        parse_output(v, OPTS).unwrap_or_else(|e| panic!("{e}"))
    }

    #[test]
    fn t_pstruct_33a_numeric_sort_is_zero_padded_and_strings_pass_through() {
        let o = ok(json!({"path": [{"key": "a", "title": "A", "sort": 7}], "sort": 120}));
        assert_eq!(o.sort, "0000000120");
        assert_eq!(o.path.unwrap()[0].sort.as_deref(), Some("0000000007"));
        assert_eq!(
            ok(json!({"path": [{"key": "a", "title": "A"}], "sort": "s01e03"})).sort,
            "s01e03"
        );
        assert_eq!(ok(Value::Null).path.is_none(), true);
    }

    #[test]
    fn t_pstruct_33b_invalid_shapes_are_rejected() {
        let step = || json!({"key": "a", "title": "A"});
        for bad in [
            json!({}),
            json!(5),
            json!({"path": []}),
            json!({"path": [step(), step(), step()]}),
            json!({"path": [step()], "extra": 1}),
            json!({"path": [{"key": "a", "title": "A", "x": 1}]}),
            json!({"path": [{"key": "a\u{1f}b", "title": "A"}]}),
            json!({"path": [{"key": "  ", "title": "A"}]}),
            json!({"path": [{"key": "a", "title": "\u{200b}"}]}),
            json!({"path": [step()], "sort": 1.5}),
            json!({"path": [step()], "sort": -1}),
            json!({"path": [step()], "sort": 1_000_000_000i64}),
            json!({"path": [step()], "sort": true}),
            json!({"path": [step()], "confidence": 1.01}),
            json!({"path": [step()], "confidence": -0.1}),
            json!({"path": [step()], "confidence": "0.5"}),
            json!({"path": [{"key": "k".repeat(129), "title": "A"}]}),
            json!({"path": [{"key": "a", "title": "t".repeat(201)}]}),
            json!({"path": [step()], "label": "l".repeat(201)}),
        ] {
            assert!(parse_output(bad.clone(), OPTS).is_err(), "{bad}");
        }
    }

    #[test]
    fn t_pstruct_33c_boundaries_pass_and_label_is_cleaned() {
        let o = ok(json!({
            "path": [{"key": "k".repeat(128), "title": "t".repeat(200)}],
            "label": "  A\u{200b}\nB  ", "confidence": 0
        }));
        assert_eq!(o.label.as_deref(), Some("A B"));
        assert_eq!(o.confidence, 0.0);
        assert_eq!(
            ok(json!({"path": [{"key": "a", "title": "A"}], "sort": 999_999_999})).sort,
            "0999999999"
        );
    }
}
