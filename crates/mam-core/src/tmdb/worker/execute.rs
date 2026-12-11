//! 요청 실행과 결과 기록 — 종류별 TMDB 호출(검색·상세·시즌)·포스터 저장과, 쓰기 직전 동의 재확인을 포함한 캐시 쓰기 트랜잭션.

use std::time::Duration;

use mam_db::plugin_registry;
use mam_db::plugin_settings::{self, META_CONSENT};
use mam_db::tmdb::MediaType;
use mam_db::tmdb::cache::{cache_get, cache_set_poster};
use mam_db::tmdb::links::{LinkState, link_get};
use mam_db::tmdb::requests::{ReqKind, ReqState, RequestRow, request_delete};
use mam_db::tmdb::waiters::waiters_delete_key;

use super::WorkerCore;
use crate::plugin_files::images::{ImageError, ImageId};
use crate::tmdb::auth::Auth;
use crate::tmdb::error::{TmdbError, UnavailableKind};
use crate::tmdb::reqspec::{self, NodeRef, Params};
use crate::tmdb::trim::{SearchBody, Season};
use crate::tmdb::{image_source, language, query, store};

const WRITE_WAIT: Duration = Duration::from_secs(5);

/// 쓸 캐시 항목 (`body = None` → `not_found`)
pub(super) struct CacheWrite {
    key: String,
    kind: &'static str,
    body: Option<String>,
}

#[derive(Default)]
pub(super) struct Prepared {
    cache: Option<CacheWrite>,
    /// 상세 — 연결이 아직 이 대상이면 포스터를 요청한다
    detail: Option<(MediaType, i64, Option<String>)>,
    /// 포스터 — `(상세 캐시 키, 저장한 이미지)`
    poster: Option<(String, ImageId)>,
}

pub(super) enum Failure {
    Tmdb(TmdbError),
    Image(ImageError),
}

impl From<TmdbError> for Failure {
    fn from(e: TmdbError) -> Self {
        Self::Tmdb(e)
    }
}

impl WorkerCore {
    pub(super) fn call_token(&self) -> Result<(), Failure> {
        self.s.limiter.try_acquire().map_err(|retry_after| {
            Failure::Tmdb(TmdbError::Unavailable(UnavailableKind::RateLimited {
                retry_after,
            }))
        })
    }

    /// 요청 실행 — `Ok(None)` = 요청 자체가 잘못돼 버린다
    pub(super) fn execute(
        &self,
        plugin_id: &str,
        row: &RequestRow,
        p: &Params,
        auth: &Auth,
    ) -> Result<Option<Prepared>, Failure> {
        let lang = p.l.as_deref().and_then(language::validate);
        match row.kind {
            ReqKind::Search => {
                let (Some(q), Some(lang)) = (p.q.as_deref(), lang) else {
                    return Ok(None);
                };
                let results = self.client.search(auth, q, lang)?;
                let body = serde_json::to_string(&SearchBody { results }).ok();
                Ok(body.map(|b| Prepared {
                    cache: Some(CacheWrite {
                        key: query::search_key(lang, q),
                        kind: store::KIND_SEARCH,
                        body: Some(b),
                    }),
                    ..Prepared::default()
                }))
            }
            ReqKind::Tv | ReqKind::Movie => {
                let (Some(media), Some(id), Some(lang)) = (p.media(), p.i, lang) else {
                    return Ok(None);
                };
                Ok(Some(self.execute_detail(auth, media, id, lang)?))
            }
            ReqKind::Season => {
                let (Some(id), Some(season), Some(lang)) = (p.i, p.s, lang) else {
                    return Ok(None);
                };
                Ok(Some(self.execute_season(auth, id, season, lang)?))
            }
            ReqKind::Poster => {
                let (Some(file), Some(ck)) = (p.f.as_deref(), p.ck.as_deref()) else {
                    return Ok(None);
                };
                let stored = self
                    .s
                    .images
                    .fetch_and_store(
                        plugin_id,
                        image_source::SOURCE_NAME,
                        &image_source::poster_ref(file),
                    )
                    .map_err(Failure::Image)?;
                Ok(Some(Prepared {
                    poster: Some((ck.to_owned(), stored.image_id)),
                    ..Prepared::default()
                }))
            }
        }
    }

    fn execute_detail(
        &self,
        auth: &Auth,
        media: MediaType,
        id: i64,
        lang: &'static str,
    ) -> Result<Prepared, Failure> {
        let key = query::detail_key(media, id, lang);
        let kind = media.as_str();
        let mut d = match self.client.details(auth, media, id, lang, true) {
            Ok(d) => d,
            Err(TmdbError::NotFound) => {
                return Ok(Prepared {
                    cache: Some(CacheWrite {
                        key,
                        kind,
                        body: None,
                    }),
                    ..Prepared::default()
                });
            }
            Err(e) => return Err(e.into()),
        };
        // D10 — 주 언어 응답에 빈 필드가 있으면 en-US 를 한 번 더 받아 빈 곳만 채운다 (credits 없이)
        if d.needs_fill() && lang != language::FALLBACK {
            self.call_token()?;
            match self
                .client
                .details(auth, media, id, language::FALLBACK, false)
            {
                Ok(en) => {
                    d.fill_blank_from(&en);
                }
                Err(
                    TmdbError::NotFound | TmdbError::Unavailable(UnavailableKind::InvalidResponse),
                ) => {}
                Err(e) => return Err(e.into()),
            }
        }
        let body = serde_json::to_string(&d)
            .map_err(|_| TmdbError::Unavailable(UnavailableKind::InvalidResponse))?;
        Ok(Prepared {
            cache: Some(CacheWrite {
                key,
                kind,
                body: Some(body),
            }),
            detail: Some((media, id, d.poster_path.clone())),
            ..Prepared::default()
        })
    }

