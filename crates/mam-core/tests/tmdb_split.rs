//! 노드 소유자 ≠ 메타 소유자 분리 (T-tmdb-split-view-01·02, T-tmdb-scope-12, T-tmdb-split-edit-01, T-tmdb-split-status-01, T-tmdb-split-ref-01) —
//! 실제 SQLite·실제 `DbGroupScope`·스텁 HTTP. 노드 소유자 A(동의·키·권한 없음)의 연결을 보강 플러그인 E(게이트 ON)의 캐시·이미지로 보여 준다.
//!
//! 분류: Happy (A 노드 + E 캐시 표시, 그룹 안 → 조회 1) / Business rule (그룹 밖 → `deferred(scope)`·HTTP 0, `NodeRef.g` 가 판정 소유자,
//! 이미지 행은 E) / Validation (A 의 게이트는 닫혀 있고 A 의 요청은 0) / Boundary (E 가 레지스트리에 없음, 대상 트리 합계).

use mam_core::tmdb::reqspec::{self, NodeRef};
use mam_core::tmdb::{MetaState, StatusEnv, TargetTree};
use mam_db::Priority;
use mam_db::tmdb::MediaType;
use mam_db::tmdb::links::LinkState;
use mam_db::tmdb::requests::{DeferReason, ReqState};

use crate::tmdb_split_env::{A, A_PROVIDER, E, W, world};

const TV: (MediaType, i64) = (MediaType::Tv, 1399);

/// E 가 연결을 쓰고 상세 요청을 넣은 뒤 워커를 돌려 상세·포스터를 받는다
fn linked_and_fetched(w: &W, key: &str) -> i64 {
    let node = w.grouped_node(key);
    w.enrich_link(key, LinkState::Linked, Some(TV));
    let (detail, _) = w.enqueue(key, TV.0, TV.1, false);
    assert_eq!(detail, 1, "상세 요청이 E 의 요청으로 들어간다");
    w.t.advance(21_000);
    w.t.core.tick();
    node
}

#[test]
fn t_tmdb_split_view_01_node_owner_link_is_shown_with_the_meta_owners_cache() {
    // Arrange: A 의 노드 + E 가 쓴 연결, E 의 게이트만 열려 있다
    let w = world();
    assert!(!w.t.service.gate_open(A), "A 는 동의·키·권한이 없다");

    // Act
    let node = linked_and_fetched(&w, "k1");
    let split = w.t.service.node_meta(A, A_PROVIDER, E, &[node]).unwrap();
    let legacy_id = w.t.service.node_meta(A, A_PROVIDER, A, &[node]).unwrap();

    // Assert: 연결은 A, 제목·포스터는 E 의 캐시 — A 로 읽으면 캐시가 없어 제목이 없다
    let m = &split[0];
    assert_eq!((m.state, m.origin), (MetaState::Linked, Some("auto")));
    assert_eq!(m.title.as_deref(), Some("왕좌의 게임"));
    assert_eq!((m.media_type, m.tmdb_id), (Some("tv"), Some(1399)));
    assert!(m.poster_image_id.is_some() && !m.pending);
    assert_eq!(legacy_id[0].state, MetaState::Linked);
    assert_eq!(legacy_id[0].title, None, "A 의 캐시는 비어 있다");
    assert_eq!(legacy_id[0].poster_image_id, None);
    // A 는 요청·캐시·동의를 하나도 만들지 않았다
    let a_ref = w.s.pr;
    assert_eq!(
        w.t.count(&format!(
            "SELECT COUNT(*) FROM tmdb_requests WHERE plugin_ref = {a_ref}"
        )),
        0
    );
    assert_eq!(
        w.t.count(&format!(
            "SELECT COUNT(*) FROM tmdb_cache WHERE plugin_ref = {a_ref}"
        )),
        0
    );
    assert_eq!(
        w.t.service
            .status(A, StatusEnv::default())
            .unwrap()
            .consent_at,
        None
    );
    // 상세는 E 의 이름으로 한 번만 받았다
    assert_eq!(w.t.http.count_path("/3/tv/1399"), 1);
    // 노드 상세도 같은 두 신원으로 읽힌다
    let detail = w.t.service.node_detail(A, A_PROVIDER, E, node).unwrap();
    assert_eq!(detail.overview.as_deref(), Some("줄거리"));
    assert_eq!(
        w.t.service.node_target(A, A_PROVIDER, E, node).unwrap(),
        Some(TV)
    );
    assert_eq!(
        w.t.service.node_target(A, A_PROVIDER, A, node).unwrap(),
        Some(TV),
        "연결만 있으면 대상은 보인다"
    );
}

