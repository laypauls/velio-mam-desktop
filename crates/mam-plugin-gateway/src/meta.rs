//! `meta.search`·`meta.details`(권한 `meta.tmdb`) — **캐시만 읽는다**. 미스는 메모리 `MissBuffer` 에 쌓을 뿐 호출 중 DB 를 쓰지 않으며
//! (워커가 뒤에서 받아 둔 뒤 이 자산을 다시 처리한다), TMDB 로는 정규화한 `query`·언어·작품 id 만 간다 — 경로·자산 id·연도는 가지 않는다.
//! 검색은 `/3/search/multi` 하나(키 `s1:multi:{lang}:{norm}`)라 params 에 `type` 이 없다(명세 §17.3). `meta.details` 의 `type` 은
//! TMDB id 이름공간(`tv/1399` ≠ `movie/1399`)이고 후보의 `type` 을 그대로 넘긴다 — 일치 검증은 없다(틀리면 404 → `not_found`).
//! 오류 메시지에 쿼리 원문·키·URL 을 싣지 않는다(정적 표만).

use std::sync::Arc;

use mam_core::tmdb::dto::{Detail, SearchBody};
use mam_core::tmdb::{CacheRead, TmdbService, language, query, reqspec};
use mam_db::tmdb::MediaType;
use mam_plugin_host::CallCx;
use mam_plugin_manifest::Permission;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::errors::{GwError, META_DISABLED, META_NOT_CACHED, META_NOT_FOUND};
use crate::gateway::Gateway;
use crate::params::{asset_id, parse};

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct SearchParams {
    asset_id: Value,
    query: String,
    language: Option<String>,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Tv,
    Movie,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct DetailsParams {
    asset_id: Value,
    #[serde(rename = "type")]
    kind: Kind,
    id: i64,
    language: Option<String>,
}

/// TMDB id 범위 (`tmdb_links` CHECK 와 같다)
fn valid_tmdb_id(id: i64) -> bool {
    (1..=i64::from(i32::MAX)).contains(&id)
}

impl Gateway {
    /// 호출자(`meta_*`)가 쓰는 서비스 — 구성되지 않았으면 조회가 꺼진 것과 같다
    fn meta_service(&self) -> Result<&Arc<TmdbService>, GwError> {
        self.meta
            .get()
            .ok_or(GwError::Unavailable(META_DISABLED))
    }

    fn meta_language(svc: &TmdbService, requested: Option<&str>) -> Result<&'static str, GwError> {
        match requested {
            None => Ok(svc.app_language()),
            Some(l) => language::validate(l).ok_or(GwError::BadRequest("invalid language")),
        }
    }

    /// 캐시 미스 — 메모리에만 기록하고 응답한다. 게이트가 닫혀 있어도 기록은 같다(열리면 승격 패스가 진행, 명세 §6.2)
    fn meta_miss(
        &self,
        svc: &TmdbService,
        cx: &CallCx<'_>,
        spec: &reqspec::ReqSpec,
        asset: i64,
    ) -> GwError {
        let plugin = cx.plugin.as_str();
        svc.miss()
            .push_miss(plugin, spec, asset, self.clock.now_ms());
        GwError::Unavailable(if svc.gate_open(plugin) {
            META_NOT_CACHED
        } else {
            META_DISABLED
        })
    }

    /// `meta.status` — 권한 없이 쓰는 호스트 메서드(활성 플러그인만). 호출자에게 `meta.tmdb` 가 지금 허용돼 있는가만 알려 준다.
    /// 메모리 권한 레지스트리만 읽는다 — 네트워크·DB 접근 없음. 인자는 없다(비어 있지 않으면 `bad_request`)
    pub(crate) fn meta_status(&self, cx: &CallCx<'_>, params: &Value) -> Result<Value, GwError> {
        match params {
            Value::Null => {}
            Value::Object(m) if m.is_empty() => {}
            _ => return Err(GwError::BadRequest("invalid params")),
        }
        let id = cx.plugin.as_str();
        if !self.grants.grant_of(id).is_some_and(|g| g.enabled) {
            return Err(GwError::Inactive);
        }
        Ok(json!({ "granted": self.grants.allows(id, Permission::MetaTmdb) }))
    }

    pub(crate) fn meta_search(&self, cx: &CallCx<'_>, params: Value) -> Result<Value, GwError> {
        let svc = self.meta_service()?;
        let p = parse::<SearchParams>(params)?;
        let asset = asset_id(&p.asset_id)?;
        Self::in_scope(cx, asset)?;
        let clean =
            query::validate_query(&p.query).map_err(|_| GwError::BadRequest("invalid query"))?;
        let lang = Self::meta_language(svc, p.language.as_deref())?;
        let norm = query::normalize(&clean);
        let key = query::search_key(lang, &norm);
        let spec = reqspec::search(lang, &norm).ok_or(GwError::BadRequest("invalid query"))?;

        let plugin = cx.plugin.as_str();
        let now = self.clock.now_ms();
        let read = svc.read_cache_until(plugin, &key, now, self.read_deadline(cx))?;
        if let CacheRead::Hit {
            status,
            body: Some(body),
            stale,
        } = read
            && status == "ok"
            && let Ok(found) = serde_json::from_str::<SearchBody>(&body)
        {
            if stale {
                svc.miss()
                    .push_refresh(plugin, &spec.clone().refreshed(), asset, now);
            }
            return Ok(json!({
                "status": "hit",
                "stale": stale,
                "language": lang,
                "results": found.results,
            }));
        }
        Err(self.meta_miss(svc, cx, &spec, asset))
    }

    pub(crate) fn meta_details(&self, cx: &CallCx<'_>, params: Value) -> Result<Value, GwError> {
        let svc = self.meta_service()?;
        let p = parse::<DetailsParams>(params)?;
        let asset = asset_id(&p.asset_id)?;
        Self::in_scope(cx, asset)?;
        if !valid_tmdb_id(p.id) {
            return Err(GwError::BadRequest("invalid params"));
        }
        let lang = Self::meta_language(svc, p.language.as_deref())?;
        let media = match p.kind {
            Kind::Tv => MediaType::Tv,
            Kind::Movie => MediaType::Movie,
        };
        let key = query::detail_key(media, p.id, lang);
        let spec = reqspec::detail(media, p.id, lang, None, false)
            .ok_or(GwError::BadRequest("invalid params"))?;

        let plugin = cx.plugin.as_str();
        let now = self.clock.now_ms();
        let read = svc.read_cache_until(plugin, &key, now, self.read_deadline(cx))?;
        let CacheRead::Hit {
            status,
            body,
            stale,
        } = read
        else {
            return Err(self.meta_miss(svc, cx, &spec, asset));
        };
        if stale {
            svc.miss()
                .push_refresh(plugin, &spec.clone().refreshed(), asset, now);
        }
        if status == "not_found" {
            return Err(GwError::NotFound(META_NOT_FOUND));
        }
        let detail = body.and_then(|b| serde_json::from_str::<Detail>(&b).ok());
        let Some(d) = detail else {
            return Err(self.meta_miss(svc, cx, &spec, asset));
        };
        Ok(json!({ "status": "hit", "stale": stale, "item": item_json(&d) }))
    }
}

/// 상세에서 플러그인에게 주는 최소 필드 — 줄거리·출연·포스터는 주지 않는다
fn item_json(d: &Detail) -> Value {
    let mut item = json!({
        "id": d.id,
        "type": d.media_type.as_str(),
        "title": d.title,
        "originalTitle": d.original_title,
        "year": d.year,
    });
    if d.media_type == MediaType::Tv && !d.seasons.is_empty() {
        item["seasons"] = d
            .seasons
            .iter()
            .map(|s| json!({ "season": s.season_number, "episodeCount": s.episode_count }))
            .collect();
    }
    item
}
