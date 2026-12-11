//! `TmdbService` 의 화면용 읽기 — `node_meta`·`node_detail`·`status`·`node_target`. 모두 읽기 전용(요청·캐시를 만들지 않는다).
//!
//! 노드 → 연결: 1단 노드는 자기 `key_path`, 2단 노드는 부모(첫 `KEY_SEP` 앞)의 연결을 쓴다(시즌 번호는 `tmdb_season_refs`).
//! 유효 연결이 `movie` 이면 시즌·회차는 보이지 않는다(저장된 번호는 남는다 — `tv` 로 바꾸면 다시 쓴다, §17.3).
//! 상세 캐시는 앱 언어 키를 먼저 보고, 없으면 같은 작품의 다른 언어 캐시를 쓴다(만료 전 값만).

use std::collections::{HashMap, HashSet};

use mam_db::plugin_registry;
use mam_db::plugin_struct::KEY_SEP;
use mam_db::tmdb::cache::CacheRow;
use mam_db::tmdb::links::{LinkOrigin, LinkState, depth1_links, link_get};
use mam_db::tmdb::refs::season_ref_get;
use mam_db::tmdb::requests::{ReqState, request_counts, request_get, request_scope_count};
use mam_db::tmdb::{MediaType, cache_counts};
use rusqlite::{Connection, params};

use super::service::{ServiceError, TmdbService};
use super::targets::resolve as resolve_targets;
use super::trim::{Detail, Season};
use super::view::{
    CacheStatus, EpisodeInfo, MetaState, Network, NodeDetail, NodeMeta, SeasonInfo, Status,
    StatusCounts, StatusEnv,
};
use super::{image_source, query, store};

/// 노드 한 번에 읽을 수 있는 소속 자산 상한 (회차 보유 표시)
const LOCAL_PROBE: i64 = 5_000;
const MAX_EPISODES: usize = 400;

/// `json_each` 가 구동 표 — 노드는 PK 로 찾는다 (`CROSS JOIN` = 조인 순서 고정 힌트. 없으면 구성의 전체 노드를 훑는 계획을 고른다)
const NODES_SQL: &str = "SELECT n.node_id, n.key_path, n.depth FROM json_each(?3) j
       CROSS JOIN plugin_struct_nodes n ON n.node_id = j.value
       WHERE n.plugin_ref = ?1 AND n.provider_ref = ?2";
/// 노드(와 직계 자식) 소속 자산의 회차 번호 — 소속 인덱스에서 시작해 `tmdb_episode_refs` PK 로 붙는다. `?1` node, `?2` 상한, `?3` plugin_ref, `?4` provider_ref
const LOCAL_EPISODES_SQL: &str = "SELECT DISTINCT e.season, e.episode FROM (
         SELECT m.asset_id FROM plugin_struct_members m WHERE m.node_id = ?1
         UNION ALL
         SELECT m.asset_id FROM plugin_struct_nodes c JOIN plugin_struct_members m ON m.node_id = c.node_id WHERE c.parent_id = ?1
         LIMIT ?2) a
       JOIN tmdb_episode_refs e ON e.plugin_ref = ?3 AND e.provider_ref = ?4 AND e.asset_id = a.asset_id
       WHERE e.episode IS NOT NULL";
const IMAGE_ROW_SQL: &str = "SELECT 1 FROM plugin_images WHERE plugin_ref = ?1 AND image_id = ?2";

struct NodeRow {
    node_id: i64,
    key_path: String,
    depth: i64,
}

/// 읽기 맥락 — `pr`·`vr` = 노드 소유자(연결·시즌/회차 번호), `mr` = 메타 소유자(캐시·요청·이미지, 레지스트리에 없으면 `None`).
/// 레거시는 `mr == Some(pr)`
struct Cx {
    pr: i64,
    vr: i64,
    mr: Option<i64>,
    now: i64,
    lang: &'static str,
}

/// 노드 하나를 푼 결과 — 상세를 읽었으면 본문과 새로 받을 때가 지났는지
struct Resolved {
    meta: NodeMeta,
    target: Option<(MediaType, i64)>,
    detail: Option<Detail>,
    stale: bool,
}

fn state_of(s: LinkState) -> MetaState {
    match s {
        LinkState::Linked => MetaState::Linked,
        LinkState::Review => MetaState::Review,
        LinkState::Unlinked => MetaState::Unlinked,
    }
}

fn live_request(conn: &Connection, cx: &Cx, key: &str) -> rusqlite::Result<bool> {
    let Some(mr) = cx.mr else { return Ok(false) };
    Ok(request_get(conn, mr, key)?.is_some_and(|r| r.state != ReqState::Failed))
}

