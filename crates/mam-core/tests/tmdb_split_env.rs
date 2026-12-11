//! 노드 소유자(구성 플러그인 `A` = `struct_env::PLUGIN`)와 메타 소유자(보강 플러그인 `E` = `tmdb_support::P`)가 다른 시험 환경.
//! 실제 SQLite(마이그레이션 적용)·실제 `DbGroupScope`·스텁 HTTP/이미지. `A` 는 동의·키·권한이 없다 (E 만 게이트 ON).
#![allow(dead_code)]

use std::sync::Arc;

use mam_core::plugin_struct::{StructParams, StructService};
use mam_core::tmdb::node_link::{NodeLinkRequests, enqueue_link_requests};
use mam_core::tmdb::worker::WorkerTuning;
use mam_core::tmdb::{DbGroupScope, StructParamsSource, TargetTree};
use mam_db::enrich_tasks::{Enricher, NodeKey, touch_node};
use mam_db::tmdb::MediaType;
use mam_db::tmdb::links::{LinkState, link_upsert_enrichment};
use mam_db::tmdb::refs::season_ref_upsert;
use mam_db::{Priority, plugin_registry};

use crate::common::env::AtomicClock;
use crate::plugin_image_support::png;
use crate::struct_env::{PLUGIN, PROVIDER, SEnv};
use crate::tmdb_support::{P, TmdbEnv, body, ok};

/// 메타 소유자
pub const E: &str = P;
/// 노드 소유자
pub const A: &str = PLUGIN;
pub const A_PROVIDER: &str = PROVIDER;

pub struct FixedParams(pub StructParams);

impl StructParamsSource for FixedParams {
    fn providers(&self, plugin_id: &str) -> Vec<(String, StructParams)> {
        if plugin_id == A {
            vec![(A_PROVIDER.to_owned(), self.0.clone())]
        } else {
            vec![]
        }
    }
}

pub struct W {
    pub s: SEnv,
    pub t: TmdbEnv,
}

/// E 만 게이트 ON, E 의 대상 트리 = A (`tree` provider). 그룹 판정은 A 의 manifest 값으로 한다
pub fn world() -> W {
    let s = SEnv::new();
    let clock = Arc::new(AtomicClock::new());
    let census = Arc::new(StructService::new(Arc::clone(&s.pool), clock.clone()));
    let params = StructParams {
        asset_kinds: vec![],
        min_members: 1,
        min_confidence: 0.6,
        exclude_by: vec![],
    };
    let probe = Arc::new(DbGroupScope::new(
        Arc::clone(&s.pool),
        Arc::new(FixedParams(params)),
        Some(census),
    ));
    let t = TmdbEnv::on(
        Arc::clone(&s.pool),
        s.dir.path(),
        clock,
        probe,
        WorkerTuning::default(),
        None,
    );
    let folder = s.folder("A", false, true);
    s.grp("g", &[folder]);
    t.open_gate();
    t.targets.set(E, vec![TargetTree::provider(A, A_PROVIDER)]);
    t.http.set(
        "/3/tv/1399",
        None,
        ok(body::detail_tv(
            1399,
            "왕좌의 게임",
            "줄거리",
            Some("/p.jpg"),
        )),
    );
    t.http.set(
        "/3/tv/7",
        None,
        ok(body::detail_tv(7, "다른 작품", "o", None)),
    );
    t.fetcher.set(
        "https://image.tmdb.org/t/p/w342/p.jpg",
        Ok(png(20, 20, [3, 3, 3])),
    );
    W { s, t }
}

impl W {
    pub fn now(&self) -> i64 {
        mam_db::Clock::now_ms(&*self.t.clock)
    }

    pub fn e_ref(&self) -> i64 {
        self.t.plugin_ref(E)
    }

    /// E 의 보강 provider `tmdb` (작업 FK)
    pub fn e_provider(&self) -> i64 {
        let e = self.e_ref();
        self.s
            .pool
            .write(Priority::High, move |c| {
                Ok(plugin_registry::ensure_provider(c, e, "tmdb")?)
            })
            .unwrap()
    }

