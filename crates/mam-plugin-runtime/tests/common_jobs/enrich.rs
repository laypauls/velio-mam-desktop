//! 보강(enrichment) 시험 보조 — TMDB 서비스(스텁 HTTP·이미지) 연결, 구성 노드 만들기, 보강 대상 레지스트리 등록, 보강 작업 조회.
//! 보강 호출 자체는 `TestInvoker::set_enrich` 의 클로저가 대신한다(실제 게이트웨이 `meta.*` 는 그 클로저가 `InvokeScope::for_node` 로 부른다).

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mam_core::plugin_files::PluginDataLayout;
use mam_core::plugin_files::images::{
    AllowedUrl, FetchError, ImageFetcher, ImageLimits, PluginImageStore,
};
use mam_core::tmdb::{
    ApiKey, Limiter, MissBuffer, TmdbGate, TmdbHttp, TmdbKeySource, TmdbRequest, TmdbResponse,
    TmdbService, TmdbShared, TransportError,
};
use mam_db::plugin_struct::nodes::{PathStep, ensure_path};
use mam_db::{Priority, plugin_registry};
use mam_plugin_gateway::Gateway;
use mam_plugin_gateway::{EnricherDecl, TreeDecl};
use mam_plugin_host::{CallCx, HostApi, HostError, InvokeScope, NodeScope};
use mam_plugin_runtime::{InvokeError, Permission, RunError};
use serde_json::{Value, json};
use tempfile::TempDir;

use super::{EnrichCall, Env, Plugin, plugin_id};

/// 보강 플러그인 E, 구성 플러그인 SM(구성 provider `series`)
pub const E: &str = "com.example.enrich";
pub const SM: &str = "com.example.sm";
pub const SM_PROVIDER: &str = "series";
/// 32자 hex = V3 키 형식 (시험 전용 값)
pub const KEY: &str = "0123456789abcdef0123456789abcdef";

#[derive(Default)]
pub struct CountHttp(pub AtomicUsize);

impl TmdbHttp for CountHttp {
    fn get(&self, _req: &TmdbRequest<'_>) -> Result<TmdbResponse, TransportError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(TransportError::Offline)
    }
}

struct NoFetch;

impl ImageFetcher for NoFetch {
    fn get(&self, _: &AllowedUrl, _: u64, _: Duration) -> Result<Vec<u8>, FetchError> {
        Err(FetchError::Offline)
    }
}

#[derive(Default)]
pub struct Keys(Mutex<HashMap<String, String>>);

impl Keys {
    pub fn set(&self, plugin: &str, key: Option<&str>) {
        let mut m = self.0.lock().unwrap();
        match key {
            Some(k) => m.insert(plugin.to_owned(), k.to_owned()),
            None => m.remove(plugin),
        };
    }
}

impl TmdbKeySource for Keys {
    fn key(&self, plugin_id: &str) -> Option<ApiKey> {
        self.0.lock().unwrap().get(plugin_id).map(ApiKey::new)
    }
}

/// 보강 호출 대역에서 게이트웨이 호스트 함수를 부른다 — 호출 범위는 실제 디스패처가 만든 노드 범위 그대로
pub fn node_call(
    gw: &Gateway,
    plugin: &str,
    node: &NodeScope,
    method: &str,
    params: Value,
) -> Result<Value, HostError> {
    let pid = plugin_id(plugin);
    let scope = InvokeScope::for_node(node.clone())
        .with_deadline(std::time::Instant::now() + Duration::from_secs(10));
    gw.call(
        &CallCx {
            plugin: &pid,
            scope: &scope,
        },
        method,
        params,
    )
}

/// 게이트웨이에 연결된 TMDB 서비스 (스텁 HTTP — 호출 수만 센다, 항상 `Offline`)
pub struct Tmdb {
    pub svc: Arc<TmdbService>,
    pub http: Arc<CountHttp>,
    pub keys: Arc<Keys>,
    _images: TempDir,
}

/// 보강 작업 한 행
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ETask {
    pub key: String,
    pub target: i64,
    pub done: i64,
    pub status: String,
    pub attempts: i64,
    pub priority: i64,
    pub seasons: i64,
    pub last_error: Option<String>,
}