#[test]
fn t_tmdb_split_view_02_the_poster_image_row_belongs_to_the_meta_owner() {
    // Arrange / Act
    let w = world();
    let node = linked_and_fetched(&w, "k1");

    // Assert: 이미지 행은 E 의 plugin_ref, A 에는 없다
    let (e, a) = (w.e_ref(), w.s.pr);
    assert_eq!(
        w.t.count(&format!(
            "SELECT COUNT(*) FROM plugin_images WHERE plugin_ref = {e} AND source = 'tmdb'"
        )),
        1
    );
    assert_eq!(
        w.t.count(&format!(
            "SELECT COUNT(*) FROM plugin_images WHERE plugin_ref = {a}"
        )),
        0
    );
    let id = w.t.service.node_meta(A, A_PROVIDER, E, &[node]).unwrap()[0]
        .poster_image_id
        .clone()
        .unwrap();
    assert_eq!(
        w.t.count(&format!(
            "SELECT COUNT(*) FROM plugin_images WHERE plugin_ref = {e} AND image_id = '{id}'"
        )),
        1
    );
    // 저장소 사용량도 E 에만 잡힌다 (이미지 파일은 E 의 폴더에만 있다)
    assert_eq!(w.t.images.usage(E).unwrap().1, 1);
    assert_eq!(w.t.images.usage(A).unwrap().1, 0);
    let parsed = mam_core::plugin_files::images::ImageId::parse(&id).unwrap();
    assert!(w.t.images.contains_image(E, &parsed).unwrap());
    assert!(!w.t.images.contains_image(A, &parsed).unwrap());
}

#[test]
fn t_tmdb_scope_12_a_node_outside_every_group_stays_deferred_with_zero_http() {
    // Arrange: 그룹 안 노드 k1(1399), 그룹 밖 노드 k2(7) — 둘 다 E 가 연결을 쓰고 요청을 넣었다
    let w = world();
    w.grouped_node("k1");
    w.outside_node("k2");
    for (key, id) in [("k1", 1399), ("k2", 7)] {
        w.enrich_link(key, LinkState::Linked, Some((MediaType::Tv, id)));
        w.enqueue(key, MediaType::Tv, id, false);
    }
    w.t.advance(21_000);

    // Act
    w.t.core.tick();

    // Assert: 그룹 안은 조회, 밖은 scope 로 남고 HTTP 0
    assert_eq!(w.t.http.count_path("/3/tv/1399"), 1);
    assert_eq!(w.t.http.count_path("/3/tv/7"), 0);
    let blocked = w.t.request(E, "d1:tv:7:ko-KR").unwrap();
    assert_eq!(
        (blocked.state, blocked.reason),
        (ReqState::Deferred, Some(DeferReason::Scope))
    );
    assert!(
        w.t.request(E, "d1:tv:1399:ko-KR").is_none(),
        "받아서 요청 행이 지워졌다"
    );
}

#[test]
fn t_tmdb_scope_12b_the_group_check_uses_the_node_owner_g_and_a_missing_g_means_the_request_owner()
{
    // Arrange: 그룹 안 노드 k1 에 대해 같은 상세를 g 있는/없는 두 요청으로 넣는다
    let w = world();
    w.grouped_node("k1");
    w.enrich_link("k1", LinkState::Linked, Some(TV));
    let now = w.now();
    let e = w.e_ref();
    let with_g = NodeRef::of_owner(A_PROVIDER, "k1", A, E);
    let without_g = NodeRef::owned(A_PROVIDER, "k1");
    for (node, id) in [(with_g, 1399), (without_g, 7)] {
        let spec = reqspec::detail(MediaType::Tv, id, "ko-KR", Some(&node), false).unwrap();
        w.s.pool
            .write(Priority::High, move |c| {
                Ok(spec.insert(c, e, ReqState::Deferred, now, now)?)
            })
            .unwrap();
    }

    // Act
    w.t.core.tick();

    // Assert: g=A 는 A 의 그룹 판정을 받아 조회, g 없음은 E 를 노드 소유자로 보므로(E 는 구성이 없다) scope
    assert_eq!(w.t.http.count_path("/3/tv/1399"), 1);
    assert_eq!(w.t.http.count_path("/3/tv/7"), 0);
    let r = w.t.request(E, "d1:tv:7:ko-KR").unwrap();
    assert_eq!(r.reason, Some(DeferReason::Scope));
}