    /// 그룹 안에 보이는 1단 노드 `key` (자산 `A/<key>.mkv` 가 `world()` 가 만든 그룹 폴더 `A` 에 있다)
    pub fn grouped_node(&self, key: &str) -> i64 {
        let node = self.s.node(&[key]);
        let a = self.s.asset_of(&format!("A/{key}.mkv"), "video");
        self.s.member(a, Some(node), "", 1.0);
        node
    }

    /// 그룹 밖 1단 노드 (자산이 어떤 그룹에도 속하지 않는 폴더)
    pub fn outside_node(&self, key: &str) -> i64 {
        let node = self.s.node(&[key]);
        let a = self.s.asset_of(&format!("B/{key}.mkv"), "video");
        self.s.member(a, Some(node), "", 1.0);
        node
    }

    /// E 가 `key` 노드에 자동 연결을 쓴다 (작성자 = E)
    pub fn enrich_link(&self, key: &str, state: LinkState, target: Option<(MediaType, i64)>) {
        let (e, now, pr, vr, key) = (
            self.e_ref(),
            self.now(),
            self.s.pr,
            self.s.vr,
            key.to_owned(),
        );
        self.s
            .pool
            .write(Priority::High, move |c| {
                link_upsert_enrichment(c, e, pr, vr, &key, state, target, now)?;
                Ok(())
            })
            .unwrap();
    }

    /// E 의 노드 작업을 touch 하고 `task_id` 를 돌려준다
    pub fn task(&self, key: &str) -> i64 {
        let (e, evr, now, pr, vr, k) = (
            self.e_ref(),
            self.e_provider(),
            self.now(),
            self.s.pr,
            self.s.vr,
            key.to_owned(),
        );
        self.s
            .pool
            .write(Priority::High, move |c| {
                let tx = c.transaction()?;
                touch_node(
                    &tx,
                    Enricher {
                        plugin_ref: e,
                        provider_ref: evr,
                    },
                    NodeKey {
                        plugin_ref: pr,
                        provider_ref: vr,
                        key_path: &k,
                    },
                    30,
                    now,
                )?;
                tx.commit()?;
                Ok(())
            })
            .unwrap();
        self.s.count(&format!(
            "SELECT task_id FROM plugin_enrich_tasks WHERE key_path = '{key}'"
        ))
    }

    /// 보강이 연결을 만든 뒤 넣는 상세·시즌 요청 (코어 함수 (b)) — 새 요청 수 `(detail, season)`
    pub fn enqueue(&self, key: &str, media: MediaType, id: i64, seasons: bool) -> (usize, usize) {
        let (e, now, pr, vr, k) = (
            self.e_ref(),
            self.now(),
            self.s.pr,
            self.s.vr,
            key.to_owned(),
        );
        self.s
            .pool
            .write(Priority::High, move |c| {
                let r = enqueue_link_requests(
                    c,
                    &NodeLinkRequests {
                        meta_plugin_id: E,
                        meta_plugin_ref: e,
                        node_plugin_id: A,
                        node_plugin_ref: pr,
                        provider: A_PROVIDER,
                        provider_ref: vr,
                        key: &k,
                        target: (media, id),
                        seasons,
                        lang: "ko-KR",
                        now,
                    },
                )?;
                Ok((r.detail, r.season))
            })
            .unwrap()
    }

    /// 1단 노드 `parent` 아래 2단 시즌 번호를 기록한다
    pub fn season_ref(&self, parent: &str, child: &str, season: i64) {
        let (pr, vr, now) = (self.s.pr, self.s.vr, self.now());
        let key = format!("{parent}{}{child}", mam_db::plugin_struct::KEY_SEP);
        self.s
            .pool
            .write(Priority::High, move |c| {
                season_ref_upsert(c, pr, vr, &key, season, now)?;
                Ok(())
            })
            .unwrap();
    }

    pub fn links_of(&self, ref_sql: &str) -> i64 {
        self.s
            .count(&format!("SELECT COUNT(*) FROM tmdb_links WHERE {ref_sql}"))
    }
}