    fn execute_season(
        &self,
        auth: &Auth,
        tv_id: i64,
        season: i64,
        lang: &'static str,
    ) -> Result<Prepared, Failure> {
        let mut s: Season = self.client.season(auth, tv_id, season, lang)?;
        if s.needs_fill() && lang != language::FALLBACK {
            self.call_token()?;
            match self.client.season(auth, tv_id, season, language::FALLBACK) {
                Ok(en) => {
                    s.fill_blank_from(&en);
                }
                Err(
                    TmdbError::NotFound | TmdbError::Unavailable(UnavailableKind::InvalidResponse),
                ) => {}
                Err(e) => return Err(e.into()),
            }
        }
        let body = serde_json::to_string(&s)
            .map_err(|_| TmdbError::Unavailable(UnavailableKind::InvalidResponse))?;
        Ok(Prepared {
            cache: Some(CacheWrite {
                key: query::season_key(tv_id, season, lang),
                kind: store::KIND_SEASON,
                body: Some(body),
            }),
            ..Prepared::default()
        })
    }

    /// 결과 기록 — 쓰기 직전 게이트·동의를 다시 확인한다 (그 사이 철회됐다면 결과를 버린다)
    pub(super) fn commit(&self, plugin_id: &str, row: &RequestRow, p: &Params, prepared: Prepared) {
        if !self.s.gate.has_consent(plugin_id) {
            return; // 철회가 요청 행을 이미 지웠다
        }
        let need_poster = self.need_poster(plugin_id, row.plugin_ref, &prepared);
        let (pid, key, params) = (plugin_id.to_owned(), row.request_key.clone(), p.clone());
        let (pr, now) = (row.plugin_ref, self.now());
        let node = p.n.clone();
        let res = self.write_low(WRITE_WAIT, move |conn| {
            let tx = conn.transaction()?;
            if plugin_settings::get(&tx, META_CONSENT, &pid)?.is_none() {
                return Ok(false); // 철회와 직렬 — 철회가 먼저 커밋됐다
            }
            if let Some(c) = &prepared.cache {
                match &c.body {
                    Some(b) => store::write_ok(&tx, pr, &c.key, c.kind, b, now)?,
                    None => store::write_not_found(&tx, pr, &c.key, c.kind, now)?,
                };
            }
            if let Some((ck, image)) = &prepared.poster {
                cache_set_poster(&tx, pr, ck, Some(image.as_str()))?;
            }
            request_delete(&tx, pr, &key)?;
            if params.is_refresh() {
                // 새로 받기는 이미 캐시 값으로 처리된 자산이 부른 것 — 재처리하지 않고 대기 행만 지운다
                waiters_delete_key(&tx, pr, &key)?;
            }
            if need_poster
                && let (Some((media, id, Some(file))), Some(n)) = (&prepared.detail, &node)
                && linked_to(&tx, pr, n, *media, *id)?
            {
                let ck = query::detail_key(
                    *media,
                    *id,
                    params.l.as_deref().unwrap_or(language::FALLBACK),
                );
                if let Some(spec) = reqspec::poster(file, &ck, Some(n), params.is_user()) {
                    spec.insert(&tx, pr, ReqState::Queued, now, now)?;
                }
            }
            tx.commit()?;
            Ok(true)
        });
        if res.unwrap_or(false) {
            (self.on_change)(plugin_id);
            // 대기 자산 소비 예약 (검색·상세·시즌 키)
            if row.kind != ReqKind::Poster && !p.is_refresh() {
                self.st()
                    .consume
                    .entry((pr, row.request_key.clone()))
                    .or_insert(now);
            }
        }
    }

    /// 상세 결과에 포스터를 새로 받아야 하는가 — 캐시 행에 포스터 이미지가 없거나 행·파일이 사라졌을 때
    fn need_poster(&self, plugin_id: &str, plugin_ref: i64, p: &Prepared) -> bool {
        let Some((_, _, Some(_))) = &p.detail else {
            return false;
        };
        let Some(c) = &p.cache else { return false };
        let key = c.key.clone();
        let existing = self
            .s
            .pool
            .read(|conn| Ok(cache_get(conn, plugin_ref, &key)?.and_then(|r| r.poster_image_id)))
            .unwrap_or(None);
        match existing.and_then(|i| ImageId::parse(&i)) {
            None => true,
            Some(img) => !self
                .s
                .images
                .contains_image(plugin_id, &img)
                .unwrap_or(false),
        }
    }
}

/// 연결이 아직 이 대상(`linked`)인가 — review·고정 해제·다른 대상이면 포스터를 받지 않는다.
/// 연결은 노드 소유자(`n.g`, 없으면 `plugin_ref` = 요청 소유자)의 것이다
fn linked_to(
    conn: &rusqlite::Connection,
    plugin_ref: i64,
    n: &NodeRef,
    media: MediaType,
    id: i64,
) -> rusqlite::Result<bool> {
    // 노드 소유자 — `g` 가 있으면 그 플러그인(보강 분리), 없으면 요청 소유자(레거시)
    let node_ref = match &n.g {
        Some(g) => match plugin_registry::lookup(conn, g)? {
            Some(r) => r,
            None => return Ok(false),
        },
        None => plugin_ref,
    };
    let Some(vr) = plugin_registry::lookup_provider(conn, node_ref, &n.p)? else {
        return Ok(false);
    };
    Ok(link_get(conn, node_ref, vr, &n.k)?
        .is_some_and(|l| l.state == LinkState::Linked && l.target == Some((media, id))))
}
