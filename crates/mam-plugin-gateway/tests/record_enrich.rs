//! 보강 provider 반환값 기록 (T-penrich-05 / 06 / 09 / 10) — 검증은 DB 전, 연결·요청·작업 완료는 한 트랜잭션. 실제 SQLite(V39), TMDB 호출 없음.
//!
//! 분류: Validation(output_invalid 전부·DB 무변경) / Business rule(보류·unlinked·review·사용자 고정 불변·seasons) /
//! Concurrency(재처리 멱등 — 쓰기 0, 호출 중 touch 는 pending 유지) / External(노드 소멸·권한 철회·미설치)

use crate::common::*;
use crate::meta_support::P;
use crate::record_struct_ref::{PROVIDER, R, step};
use mam_db::Priority;
use mam_db::enrich_tasks::{Enricher, NodeKey, touch_node};
use mam_db::plugin_registry;
use mam_db::plugin_settings::{INSTALLED, put};
use mam_db::tmdb::MediaType;
use mam_db::tmdb::links::link_set_user;
use mam_plugin_gateway::{EnrichRecord, EnrichRecorded, RecordError, StructOpts};
use mam_plugin_manifest::Permission as Perm;
use serde_json::{Value, json};

const E: &str = "com.example.enricher";
const SERIES: StructOpts = StructOpts {
    max_depth: 2,
    shape: Some("series"),
};

struct S {
    r: R,
    task: i64,
}

/// 구성 플러그인 `P`(노드 `show`·시즌 1 번호)와 보강자 E(설치·`meta.tmdb` 허용) + 노드 작업 1건(target 1)
fn setup() -> S {
    let r = R::new(false);
    r.m.fx
        .plugin(E, &ALL_PERMS, Some(&granted_json(&ALL_PERMS)), Some("true"));
    let a = r.asset("Shows/Show/S01/E01.mkv");
    r.record_with(
        a,
        json!({"path": [step("show", "Show", None), {"key": "s01", "title": "S1", "attrs": {"season": 1}}],
               "attrs": {"season": 1, "episode": 1}}),
        SERIES,
    )
    .unwrap();
    let task =
        r.m.fx
            .pool
            .write(Priority::High, |c| {
                put(c, INSTALLED, E, r#"{"version":"1.0.0","installedAt":1}"#).unwrap();
                let epr = plugin_registry::ensure(c, E).unwrap();
                let evr = plugin_registry::ensure_provider(c, epr, "tmdb")?;
                let npr = plugin_registry::lookup(c, P)?.unwrap();
                let nvr = plugin_registry::lookup_provider(c, npr, PROVIDER)?.unwrap();
                let tx = c.transaction()?;
                touch_node(
                    &tx,
                    Enricher {
                        plugin_ref: epr,
                        provider_ref: evr,
                    },
                    NodeKey {
                        plugin_ref: npr,
                        provider_ref: nvr,
                        key_path: "show",
                    },
                    30,
                    1,
                )?;
                tx.commit()?;
                Ok(c.query_row("SELECT task_id FROM plugin_enrich_tasks", [], |x| x.get(0))?)
            })
            .unwrap();
    S { r, task }
}

impl S {
    fn rec(&self, key: &str) -> EnrichRecord {
        EnrichRecord {
            plugin: E.to_owned(),
            provider: "tmdb".to_owned(),
            source: "tmdb",
            task_id: self.task,
            processed_rev: 1,
            prev_seasons: true,
            node_plugin: P.to_owned(),
            node_provider: PROVIDER.to_owned(),
            key: key.to_owned(),
        }
    }

    fn record(&self, o: Value) -> Result<EnrichRecorded, RecordError> {
        self.r
            .m
            .fx
            .gw
            .record_enrichment_output(self.rec("show"), o, soon())
    }

    /// `(status, done_revision, seasons, last_error)`
    fn task_row(&self) -> (String, i64, i64, Option<String>) {
        self.r.m.fx.read(|c| {
            c.query_row(
                "SELECT status, done_revision, seasons, last_error FROM plugin_enrich_tasks WHERE task_id = ?1",
                [self.task],
                |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?, x.get(3)?)),
            )
            .unwrap()
        })
    }

    /// 쓰기 흔적 — 연결 행(작성자 포함)·요청 행·캐시 행
    fn footprint(&self) -> Vec<String> {
        self.r.m.fx.read(|c| {
            let mut out = Vec::new();
            for sql in [
                "SELECT key_path || '|' || origin || '|' || state || '|' || IFNULL(media_type,'') || '|' || IFNULL(tmdb_id,'') || '|' || IFNULL(enrich_plugin_ref,'') || '|' || updated_at FROM tmdb_links",
                "SELECT request_key || '|' || state FROM tmdb_requests",
            ] {
                let mut st = c.prepare(sql).unwrap();
                out.extend(st.query_map([], |x| x.get::<_, String>(0)).unwrap().map(Result::unwrap));
            }
            out.sort();
            out
        })
    }
}