#[test]
fn t_tmdb_split_edit_01_set_link_pins_under_the_node_owner_and_requests_under_the_meta_owner() {
    // Arrange
    let w = world();
    let node = w.grouped_node("k1");

    // Act: 사용자 고정 — 연결은 A, 상세 요청은 E (사용자 IPC 기원이라 그룹 판정 없음)
    w.t.service
        .set_link(A, A_PROVIDER, E, node, Some(TV))
        .unwrap();
    let (e, a) = (w.e_ref(), w.s.pr);

    // Assert
    assert_eq!(
        w.links_of(&format!(
            "plugin_ref = {a} AND origin = 'user' AND enrich_plugin_ref IS NULL"
        )),
        1
    );
    assert_eq!(w.links_of(&format!("plugin_ref = {e}")), 0);
    let req = w.t.request(E, "d1:tv:1399:ko-KR").expect("E 의 요청");
    assert_eq!(req.state, ReqState::Queued);
    let params = reqspec::parse(&req.params).unwrap();
    assert!(params.is_user());
    assert_eq!(params.n.unwrap().g.as_deref(), Some(A));
    assert_eq!(
        w.t.count(&format!(
            "SELECT COUNT(*) FROM tmdb_requests WHERE plugin_ref = {a}"
        )),
        0
    );
    // 워커가 E 의 키로 받아 화면에 보인다
    w.t.core.tick();
    let meta = &w.t.service.node_meta(A, A_PROVIDER, E, &[node]).unwrap()[0];
    assert_eq!(
        (meta.origin, meta.title.as_deref()),
        (Some("user"), Some("왕좌의 게임"))
    );
    // 없는 노드 소유자·1단 아님은 거부한다 (실패 경로)
    assert!(w.t.service.set_link(A, "nope", E, node, None).is_err());
    assert!(
        w.t.service
            .set_link("com.example.nobody", A_PROVIDER, E, node, None)
            .is_err()
    );
}

#[test]
fn t_tmdb_split_status_01_link_counts_are_the_sum_over_the_meta_owners_target_trees() {
    // Arrange: A 의 provider tree 에 linked 2·review 1, 다른 provider 에 linked 1 (대상 밖)
    let w = world();
    for k in ["k1", "k2", "k3", "k4"] {
        w.grouped_node(k);
    }
    w.enrich_link("k1", LinkState::Linked, Some(TV));
    w.enrich_link("k2", LinkState::Linked, Some((MediaType::Movie, 603)));
    w.enrich_link("k3", LinkState::Review, Some((MediaType::Tv, 5)));
    let other_vr = w.s.provider("other");
    w.s.node_in(other_vr, &["o1"]);
    let (e, now, pr) = (w.e_ref(), w.now(), w.s.pr);
    w.s.pool
        .write(Priority::High, move |c| {
            mam_db::tmdb::links::link_upsert_enrichment(
                c,
                e,
                pr,
                other_vr,
                "o1",
                LinkState::Linked,
                Some(TV),
                now,
            )?;
            Ok(())
        })
        .unwrap();

    // Act
    let tree_only = w.t.service.status(E, StatusEnv::default()).unwrap().counts;
    w.t.targets.set(
        E,
        vec![
            TargetTree::provider(A, A_PROVIDER),
            TargetTree::provider(A, "other"),
        ],
    );
    let both = w.t.service.status(E, StatusEnv::default()).unwrap().counts;
    w.t.targets.set(E, vec![TargetTree::plugin(A)]);
    let whole_plugin = w.t.service.status(E, StatusEnv::default()).unwrap().counts;
    w.t.targets
        .set(E, vec![TargetTree::plugin("com.example.nobody")]);
    let unknown = w.t.service.status(E, StatusEnv::default()).unwrap().counts;

    // Assert: 대상 트리에 속한 연결만, 합계는 트리 수만큼 더해진다
    assert_eq!(
        (tree_only.linked, tree_only.review, tree_only.unlinked),
        (2, 1, 0)
    );
    assert_eq!((both.linked, both.review), (3, 1));
    assert_eq!((whole_plugin.linked, whole_plugin.review), (3, 1));
    assert_eq!((unknown.linked, unknown.review), (0, 0));
    // 대상 목록이 비면 0
    w.t.targets.set(E, vec![]);
    assert_eq!(
        w.t.service
            .status(E, StatusEnv::default())
            .unwrap()
            .counts
            .linked,
        0
    );
}

#[test]
fn t_tmdb_split_ref_01_node_ref_g_is_optional_and_old_rows_still_parse() {
    // Arrange: g 가 없는 예전 행
    let old = r#"{"l":"ko-KR","t":"tv","i":1399,"n":{"p":"tree","k":"show"}}"#;

    // Act
    let parsed = reqspec::parse(old).unwrap();
    let same = NodeRef::of_owner("tree", "show", "p.one", "p.one");
    let split = NodeRef::of_owner("tree", "show", "p.one", "p.two");

    // Assert: 없으면 요청 소유자가 노드 소유자, 같은 플러그인이면 기록하지 않고 직렬화에도 g 가 없다
    assert_eq!(parsed.n.unwrap().g, None);
    assert_eq!(same.g, None);
    assert_eq!(split.g.as_deref(), Some("p.one"));
    assert!(!serde_json::to_string(&same).unwrap().contains("\"g\""));
    assert_eq!(split.owner_or("p.two"), "p.one");
    assert_eq!(same.owner_or("p.one"), "p.one");
}