/// 상세 캐시 — 앱 언어 키 우선, 없으면 같은 작품의 다른 언어 (만료 전만). `(키, 행, 새로 받을 때가 지남)`
fn read_detail(
    conn: &Connection,
    cx: &Cx,
    media: MediaType,
    id: i64,
) -> rusqlite::Result<Option<(String, CacheRow, bool)>> {
    let Some(mr) = cx.mr else { return Ok(None) };
    let key = query::detail_key(media, id, cx.lang);
    if let Some(h) = store::read(conn, mr, &key, cx.now)? {
        return Ok(Some((key, h.row, h.stale)));
    }
    let any = store::any_language(conn, mr, &query::detail_key_range(media, id), cx.now)?;
    Ok(any.map(|(k, row)| {
        let stale = row.refresh_after <= cx.now;
        (k, row, stale)
    }))
}

fn resolve(conn: &Connection, cx: &Cx, n: &NodeRow) -> rusqlite::Result<Resolved> {
    let none = |meta| Resolved {
        meta,
        target: None,
        detail: None,
        stale: false,
    };
    let link_key = match n.depth {
        1 => n.key_path.as_str(),
        2 => n.key_path.split(KEY_SEP).next().unwrap_or(""),
        _ => return Ok(none(NodeMeta::none(n.node_id))),
    };
    let Some(link) = link_get(conn, cx.pr, cx.vr, link_key)? else {
        return Ok(none(NodeMeta::none(n.node_id)));
    };
    let mut meta = NodeMeta::none(n.node_id);
    meta.state = state_of(link.state);
    meta.origin = Some(match link.origin {
        LinkOrigin::Auto => "auto",
        LinkOrigin::User => "user",
    });
    let Some((media, id)) = link.target else {
        return Ok(none(meta));
    };
    meta.media_type = Some(media.as_str());
    meta.tmdb_id = Some(id);
    let linked = link.state == LinkState::Linked;
    if n.depth == 2 && linked && media == MediaType::Tv {
        meta.season = season_ref_get(conn, cx.pr, cx.vr, &n.key_path)?;
    }
    let hit = read_detail(conn, cx, media, id)?;
    let detail: Option<Detail> = hit
        .as_ref()
        .and_then(|(_, row, _)| row.body.as_deref())
        .and_then(|b| serde_json::from_str(b).ok());
    let stale = hit.as_ref().is_some_and(|h| h.2);
    if let Some(d) = &detail {
        meta.title = Some(d.title.clone());
        meta.original_title = Some(d.original_title.clone());
        meta.year = d.year;
    }
    if let (Some((_, row, _)), Some(d)) = (&hit, &detail)
        && let Some(file) = &d.poster_path
    {
        let has_image = match (cx.mr, row.poster_image_id.as_deref()) {
            (Some(mr), Some(img)) => conn
                .prepare_cached(IMAGE_ROW_SQL)?
                .exists(params![mr, img])?,
            _ => false,
        };
        if linked && has_image {
            meta.poster_image_id = row.poster_image_id.clone();
        }
        // 포스터를 아직 받는 중인가 (실패한 요청은 대기가 아니다)
        if linked
            && !has_image
            && live_request(
                conn,
                cx,
                &query::poster_key(&image_source::poster_ref(file)),
            )?
        {
            meta.pending = true;
        }
    }
    if linked && hit.is_none() && live_request(conn, cx, &query::detail_key(media, id, cx.lang))? {
        meta.pending = true;
    }
    Ok(Resolved {
        meta,
        target: Some((media, id)),
        detail,
        stale,
    })
}

fn load_nodes(conn: &Connection, cx: &Cx, ids: &[i64]) -> rusqlite::Result<HashMap<i64, NodeRow>> {
    let json = serde_json::to_string(ids).unwrap_or_else(|_| "[]".to_owned());
    let mut stmt = conn.prepare_cached(NODES_SQL)?;
    let rows = stmt.query_map(params![cx.pr, cx.vr, json], |r| {
        Ok(NodeRow {
            node_id: r.get(0)?,
            key_path: r.get(1)?,
            depth: r.get(2)?,
        })
    })?;
    rows.map(|r| r.map(|n| (n.node_id, n))).collect()
}