fn link_tv(id: i64) -> Value {
    json!({"link": {"source": "tmdb", "type": "tv", "id": id}})
}

#[test]
fn t_penrich_10_invalid_outputs_are_rejected_before_the_db_and_leave_the_task_pending() {
    // Arrange
    let s = setup();
    let bad: Vec<(&str, Value)> = vec![
        (
            "source mismatch",
            json!({"link": {"source": "imdb", "type": "tv", "id": 1}}),
        ),
        (
            "unknown type",
            json!({"link": {"source": "tmdb", "type": "person", "id": 1}}),
        ),
        ("id 0", link_tv(0)),
        ("id negative", link_tv(-3)),
        ("id 2^31", link_tv(2_147_483_648)),
        ("id float", link_tv_raw(json!(1.5))),
        ("id string", link_tv_raw(json!("1"))),
        (
            "review string",
            json!({"link": {"source": "tmdb", "type": "tv", "id": 1, "review": "yes"}}),
        ),
        (
            "link extra key",
            json!({"link": {"source": "tmdb", "type": "tv", "id": 1, "season": 1}}),
        ),
        ("link string", json!({"link": "tv/1"})),
        ("link array", json!({"link": []})),
        (
            "link missing id",
            json!({"link": {"source": "tmdb", "type": "tv"}}),
        ),
        ("unknown field", json!({"foo": 1})),
        (
            "unknown field next to link",
            json!({"link": null, "extra": true}),
        ),
        ("seasons string", json!({"seasons": "no"})),
        ("seasons number", json!({"seasons": 0})),
        ("scalar", json!(5)),
        ("string", json!("tv")),
        ("array", json!([])),
        ("bool", json!(true)),
    ];
    let before = s.footprint();

    for (what, o) in bad {
        // Act
        let res = s.record(o);

        // Assert — DB 에 닿기 전에 거부, 아무것도 쓰지 않았다
        assert!(
            matches!(res, Err(RecordError::OutputInvalid(_))),
            "{what}: {res:?}"
        );
        assert_eq!(s.footprint(), before, "{what}");
        assert_eq!(s.task_row(), ("pending".to_owned(), 0, 1, None), "{what}");
    }
}

fn link_tv_raw(id: Value) -> Value {
    json!({"link": {"source": "tmdb", "type": "tv", "id": id}})
}

#[test]
fn t_penrich_10b_a_link_to_a_movie_is_valid_for_the_tmdb_source() {
    // Arrange
    let s = setup();

    // Act
    let res = s
        .record(json!({"link": {"source": "tmdb", "type": "movie", "id": 2_147_483_647}}))
        .unwrap();

    // Assert — 경계값 id, 영화는 시즌 요청 없음
    assert!(res.link_written);
    assert_eq!(
        s.r.link("show"),
        Some((
            "auto".into(),
            "linked".into(),
            Some("movie".into()),
            Some(2_147_483_647)
        ))
    );
    assert!(
        s.r.keys()
            .iter()
            .all(|k| !k.starts_with("s1:") || k.starts_with("s1:multi"))
    );
    assert!(
        s.r.keys().iter().all(|k| !k.starts_with("t1:")),
        "no season request for a movie"
    );
}