impl Env {
    /// TMDB 서비스를 게이트웨이에 연결한다. 게이트는 닫혀 있다 — 동의(`open_gate`)와 키가 있어야 연다
    pub fn attach_tmdb(&self) -> Tmdb {
        let images = TempDir::new().unwrap();
        let (http, keys) = (Arc::new(CountHttp::default()), Arc::new(Keys::default()));
        let grants = self.gw.grants_handle();
        let clock: mam_core::SharedClock = self.clock.clone();
        let store = Arc::new(PluginImageStore::new(
            Arc::clone(&self.pool),
            clock.clone(),
            PluginDataLayout::new(images.path().join("plugin-data")),
            Arc::new(NoFetch),
            ImageLimits::default(),
        ));
        let svc = Arc::new(TmdbService::new(TmdbShared {
            pool: Arc::clone(&self.pool),
            clock: clock.clone(),
            http: http.clone(),
            images: store,
            gate: Arc::new(TmdbGate::new(keys.clone())),
            miss: Arc::new(MissBuffer::new()),
            limiter: Arc::new(Limiter::new(clock)),
            grants: Arc::new(move |id| grants.allows(id, Permission::MetaTmdb)),
            app_language: Arc::new(|| "ko".to_owned()),
        }));
        assert!(self.gw.set_meta(Arc::clone(&svc)));
        svc.set_meta_targets(self.gw.enrich_targets());
        Tmdb {
            svc,
            http,
            keys,
            _images: images,
        }
    }

    /// 보강 플러그인 E 를 설치한다 (`meta.tmdb` 를 허용하지 않은 채 — 동의 전). 보강 provider `tmdb`(대상 shape `series`, 원천 `tmdb`)
    pub fn install_enricher(&self) {
        let mut p = Plugin::new(E, "scripted").enrichment("tmdb", "series", "tmdb");
        p.granted = Some(
            Permission::ALL
                .into_iter()
                .filter(|p| *p != Permission::MetaTmdb)
                .collect(),
        );
        p.install_hook = false;
        self.install(p);
    }

    /// 동의 + 키 — 게이트 ON (`tmdb_set_consent` 와 같은 효과: 허용 행에 `meta.tmdb` 를 더하고 재처리 표지를 쓴다)
    pub fn open_gate(&self, t: &Tmdb) {
        t.keys.set(E, Some(KEY));
        t.svc.set_consent(E, true).unwrap();
        self.gw
            .grants()
            .refresh(
                &self.pool,
                &plugin_id(E),
                std::time::Instant::now() + Duration::from_secs(10),
            )
            .unwrap();
    }

    /// 보강 대상 레지스트리 — E(보강)와 SM 의 구성 `series`(shape `series`)
    pub fn set_registry(&self, enricher_active: bool, tree_active: bool) {
        self.set_registry_for(enricher_active, SM, SM_PROVIDER, tree_active);
    }

    /// 보강 대상 레지스트리 — E(보강)와 임의의 구성 provider(shape `series`)
    pub fn set_registry_for(
        &self,
        enricher_active: bool,
        tree_plugin: &str,
        tree_provider: &str,
        tree_active: bool,
    ) {
        self.gw.enrich_targets().replace(
            vec![EnricherDecl {
                plugin: E.to_owned(),
                provider: "tmdb".to_owned(),
                shape: "series",
                source: "tmdb",
                active: enricher_active,
            }],
            vec![TreeDecl {
                plugin: tree_plugin.to_owned(),
                provider: tree_provider.to_owned(),
                shape: "series",
                active: tree_active,
            }],
        );
    }

    /// 구성 플러그인 SM 의 1단 노드를 만든다 (구성 기록 경로를 거치지 않으므로 touch 는 없다 — 시드가 채운다). 노드 id
    pub fn add_node(&self, key: &str, title: &str) -> i64 {
        let (key, title, now) = (key.to_owned(), title.to_owned(), self.clock_now());
        self.pool
            .write(Priority::High, move |c| {
                let tx = c.transaction()?;
                let pr = plugin_registry::ensure(&tx, SM).unwrap();
                let vr = plugin_registry::ensure_provider(&tx, pr, SM_PROVIDER)?;
                let id = ensure_path(
                    &tx,
                    pr,
                    vr,
                    &[PathStep {
                        key: &key,
                        title: &title,
                        sort_key: None,
                    }],
                    now,
                )
                .unwrap();
                tx.commit()?;
                Ok(id)
            })
            .unwrap()
    }