/// 플러그인·구성의 정수 키 (없으면 `None` — 읽기가 행을 만들지 않는다)
fn refs(
    conn: &Connection,
    plugin_id: &str,
    provider_id: &str,
) -> rusqlite::Result<Option<(i64, i64)>> {
    let Some(pr) = plugin_registry::lookup(conn, plugin_id)? else {
        return Ok(None);
    };
    Ok(plugin_registry::lookup_provider(conn, pr, provider_id)?.map(|vr| (pr, vr)))
}

fn episodes_of(
    conn: &Connection,
    cx: &Cx,
    node_id: i64,
    tv_id: i64,
    season: i64,
) -> rusqlite::Result<Option<Vec<EpisodeInfo>>> {
    let Some(mr) = cx.mr else { return Ok(None) };
    let key = query::season_key(tv_id, season, cx.lang);
    let row = match store::read(conn, mr, &key, cx.now)? {
        Some(h) => Some(h.row),
        None => {
            let range = (
                format!("n1:{tv_id}:{season}:"),
                format!("n1:{tv_id}:{season};"),
            );
            store::any_language(conn, mr, &range, cx.now)?.map(|(_, row)| row)
        }
    };
    let Some(body) = row.and_then(|r| r.body) else {
        return Ok(None);
    };
    let Ok(parsed) = serde_json::from_str::<Season>(&body) else {
        return Ok(None);
    };
    let mut stmt = conn.prepare_cached(LOCAL_EPISODES_SQL)?;
    let local: HashSet<(i64, i64)> = stmt
        .query_map(params![node_id, LOCAL_PROBE, cx.pr, cx.vr], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Some(
        parsed
            .episodes
            .into_iter()
            .take(MAX_EPISODES)
            .map(|e| EpisodeInfo {
                local: local.contains(&(season, e.episode_number)),
                episode: e.episode_number,
                name: e.name,
                air_date: e.air_date,
            })
            .collect(),
    ))
}

impl TmdbService {
    /// 노드들의 연결 메타 (요청 순서·같은 길이 — 없는 노드·연결 없는 노드는 `state: none`)
    pub fn node_meta(
        &self,
        plugin_id: &str,
        provider_id: &str,
        meta_plugin: &str,
        node_ids: &[i64],
    ) -> Result<Vec<NodeMeta>, ServiceError> {
        let (plugin, provider) = (plugin_id.to_owned(), provider_id.to_owned());
        let meta = meta_plugin.to_owned();
        let ids = node_ids.to_vec();
        let (clock_now, lang) = (self.s.clock.now_ms(), self.app_language());
        Ok(self.s.pool.read(|conn| {
            let Some((pr, vr)) = refs(conn, &plugin, &provider)? else {
                return Ok(ids.iter().map(|i| NodeMeta::none(*i)).collect());
            };
            let cx = Cx {
                pr,
                vr,
                mr: plugin_registry::lookup(conn, &meta)?,
                now: clock_now,
                lang,
            };
            let nodes = load_nodes(conn, &cx, &ids)?;
            let mut out = Vec::with_capacity(ids.len());
            for id in &ids {
                out.push(match nodes.get(id) {
                    Some(n) => resolve(conn, &cx, n)?.meta,
                    None => NodeMeta::none(*id),
                });
            }
            Ok(out)
        })?)
    }

    /// 노드 상세 — 줄거리·출연·시즌 목록·회차 (캐시에 있는 만큼). 없는 노드는 `state: none` 빈 상세
    pub fn node_detail(
        &self,
        plugin_id: &str,
        provider_id: &str,
        meta_plugin: &str,
        node_id: i64,
    ) -> Result<NodeDetail, ServiceError> {
        let (plugin, provider) = (plugin_id.to_owned(), provider_id.to_owned());
        let meta = meta_plugin.to_owned();
        let empty = |meta| NodeDetail {
            meta,
            overview: None,
            genres: Vec::new(),
            rating: None,
            vote_count: None,
            cast: Vec::new(),
            seasons: Vec::new(),
            episodes: None,
            stale: false,
        };
        let svc_now = (self.s.clock.now_ms(), self.app_language());
        Ok(self.s.pool.read(|conn| {
            let Some((pr, vr)) = refs(conn, &plugin, &provider)? else {
                return Ok(empty(NodeMeta::none(node_id)));
            };
            let cx = Cx {
                pr,
                vr,
                mr: plugin_registry::lookup(conn, &meta)?,
                now: svc_now.0,
                lang: svc_now.1,
            };
            let Some(n) = load_nodes(conn, &cx, &[node_id])?.remove(&node_id) else {
                return Ok(empty(NodeMeta::none(node_id)));
            };
            let r = resolve(conn, &cx, &n)?;
            let mut out = empty(r.meta);
            out.stale = r.stale;
            let Some(d) = r.detail else { return Ok(out) };
            out.overview = Some(d.overview.clone()).filter(|s| !s.is_empty());
            out.genres = d.genres.clone();
            out.rating = (d.vote_count > 0).then_some(d.vote_average);
            out.vote_count = Some(d.vote_count);
            out.cast = d.cast.iter().take(10).cloned().collect();
            out.seasons = d
                .seasons
                .iter()
                .map(|s| SeasonInfo {
                    season: s.season_number,
                    name: s.name.clone(),
                    episode_count: s.episode_count,
                })
                .collect();
            let linked_tv =
                out.meta.state == MetaState::Linked && matches!(r.target, Some((MediaType::Tv, _)));
            if let (true, Some((_, tv_id))) = (linked_tv, r.target) {
                let season = match n.depth {
                    2 => out.meta.season,
                    1 if d.seasons.len() == 1 => d.seasons.first().map(|s| s.season_number),
                    _ => None,
                };
                if let Some(season) = season {
                    out.episodes = episodes_of(conn, &cx, node_id, tv_id, season)?;
                }
            }
            Ok(out)
        })?)
    }