#[test]
fn t_penrich_hold_null_and_empty_keep_the_previous_link_and_complete_the_task() {
    // Arrange — 먼저 연결을 만든다
    let s = setup();
    s.record(link_tv(5)).unwrap();
    let before = s.footprint();

    for o in [Value::Null, json!({}), json!({"seasons": true})] {
        // Act
        let res = s.record(o.clone()).unwrap();

        // Assert — 판단 보류: 연결·요청 그대로, 작업은 끝난다
        assert!(!res.link_written && res.requests == 0, "{o}");
        assert_eq!(s.footprint(), before, "{o}");
        assert_eq!(s.task_row().0, "done");
    }
}

#[test]
fn t_penrich_link_states_linked_review_and_unlinked_are_recorded_with_the_writer() {
    // Arrange
    let s = setup();

    // Act + Assert — unlinked(null) → linked → review
    assert!(s.record(json!({"link": null})).unwrap().link_written);
    assert_eq!(
        s.r.link("show"),
        Some(("auto".into(), "unlinked".into(), None, None))
    );
    assert_eq!(s.r.n("tmdb_requests"), 0, "unlinked makes no request");

    assert!(s.record(link_tv(7)).unwrap().link_written);
    assert_eq!(
        s.r.link("show"),
        Some(("auto".into(), "linked".into(), Some("tv".into()), Some(7)))
    );
    let writer: Option<i64> = s.r.m.fx.read(|c| {
        c.query_row(
            "SELECT enrich_plugin_ref FROM tmdb_links WHERE key_path = 'show'",
            [],
            |x| x.get(0),
        )
        .unwrap()
    });
    assert!(
        writer.is_some(),
        "the enricher is recorded as the writer (revocation finds it)"
    );

    let requests_before = s.r.n("tmdb_requests");
    let review = s
        .record(json!({"link": {"source": "tmdb", "type": "tv", "id": 8, "review": true}}))
        .unwrap();
    assert!(review.link_written);
    assert_eq!(
        s.r.link("show"),
        Some(("auto".into(), "review".into(), Some("tv".into()), Some(8)))
    );
    assert_eq!(
        s.r.n("tmdb_requests"),
        requests_before,
        "review gets no poster/detail request"
    );
}

#[test]
fn t_penrich_05_reprocessing_an_identical_result_writes_nothing() {
    // Arrange — 첫 처리: 연결 + 상세 + 시즌 1 요청
    let s = setup();
    let first = s.record(link_tv(5)).unwrap();
    assert!(first.link_written);
    assert_eq!(first.requests, 2, "detail + season 1");
    let before = s.footprint();
    s.r.m
        .fx
        .exec("UPDATE plugin_enrich_tasks SET target_revision = 2");

    // Act — 같은 결과를 새 revision 으로 다시 기록
    let again = s.record_rev(2, link_tv(5)).unwrap();

    // Assert — 연결·요청 쓰기 0 (같은 값이면 쓰지 않는다 / INSERT OR IGNORE), 작업만 끝난다
    assert!(!again.link_written);
    assert_eq!(again.requests, 0);
    assert_eq!(s.footprint(), before);
    assert_eq!(s.task_row().0, "done");
}

impl S {
    fn record_rev(&self, rev: i64, o: Value) -> Result<EnrichRecorded, RecordError> {
        let mut rec = self.rec("show");
        rec.processed_rev = rev;
        self.r.m.fx.gw.record_enrichment_output(rec, o, soon())
    }
}

#[test]
fn t_penrich_04b_a_touch_during_the_call_keeps_the_task_pending() {
    // Arrange — 호출 중에 touch 가 와서 target 이 올랐다 (처리한 revision 은 1)
    let s = setup();
    s.r.m
        .fx
        .exec("UPDATE plugin_enrich_tasks SET target_revision = 2");

    // Act
    s.record(link_tv(5)).unwrap();

    // Assert — 완료는 processed 까지만, 새 revision 이 남았으니 pending (다시 실행된다)
    assert_eq!(s.task_row().0, "pending");
    assert_eq!(s.task_row().1, 1);
}

