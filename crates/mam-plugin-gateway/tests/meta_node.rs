//! 노드 범위 `meta.search`·`meta.details` (T-tmdb-gw-node-01 ~ 03) — 보강 호출(`InvokeScope.node`)과 자산 호출의 맥락별 규칙.
//! 노드 호출은 `assetId` 가 있으면 `bad_request`, 자산 호출은 없으면 `bad_request`, 노드 미스의 대기자는 범위의 작업이다(params 가 아니다).
//!
//! 분류: Validation(맥락별 assetId 규칙) / Business rule(노드 미스 대기자·게이트) / Time(stale 갱신) / Happy(캐시 히트)

use crate::common::*;
use crate::meta_support::*;
use mam_db::tmdb::MediaType;
use mam_plugin_host::{InvokeScope, NodeScope};
use serde_json::{Value, json};

struct S {
    m: MetaFx,
    plugin: mam_plugin_manifest::PluginId,
    asset: i64,
}

fn setup() -> S {
    let m = MetaFx::new();
    let plugin = m.plugin();
    m.open_gate();
    m.fx.add_folder("Shows");
    let asset = m.fx.add_asset("video", "Shows/The Forest/E01.mkv");
    S { m, plugin, asset }
}

fn node(task_id: i64) -> InvokeScope {
    InvokeScope::for_node(NodeScope {
        task_id,
        owner_plugin: "com.example.sm".to_owned(),
        owner_provider: "series".to_owned(),
        key: "the-forest".to_owned(),
    })
    .with_deadline(soon())
}

impl S {
    fn node_call(
        &self,
        task: i64,
        method: &str,
        params: Value,
    ) -> Result<Value, mam_plugin_host::HostError> {
        self.m
            .fx
            .call_scope(&self.plugin, &node(task), method, params)
    }

    fn asset_call(&self, method: &str, params: Value) -> Result<Value, mam_plugin_host::HostError> {
        self.m.fx.call(&self.plugin, &[self.asset], method, params)
    }
}

fn err(r: Result<Value, mam_plugin_host::HostError>) -> (String, String) {
    let e = r.expect_err("expected an error");
    (e.code, e.message)
}

#[test]
fn t_tmdb_gw_node_01_node_call_with_asset_id_is_bad_request_and_records_nothing() {
    // Arrange
    let s = setup();

    // Act + Assert — 실제 자산 id 든 아니든 `assetId` 가 있으면 거부 (두 메서드 모두)
    for asset in [json!(s.asset), json!(999_999), json!("x")] {
        assert_eq!(
            err(s.node_call(
                7,
                "meta.search",
                json!({"assetId": asset, "query": "forest"})
            )),
            ("bad_request".into(), "invalid params".into())
        );
        assert_eq!(
            err(s.node_call(
                7,
                "meta.details",
                json!({"assetId": asset, "type": "tv", "id": 5})
            )),
            ("bad_request".into(), "invalid params".into())
        );
    }
    assert!(
        s.m.svc.miss().is_empty(),
        "a rejected call must not record a waiter"
    );
    assert_eq!(s.m.calls(), 0);
}

#[test]
fn t_tmdb_gw_node_02_asset_call_without_asset_id_is_bad_request() {
    // Arrange
    let s = setup();

    // Act + Assert — 생략·null 모두 거부 (자산 범위 호출은 `assetId` 필수)
    for p in [
        json!({"query": "forest"}),
        json!({"assetId": null, "query": "forest"}),
    ] {
        assert_eq!(
            err(s.asset_call("meta.search", p)),
            ("bad_request".into(), "invalid params".into())
        );
    }
    assert_eq!(
        err(s.asset_call("meta.details", json!({"type": "tv", "id": 5}))),
        ("bad_request".into(), "invalid params".into())
    );
    // 범위 밖 자산은 그대로 not_found
    assert_eq!(
        err(s.asset_call(
            "meta.search",
            json!({"assetId": 424_242, "query": "forest"})
        )),
        ("not_found".into(), "asset not found".into())
    );
    assert!(s.m.svc.miss().is_empty());
}

