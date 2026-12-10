//! 구성 기록 → 보강 작업 touch (T-penrich-01 ~ 03 + 되돌아온 제목·시즌 attrs·비활성 보강자) — 실제 SQLite(V39), 같은 트랜잭션 보장.
//! 구성 provider 는 `R` 픽스처의 플러그인 `P`(shape `series`), 보강자 E 는 레지스트리에 직접 등록한다.
//!
//! 분류: Business rule(생성·제목 변경만 touch, 무변경 0) / Concurrency(같은 트랜잭션·롤백) / Boundary(되돌아온 제목·시즌만 변경) / Validation(비활성·미설치 보강자)

use crate::common::*;
use crate::meta_support::P;
use crate::record_struct_ref::{OPTS, PROVIDER, R, out, step};
use mam_db::Priority;
use mam_db::plugin_settings::{INSTALLED, put};
use mam_plugin_gateway::{Completion, EnricherDecl, NodeId, RecordError, StructOpts, TreeDecl};
use serde_json::{Value, json};

const E: &str = "com.example.enricher";
const SERIES: StructOpts = StructOpts {
    max_depth: 2,
    shape: Some("series"),
};

fn decl(plugin: &str, active: bool) -> EnricherDecl {
    EnricherDecl {
        plugin: plugin.to_owned(),
        provider: "tmdb".to_owned(),
        shape: "series",
        source: "tmdb",
        active,
    }
}

fn tree(active: bool) -> TreeDecl {
    TreeDecl {
        plugin: P.to_owned(),
        provider: PROVIDER.to_owned(),
        shape: "series",
        active,
    }
}