#[test]
fn t_penrich_06_a_vanished_node_closes_the_task_as_node_gone_and_writes_nothing() {
    // Arrange — 노드가 비어 지워졌다
    let s = setup();
    s.r.m
        .fx
        .exec("DELETE FROM plugin_struct_members; DELETE FROM plugin_struct_nodes");

    // Act
    let res = s.record(link_tv(5)).unwrap();

    // Assert
    assert!(res.node_gone && !res.link_written);
    assert_eq!(
        s.task_row(),
        ("done".to_owned(), 1, 1, Some("node_gone".to_owned()))
    );
    assert_eq!(s.r.n("tmdb_links"), 0);
    assert_eq!(s.r.n("tmdb_requests"), 0);
}

#[test]
fn t_penrich_06b_an_unknown_node_owner_or_provider_is_node_gone_too() {
    // Arrange
    let s = setup();
    for (plugin, provider) in [("com.example.nobody", PROVIDER), (P, "no-such-provider")] {
        let mut rec = s.rec("show");
        rec.node_plugin = plugin.to_owned();
        rec.node_provider = provider.to_owned();

        // Act
        let res =
            s.r.m
                .fx
                .gw
                .record_enrichment_output(rec, link_tv(5), soon())
                .unwrap();

        // Assert
        assert!(res.node_gone, "{plugin}/{provider}");
    }
    assert_eq!(s.r.n("tmdb_links"), 0);
}

#[test]
fn t_penrich_09_a_user_pinned_link_is_never_changed_by_the_enrichment() {
    // Arrange — 사용자가 노드를 tv/99 로 고정했다
    let s = setup();
    s.r.m
        .fx
        .pool
        .write(Priority::High, |c| {
            let npr = plugin_registry::lookup(c, P)?.unwrap();
            let nvr = plugin_registry::lookup_provider(c, npr, PROVIDER)?.unwrap();
            link_set_user(c, npr, nvr, "show", Some((MediaType::Tv, 99)), 5)?;
            Ok(())
        })
        .unwrap();
    let pinned = s.r.link("show");

    // Act — 보강이 다른 작품 / unlinked / review 를 내도
    let a = s.record(link_tv(5)).unwrap();
    let b = s.record(json!({"link": null})).unwrap();
    let c = s
        .record(json!({"link": {"source": "tmdb", "type": "movie", "id": 6, "review": true}}))
        .unwrap();

    // Assert — 고정은 그대로, 연결은 한 번도 바뀌지 않았다. 요청은 유효 연결(고정된 99)의 것이다
    assert!(!a.link_written && !b.link_written && !c.link_written);
    assert_eq!(s.r.link("show"), pinned);
    assert_eq!(pinned.unwrap().3, Some(99));
    let keys = s.r.keys();
    assert!(keys.iter().any(|k| k.contains(":99:")), "{keys:?}");
    assert!(keys.iter().all(|k| !k.contains(":5:")), "{keys:?}");
}

#[test]
fn t_penrich_09b_an_enrichment_link_replaces_a_legacy_auto_link_but_not_vice_versa() {
    // Arrange — 레거시 자동 연결 (작성자 없음)
    let s = setup();
    s.r.m.fx.exec(&format!(
        "INSERT INTO tmdb_links (plugin_ref, provider_ref, key_path, origin, state, media_type, tmdb_id, updated_at)
         SELECT plugin_ref, provider_ref, 'show', 'auto', 'linked', 'tv', 1, 1
         FROM plugin_providers WHERE name = '{PROVIDER}' AND plugin_ref = (SELECT plugin_ref FROM plugins WHERE plugin_id = '{P}')"
    ));

    // Act
    let res = s.record(link_tv(2)).unwrap();

    // Assert — 보강 > 레거시: 덮어쓰고 작성자를 넘겨받는다
    assert!(res.link_written);
    assert_eq!(s.r.link("show").unwrap().3, Some(2));
}