#[test]
fn t_tmdb_gw_node_03_node_miss_records_the_scope_task_as_the_waiter() {
    // Arrange
    let s = setup();

    // Act — 같은 질의를 서로 다른 작업이 (검색·상세 둘 다)
    let a = s.node_call(7, "meta.search", json!({"query": "The Forest"}));
    let b = s.node_call(9, "meta.search", json!({"query": "  the FOREST "}));
    let c = s.node_call(7, "meta.details", json!({"type": "tv", "id": 5}));

    // Assert — 오류 형태는 자산 호출과 같고(`unavailable`), 대기자는 작업 id (자산 아님)
    for r in [a, b, c] {
        assert_eq!(
            err(r),
            ("unavailable".into(), "metadata is not cached yet".into())
        );
    }
    let mut entries = s.m.svc.miss().drain();
    entries.sort_by(|x, y| x.key.cmp(&y.key));
    assert_eq!(entries.len(), 2);
    let search = entries.iter().find(|e| e.key.starts_with("s1:")).unwrap();
    let mut tasks = search.tasks.clone();
    tasks.sort_unstable();
    assert_eq!(tasks, vec![7, 9]);
    assert!(search.assets.is_empty(), "no asset waits on a node call");
    let detail = entries.iter().find(|e| e.key.starts_with("d1:")).unwrap();
    assert_eq!(detail.tasks, vec![7]);
    assert!(detail.assets.is_empty());
    assert_eq!(s.m.calls(), 0, "the call never reaches TMDB");
}

#[test]
fn t_tmdb_gw_node_03b_node_miss_with_a_closed_gate_still_records_and_says_disabled() {
    // Arrange — 키 없음 → 게이트 닫힘
    let s = setup();
    s.m.keys.set(P, None);

    // Act
    let r = s.node_call(3, "meta.search", json!({"query": "forest"}));

    // Assert
    assert_eq!(
        err(r),
        ("unavailable".into(), "metadata lookup is disabled".into())
    );
    assert_eq!(s.m.svc.miss().drain()[0].tasks, vec![3]);
}

#[test]
fn t_tmdb_gw_node_03c_node_hit_returns_results_and_stale_refresh_waits_on_the_task() {
    // Arrange — 신선한 검색 / 8일 전(stale) 검색 / 상세
    let s = setup();
    s.m.seed_search(
        "ko-KR",
        "fresh show",
        vec![candidate(1, MediaType::Tv, "Fresh")],
        T0,
    );
    s.m.seed_search(
        "ko-KR",
        "old show",
        vec![candidate(2, MediaType::Tv, "Old")],
        T0 - 8 * DAY,
    );
    s.m.seed_detail(&detail(5, MediaType::Tv, "Forest"), "ko-KR", T0);

    // Act
    let fresh = s
        .node_call(4, "meta.search", json!({"query": "fresh show"}))
        .unwrap();
    let stale = s
        .node_call(4, "meta.search", json!({"query": "old show"}))
        .unwrap();
    let d = s
        .node_call(4, "meta.details", json!({"type": "tv", "id": 5}))
        .unwrap();

    // Assert
    assert_eq!(fresh["results"][0]["id"], 1);
    assert_eq!(fresh["stale"], false);
    assert_eq!(stale["stale"], true);
    assert_eq!(d["item"]["id"], 5);
    let entries = s.m.svc.miss().drain();
    assert_eq!(entries.len(), 1, "only the stale entry queues a refresh");
    assert_eq!(entries[0].key, "s1:multi:ko-KR:old show");
    assert!(entries[0].params.contains(r#""o":"r""#));
    assert_eq!(entries[0].tasks, vec![4]);
    assert!(entries[0].assets.is_empty());
}