/// 구성 플러그인 `P` + 설치된 보강자 E(레지스트리에 켜짐으로 등록)
fn setup() -> R {
    let r = R::new(false);
    r.m.fx
        .pool
        .write(Priority::High, |c| {
            put(c, INSTALLED, E, r#"{"version":"1.0.0","installedAt":1}"#).unwrap();
            Ok(())
        })
        .unwrap();
    r.m.fx
        .gw
        .enrich_targets()
        .replace(vec![decl(E, true)], vec![tree(true)]);
    // 레지스트리 교체가 남긴 깨움 신호를 비운다 — 이후의 깨움은 커밋된 touch 만 만든다
    r.m.fx.gw.enrich_targets().wait(std::time::Duration::ZERO);
    r
}

/// `(key_path, target_revision, done_revision, status, priority)`
fn tasks(r: &R) -> Vec<(String, i64, i64, String, i64)> {
    r.m.fx.read(|c| {
        let mut st = c
            .prepare("SELECT key_path, target_revision, done_revision, status, priority FROM plugin_enrich_tasks ORDER BY key_path")
            .unwrap();
        st.query_map([], |x| {
            Ok((x.get(0)?, x.get(1)?, x.get(2)?, x.get(3)?, x.get(4)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
    })
}

/// 첫 작업 행의 실제 정수 키로 만든 `NodeId` — 게이트웨이가 기억하는 키와 같다
fn node_id(r: &R, key: &str) -> NodeId {
    let (e, o) = r.m.fx.read(|c| {
        c.query_row(
            "SELECT plugin_ref, provider_ref, node_plugin_ref, node_provider_ref FROM plugin_enrich_tasks LIMIT 1",
            [],
            |x| Ok(((x.get(0)?, x.get(1)?), (x.get(2)?, x.get(3)?))),
        )
        .unwrap()
    });
    NodeId {
        enricher: e,
        owner: o,
        key: key.to_owned(),
    }
}

fn show(title: &str) -> Value {
    out(vec![step("show", title, None)])
}

#[test]
fn t_penrich_01_a_new_depth1_node_touches_the_enricher_task_in_the_same_transaction() {
    // Arrange
    let r = setup();
    let a = r.asset("Shows/Show/E01.mkv");

    // Act
    let (_, changes) = r.record_with(a, show("Show"), SERIES).unwrap();

    // Assert — 작업 행 1개: 우선순위 30(NODE_CHANGED), 대기, target 1
    assert_eq!(changes.enrich_touched, 1);
    assert_eq!(
        tasks(&r),
        vec![("show".to_owned(), 1, 0, "pending".to_owned(), 30)]
    );
    assert!(
        r.m.fx.gw.enrich_targets().wait(std::time::Duration::ZERO),
        "a committed touch wakes the dispatcher"
    );
}

#[test]
fn t_penrich_01b_touch_rolls_back_with_the_record_when_the_write_fails() {
    // Arrange — 완료할 작업 행이 없다 (TaskGone → 트랜잭션 전체 롤백)
    let r = setup();
    let a = r.asset("Shows/Show/E01.mkv");

    // Act
    let res = r.m.fx.gw.record_structure_output_with_changes(
        P,
        PROVIDER,
        a,
        show("Show"),
        Completion {
            task_id: 999_999,
            processed_rev: 1,
        },
        SERIES,
        soon(),
    );

    // Assert — 노드도 보강 작업도 남지 않았고 깨움도 없다
    assert_eq!(res.unwrap_err(), RecordError::TaskGone);
    assert!(tasks(&r).is_empty());
    assert_eq!(r.n("plugin_struct_nodes"), 0);
    assert!(!r.m.fx.gw.enrich_targets().wait(std::time::Duration::ZERO));
}

#[test]
fn t_penrich_02_a_depth1_title_change_touches_again_and_raises_the_revision() {
    // Arrange
    let r = setup();
    let a = r.asset("Shows/Show/E01.mkv");
    r.record_with(a, show("Show"), SERIES).unwrap();

    // Act
    let (_, changes) = r.record_with(a, show("Show (2019)"), SERIES).unwrap();

    // Assert
    assert_eq!(changes.enrich_touched, 1);
    assert_eq!(
        tasks(&r),
        vec![("show".to_owned(), 2, 0, "pending".to_owned(), 30)]
    );
}

#[test]
fn t_penrich_03_unchanged_key_and_title_touch_nothing_even_when_only_sort_changes() {
    // Arrange
    let r = setup();
    let a = r.asset("Shows/Show/E01.mkv");
    r.record_with(a, show("Show"), SERIES).unwrap();
    // 작업을 끝낸 상태로 만든다 — 이후 touch 가 있으면 pending 으로 되살아난다
    r.m.fx
        .exec("UPDATE plugin_enrich_tasks SET status = 'done', done_revision = target_revision");

    // Act — 같은 기록 / 정렬 키만 다른 기록
    let (_, same) = r.record_with(a, show("Show"), SERIES).unwrap();
    let sorted = out(vec![json!({"key": "show", "title": "Show", "sort": 5})]);
    let (_, resorted) = r.record_with(a, sorted, SERIES).unwrap();

    // Assert
    assert_eq!((same.enrich_touched, resorted.enrich_touched), (0, 0));
    assert_eq!(
        tasks(&r),
        vec![("show".to_owned(), 1, 1, "done".to_owned(), 30)]
    );
}

#[test]
fn t_penrich_03b_a_title_the_enricher_already_processed_does_not_touch_again() {
    // Arrange — 두 자산이 같은 key 에 다른 제목을 번갈아 기록한다. 보강자는 제목 A 를 이미 처리했다
    let r = setup();
    let (a, b) = (r.asset("Shows/Show/E01.mkv"), r.asset("Shows/Show/E02.mkv"));
    r.record_with(a, show("A"), SERIES).unwrap();
    let node = node_id(&r, "show");
    r.m.fx.gw.enrich_targets().note_processed(node, "A");

    // Act — B(실제 변경) → A(처리한 제목으로 복귀) → A 다시(변화 없음) → B
    let touches: Vec<usize> = [("B", b), ("A", a), ("A", b), ("B", a)]
        .into_iter()
        .map(|(title, asset)| {
            r.record_with(asset, show(title), SERIES)
                .unwrap()
                .1
                .enrich_touched
        })
        .collect();

    // Assert — 처리한 제목 A 로 돌아온 `Retitled` 는 touch 하지 않는다. 실제로 다른 제목(B)만 touch (재호출은 제목이 바뀐 만큼)
    assert_eq!(touches, vec![1, 0, 0, 1]);
    assert_eq!(tasks(&r)[0].1, 3, "created(1) + B(2) + B again(3)");
}

#[test]
fn t_penrich_03c_a_created_node_always_touches_even_if_its_title_was_processed_before() {
    // Arrange — 노드가 비어 지워진 뒤 같은 key·제목으로 다시 만들어진다
    let r = setup();
    let a = r.asset("Shows/Show/E01.mkv");
    r.record_with(a, show("A"), SERIES).unwrap();
    let node = node_id(&r, "show");
    r.m.fx.gw.enrich_targets().note_processed(node, "A");
    r.m.fx
        .exec("DELETE FROM plugin_struct_members; DELETE FROM plugin_struct_nodes");

    // Act
    let (_, changes) = r.record_with(a, show("A"), SERIES).unwrap();

    // Assert
    assert_eq!(changes.enrich_touched, 1);
}

#[test]
fn t_penrich_03d_a_season_attrs_change_touches_the_parent_node_task_at_priority_40() {
    // Arrange — 시즌 1 로 기록한 뒤 작업이 끝났다
    let r = setup();
    let a = r.asset("Shows/Show/S01/E01.mkv");
    let season = |n: i64| {
        json!({"path": [{"key": "show", "title": "Show"}, {"key": "s", "title": "S", "attrs": {"season": n}}],
               "attrs": {"season": n, "episode": 1}})
    };
    r.record_with(a, season(1), SERIES).unwrap();
    r.m.fx
        .exec("UPDATE plugin_enrich_tasks SET status = 'done', done_revision = target_revision");

    // Act — 같은 값 재기록(변화 없음) → 시즌 번호가 바뀐 기록
    let (_, same) = r.record_with(a, season(1), SERIES).unwrap();
    let (_, changed) = r.record_with(a, season(2), SERIES).unwrap();

    // Assert — 제목은 그대로, 시즌 변화로만 부모(1단) 노드가 우선순위 40 으로 다시 대기
    assert_eq!(same.enrich_touched, 0);
    assert_eq!(changed.enrich_touched, 1);
    assert!(changed.season_changed && changed.root_change.is_none());
    assert_eq!(
        tasks(&r),
        vec![("show".to_owned(), 2, 1, "pending".to_owned(), 40)]
    );
}

#[test]
fn t_penrich_03e_inactive_uninstalled_or_unknown_enrichers_are_not_touched() {
    // Arrange — E 꺼짐 / 설치 안 된 보강자 / 대상 구성이 꺼짐
    let r = setup();
    let a = r.asset("Shows/Show/E01.mkv");
    let gw = r.m.fx.gw.enrich_targets();

    // Act + Assert
    gw.replace(vec![decl(E, false)], vec![tree(true)]);
    assert_eq!(
        r.record_with(a, show("A"), SERIES)
            .unwrap()
            .1
            .enrich_touched,
        0
    );
    gw.replace(vec![decl("com.example.ghost", true)], vec![tree(true)]);
    assert_eq!(
        r.record_with(a, show("B"), SERIES)
            .unwrap()
            .1
            .enrich_touched,
        0,
        "not installed"
    );
    gw.replace(vec![decl(E, true)], vec![tree(false)]);
    assert_eq!(
        r.record_with(a, show("C"), SERIES)
            .unwrap()
            .1
            .enrich_touched,
        0
    );
    assert!(tasks(&r).is_empty());
    // 켜지면 다시 touch 된다
    gw.replace(vec![decl(E, true)], vec![tree(true)]);
    assert_eq!(
        r.record_with(a, show("D"), SERIES)
            .unwrap()
            .1
            .enrich_touched,
        1
    );
}

#[test]
fn t_penrich_03f_without_a_registry_the_structure_path_writes_no_enrich_rows() {
    // Arrange — 레지스트리를 채우지 않은 게이트웨이 (레거시·시험 환경)
    let r = R::new(false);
    let a = r.asset("Shows/Show/E01.mkv");

    // Act
    let (_, changes) = r.record_with(a, show("Show"), OPTS).unwrap();

    // Assert
    assert_eq!(changes.enrich_touched, 0);
    assert_eq!(r.n("plugin_enrich_tasks"), 0);
}