#[test]
fn t_penrich_seasons_flag_controls_season_requests_and_is_stored_on_the_task() {
    // Arrange
    let s = setup();

    // Act — seasons:false → 상세 요청만
    let off = s
        .record(json!({"link": {"source": "tmdb", "type": "tv", "id": 5}, "seasons": false}))
        .unwrap();

    // Assert
    assert_eq!(off.requests, 1, "detail only");
    assert_eq!(s.task_row().2, 0, "the task remembers seasons=false");
    assert!(
        s.r.keys().iter().all(|k| !k.starts_with("t1:")),
        "{:?}",
        s.r.keys()
    );

    // Act — 다시 켠다: 시즌 요청이 늘고 작업의 seasons 가 1
    s.r.m
        .fx
        .exec("UPDATE plugin_enrich_tasks SET target_revision = 2");
    let on = s
        .record_rev(
            2,
            json!({"link": {"source": "tmdb", "type": "tv", "id": 5}}),
        )
        .unwrap();
    assert_eq!(on.requests, 1, "the season request appears");
    assert_eq!(s.task_row().2, 1);

    // 보류(Keep)는 직전 seasons 를 유지한다
    s.r.m
        .fx
        .exec("UPDATE plugin_enrich_tasks SET seasons = 0, target_revision = 3");
    let mut rec = s.rec("show");
    rec.processed_rev = 3;
    rec.prev_seasons = false;
    s.r.m
        .fx
        .gw
        .record_enrichment_output(rec, json!({}), soon())
        .unwrap();
    assert_eq!(s.task_row().2, 0);
}

#[test]
fn t_penrich_07b_a_revoked_source_permission_writes_nothing() {
    // Arrange — 호출 중 동의가 철회돼 `meta.tmdb` 허용이 사라졌다
    let s = setup();
    let without: Vec<Perm> = ALL_PERMS
        .into_iter()
        .filter(|p| *p != Perm::MetaTmdb)
        .collect();
    s.r.m
        .fx
        .set_settings(E, Some("true"), Some(&granted_json(&without)));
    s.r.m
        .fx
        .gw
        .grants()
        .refresh(&s.r.m.fx.pool, &crate::common::plugin_id(E), soon())
        .unwrap();
    let before = s.footprint();

    // Act
    let res = s.record(link_tv(5));

    // Assert — 연결도 요청도 없고 작업은 그대로 pending
    assert_eq!(
        res.unwrap_err(),
        RecordError::PermissionDenied(Perm::MetaTmdb)
    );
    assert_eq!(s.footprint(), before);
    assert_eq!(s.task_row().0, "pending");
}

#[test]
fn t_penrich_07c_an_uninstalled_enricher_or_missing_task_row_rolls_everything_back() {
    // Arrange
    let s = setup();
    let before = s.footprint();

    // Act + Assert — 작업 행이 지워졌다(TaskGone): 연결·요청 롤백
    s.r.m.fx.exec("DELETE FROM plugin_enrich_tasks");
    assert_eq!(s.record(link_tv(5)).unwrap_err(), RecordError::TaskGone);
    assert_eq!(s.footprint(), before);

    // 보강자 제거: NotInstalled
    s.r.m.fx.exec(&format!(
        "DELETE FROM settings WHERE key = 'plugin_installed:{E}'"
    ));
    assert_eq!(s.record(link_tv(5)).unwrap_err(), RecordError::NotInstalled);
    assert_eq!(s.footprint(), before);
}

#[test]
fn t_penrich_close_done_keeps_pending_when_a_touch_arrived_during_the_call() {
    // Arrange — 노드가 사라졌지만 호출 중 touch 가 와서 target 이 올랐다
    let s = setup();
    s.r.m
        .fx
        .exec("UPDATE plugin_enrich_tasks SET target_revision = 2");
    s.r.m
        .fx
        .exec("DELETE FROM plugin_struct_members; DELETE FROM plugin_struct_nodes");

    // Act
    let res = s.record(link_tv(5)).unwrap();

    // Assert — 닫지 않고 대기 (다음 실행에서 다시 노드 없음을 확인한다)
    assert!(res.node_gone);
    assert_eq!(s.task_row(), ("pending".to_owned(), 1, 1, None));
}
