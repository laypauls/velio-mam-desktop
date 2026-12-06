//! ⑦ 보수 (명세 §5.6) — 시작·동의/키 변경·10분마다, 최대 200건. 게이트가 열린 플러그인의 linked 연결을 훑어
//! 상세 캐시 없음 → 상세 요청, 포스터 없음(행·파일) → 포스터 요청, 시즌 행 캐시 없음 → 시즌 요청을 만든다.
//! 모두 **노드 기원**(deferred → 승격 패스가 `node_eligible` 로 그룹 판정). 언어는 앱 언어 — 같은 작품의 다른 언어 캐시가 있으면 있는 것으로 본다.

use std::time::Duration;

use mam_db::plugin_struct::KEY_SEP;
use mam_db::tmdb::MediaType;
use mam_db::tmdb::links::{LinkState, link_get, linked_page};
use mam_db::tmdb::refs::season_refs_page;
use mam_db::tmdb::requests::ReqState;
use rusqlite::{Connection, OptionalExtension, params};

use super::WorkerCore;
use crate::plugin_files::images::ImageId;
use crate::tmdb::reqspec::{self, NodeRef, ReqSpec};
use crate::tmdb::trim::Detail;
use crate::tmdb::{query, store};

const WRITE_WAIT: Duration = Duration::from_secs(5);

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RepairReport {
    pub detail: usize,
    pub poster: usize,
    pub season: usize,
}

impl RepairReport {
    pub fn total(&self) -> usize {
        self.detail + self.poster + self.season
    }
}

fn provider_name(conn: &Connection, pr: i64, vr: i64) -> rusqlite::Result<Option<String>> {
    conn.prepare_cached(
        "SELECT name FROM plugin_providers WHERE plugin_ref = ?1 AND provider_ref = ?2",
    )?
    .query_row(params![pr, vr], |r| r.get(0))
    .optional()
}

impl WorkerCore {
    pub fn repair(&self) -> RepairReport {
        let mut report = RepairReport::default();
        let names = self.plugin_names();
        let lang = self.lang();
        let mut left = self.t.repair_batch;
        for (pr, plugin_id) in &names {
            if left == 0 {
                break;
            }
            if !self.s.gate.state(plugin_id, &*self.s.grants).is_open() {
                continue;
            }
            let specs = self.repair_plugin(plugin_id, *pr, lang, left);
            left = left.saturating_sub(specs.len());
            if specs.is_empty() {
                continue;
            }
            for s in &specs {
                match s.kind {
                    mam_db::tmdb::requests::ReqKind::Poster => report.poster += 1,
                    mam_db::tmdb::requests::ReqKind::Season => report.season += 1,
                    _ => report.detail += 1,
                }
            }
            let (pr, now) = (*pr, self.now());
            let _ = self.write_low(WRITE_WAIT, move |conn| {
                let tx = conn.transaction()?;
                for s in &specs {
                    s.insert(&tx, pr, ReqState::Deferred, now, now)?;
                }
                tx.commit()?;
                Ok(())
            });
        }
        report
    }

    /// 한 플러그인의 보수 후보 (커서 이어서, 최대 `limit`건 — 요청 행 생성은 호출자가 한다)
    fn repair_plugin(
        &self,
        plugin_id: &str,
        pr: i64,
        lang: &'static str,
        limit: usize,
    ) -> Vec<ReqSpec> {
        let now = self.now();
        let (cur_l, cur_s) = {
            let st = self.st();
            (
                st.repair_linked.get(&pr).cloned(),
                st.repair_season.get(&pr).cloned(),
            )
        };
        let pid = plugin_id.to_owned();
        let res = self.s.pool.read(|conn| {
            let mut specs: Vec<ReqSpec> = Vec::new();
            // 연결 → 상세·포스터
            let page = linked_page(
                conn,
                pr,
                cur_l.as_ref().map(|(p, k)| (*p, k.as_str())),
                limit,
            )?;
            for t in &page {
                let Some(p) = provider_name(conn, pr, t.provider_ref)? else {
                    continue;
                };
                let node = NodeRef {
                    p,
                    k: t.key_path.clone(),
                };
                match store::any_language(
                    conn,
                    pr,
                    &query::detail_key_range(t.media_type, t.tmdb_id),
                    now,
                )? {
                    None => specs.extend(
                        reqspec::detail(t.media_type, t.tmdb_id, lang, Some(&node), false).map(
                            |mut s| {
                                s.priority = reqspec::PRIO_REPAIR;
                                s
                            },
                        ),
                    ),
                    Some((key, row)) => {
                        let file = row
                            .body
                            .as_deref()
                            .and_then(|b| serde_json::from_str::<Detail>(b).ok())
                            .and_then(|d| d.poster_path);
                        let has_image = row
                            .poster_image_id
                            .as_deref()
                            .and_then(ImageId::parse)
                            .is_some_and(|i| {
                                self.s.images.contains_image(&pid, &i).unwrap_or(false)
                            });
                        if let (Some(file), false) = (file, has_image) {
                            specs.extend(reqspec::poster(&file, &key, Some(&node), false).map(
                                |mut s| {
                                    s.priority = reqspec::PRIO_REPAIR;
                                    s
                                },
                            ));
                        }
                    }
                }
            }
            let next_l = (page.len() >= limit)
                .then(|| page.last().map(|t| (t.provider_ref, t.key_path.clone())))
                .flatten();
            // 시즌 번호 → 시즌 요청 (부모 1단 노드의 유효 연결이 tv 일 때만)
            let room = limit.saturating_sub(specs.len());
            let mut next_s = None;
            if room > 0 {
                let seasons = season_refs_page(
                    conn,
                    pr,
                    cur_s.as_ref().map(|(p, k)| (*p, k.as_str())),
                    room,
                )?;
                for s in &seasons {
                    let parent = s.key_path.split(KEY_SEP).next().unwrap_or("");
                    let Some(link) = link_get(conn, pr, s.provider_ref, parent)? else {
                        continue;
                    };
                    let Some((MediaType::Tv, id)) =
                        link.target.filter(|_| link.state == LinkState::Linked)
                    else {
                        continue;
                    };
                    let range = (
                        format!("n1:{id}:{}:", s.season),
                        format!("n1:{id}:{};", s.season),
                    );
                    if store::any_language(conn, pr, &range, now)?.is_some() {
                        continue;
                    }
                    let Some(p) = provider_name(conn, pr, s.provider_ref)? else {
                        continue;
                    };
                    let node = NodeRef {
                        p,
                        k: parent.to_owned(),
                    };
                    specs.extend(reqspec::season(id, s.season, lang, Some(&node), false).map(
                        |mut r| {
                            r.priority = reqspec::PRIO_REPAIR;
                            r
                        },
                    ));
                }
                next_s = (seasons.len() >= room)
                    .then(|| seasons.last().map(|s| (s.provider_ref, s.key_path.clone())))
                    .flatten();
            }
            Ok((specs, next_l, next_s))
        });
        let Ok((specs, next_l, next_s)) = res else {
            return Vec::new();
        };
        let mut st = self.st();
        match next_l {
            Some(c) => st.repair_linked.insert(pr, c),
            None => st.repair_linked.remove(&pr),
        };
        match next_s {
            Some(c) => st.repair_season.insert(pr, c),
            None => st.repair_season.remove(&pr),
        };
        specs
    }
}