    pub fn rename_node(&self, key: &str, title: &str) {
        let (key, title) = (key.replace('\'', "''"), title.replace('\'', "''"));
        self.exec(&format!(
            "UPDATE plugin_struct_nodes SET title = '{title}' WHERE key_path = '{key}' AND depth = 1"
        ));
    }

    pub fn delete_nodes(&self) {
        self.exec("DELETE FROM plugin_struct_members; DELETE FROM plugin_struct_nodes");
    }

    fn clock_now(&self) -> i64 {
        use mam_db::Clock;
        self.clock.now_ms()
    }

    /// E 의 보강 작업 행 (key 순)
    pub fn etasks(&self) -> Vec<ETask> {
        self.pool
            .read(|c| {
                let mut st = c.prepare(
                    "SELECT key_path, target_revision, done_revision, status, attempts, priority, seasons, last_error
                     FROM plugin_enrich_tasks ORDER BY key_path",
                )?;
                let rows = st.query_map([], |r| {
                    Ok(ETask {
                        key: r.get(0)?,
                        target: r.get(1)?,
                        done: r.get(2)?,
                        status: r.get(3)?,
                        attempts: r.get(4)?,
                        priority: r.get(5)?,
                        seasons: r.get(6)?,
                        last_error: r.get(7)?,
                    })
                })?;
                Ok(rows.collect::<Result<Vec<_>, _>>()?)
            })
            .unwrap()
    }

    /// 링크 행 `(origin, state, media_type, tmdb_id)` — 구성 플러그인 SM 의 노드 key
    pub fn link(&self, key: &str) -> Option<(String, String, Option<String>, Option<i64>)> {
        let key = key.to_owned();
        self.pool
            .read(move |c| {
                Ok(c.query_row(
                    "SELECT origin, state, media_type, tmdb_id FROM tmdb_links WHERE key_path = ?1",
                    [key],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .ok())
            })
            .unwrap()
    }
}

// ── 디스패처 시험 공용 ────────────────────────────────────

/// 동의 전: `meta.tmdb` 허용 없음. 켜진 보강자 + 켜진 대상 구성 (레지스트리) + `meta.tmdb` 허용 — 게이트의 동의·키 부분은 시험이 연다
pub fn active_env() -> (Env, Tmdb) {
    let env = Env::new();
    let t = env.attach_tmdb();
    env.install_enricher();
    env.set_granted(E, &Permission::ALL);
    env.set_registry(true, true);
    (env, t)
}

/// 보강 호출 대역 — 노드 제목으로 실제 `meta.search`(노드 범위)를 부르고, 미스(`unavailable`)면 `{}`(보류), 히트면 첫 `tv` 결과로 연결한다
pub fn searching(env: &Env) {
    let gw = env.gw.clone();
    env.invoker.set_enrich(move |c: &EnrichCall| {
        let title = c.params["node"]["title"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        match node_call(
            &gw,
            &c.plugin,
            &c.node,
            "meta.search",
            json!({ "query": title }),
        ) {
            Ok(v) => {
                let hit = v["results"].as_array().and_then(|r| r.first()).cloned();
                Ok(match hit {
                    Some(h) => {
                        json!({"link": {"source": "tmdb", "type": h["type"], "id": h["id"]}})
                    }
                    None => json!({"link": null}),
                })
            }
            Err(e) if e.code == "unavailable" => Ok(json!({})),
            Err(e) => Err(RunError::Invoke(InvokeError::Plugin {
                code: e.code,
                message: e.message,
            })),
        }
    });
}

pub fn count(env: &Env, table: &str) -> i64 {
    env.count(&format!("SELECT COUNT(*) FROM {table}"))
}