    /// 노드의 유효 연결 대상 (`linked`·`review` 의 작품) — `tmdb_open_page` 용. 연결 없음·`unlinked` 는 `None`
    pub fn node_target(
        &self,
        plugin_id: &str,
        provider_id: &str,
        meta_plugin: &str,
        node_id: i64,
    ) -> Result<Option<(MediaType, i64)>, ServiceError> {
        let meta = self.node_meta(plugin_id, provider_id, meta_plugin, &[node_id])?;
        Ok(meta.first().and_then(|m| {
            let media = m.media_type.and_then(MediaType::parse)?;
            Some((media, m.tmdb_id?))
        }))
    }

    /// 상태 집계 (§8.3·§17.3). `env` = 워커의 오프라인·일시정지 상태
    pub fn status(&self, plugin_id: &str, env: StatusEnv) -> Result<Status, ServiceError> {
        let now = self.s.clock.now_ms();
        let rate_limited_until = self.s.limiter.paused_until();
        let network = if rate_limited_until.is_some() {
            Network::RateLimited
        } else if env.offline {
            Network::Offline
        } else if env.paused {
            Network::Paused
        } else {
            Network::Ok
        };
        let plugin = plugin_id.to_owned();
        let trees = self.targets_of(plugin_id);
        let (counts, cache) = self.s.pool.read(|conn| {
            let mut counts = StatusCounts::default();
            // 연결 수 = 메타 소유자의 대상 구성 트리 합계 (레거시는 자기 자신의 모든 구성)
            for target in resolve_targets(conn, &trees)? {
                for (vr, _) in plugin_registry::providers(conn, target.plugin_ref)? {
                    if !target.has_provider(vr) {
                        continue;
                    }
                    for node in depth1_links(conn, target.plugin_ref, vr)? {
                        match node.link.state {
                            Some(LinkState::Linked) => counts.linked += 1,
                            Some(LinkState::Review) => counts.review += 1,
                            Some(LinkState::Unlinked) => counts.unlinked += 1,
                            None => {}
                        }
                    }
                }
            }
            // 메타 소유자가 레지스트리에 아직 없으면(캐시·요청을 쓴 적 없음) 연결 수만 있다
            let Some(pr) = plugin_registry::lookup(conn, &plugin)? else {
                return Ok((counts, CacheStatus::default()));
            };
            let req = request_counts(conn, pr)?;
            let scope = request_scope_count(conn, pr)?;
            counts.queued = req.queued;
            counts.out_of_scope = scope;
            counts.deferred = (req.deferred - scope).max(0);
            counts.failed = req.failed;
            let c = cache_counts(conn, pr)?;
            Ok((
                counts,
                CacheStatus {
                    entries: c.entries,
                    images: c.images,
                    image_bytes: c.image_bytes,
                },
            ))
        })?;
        Ok(Status {
            consent_at: self.s.gate.consent_at(plugin_id),
            key: self.s.gate.key_state(plugin_id),
            network,
            rate_limited_until,
            counts,
            budget_exceeded: self.s.miss.budget_exceeded(plugin_id, now),
            cache,
        })
    }
}

/// 시험·EXPLAIN QUERY PLAN 계약 확인용 — 이 파일의 질의 상수
pub const VIEW_SQLS: [&str; 3] = [NODES_SQL, LOCAL_EPISODES_SQL, IMAGE_ROW_SQL];
