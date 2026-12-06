//! 전송 범위(그룹 표시) 판정 시험 (T-tmdb-scope-01~11) — 실제 SQLite·실제 `DbGroupScope`, 스텁 HTTP. **게이트 ON** 상태에서 확인한다.
//!
//! 분류: Business rule(그룹 밖·숨김·빈 그룹·배치 없음·이동·present 아님·minMembers → 호출 0) / Happy(그룹 안 → 호출 1, 노드 기원,
//! 두 그룹 공유 폴더) / Concurrency·Time(`scope_changed` 즉시 승격, queued 뒤 그룹 제거 → 재판정) / Performance(EQP 10)

use std::sync::Arc;

use mam_core::plugin_struct::{StructParams, StructScope, StructService};
use mam_core::tmdb::reqspec::{self, NodeRef};
use mam_core::tmdb::scope::{GROUP_RANGES_ALL_SQL, NODE_MEMBER_PROBE_SQL, WAKE_SCOPE_SQL};
use mam_core::tmdb::worker::{FetchOutcome, WorkerTuning};
use mam_core::tmdb::{DbGroupScope, StructParamsSource};
use mam_db::Priority;
use mam_db::tmdb::requests::{DeferReason, ReqState};
use rusqlite::Connection;

use crate::common::env::AtomicClock;
use crate::struct_env::{PLUGIN, PROVIDER, SEnv};
use crate::tmdb_support::{KEY, TmdbEnv, body, ok};

struct FixedParams(StructParams);

impl StructParamsSource for FixedParams {
    fn providers(&self, plugin_id: &str) -> Vec<(String, StructParams)> {
        if plugin_id == PLUGIN {
            vec![(PROVIDER.to_owned(), self.0.clone())]
        } else {
            vec![]
        }
    }
}

struct W {
    s: SEnv,
    t: TmdbEnv,
    census: Arc<StructService>,
}

const KEY_X: &str = "s1:multi:ko-KR:x";

impl W {
    fn new() -> Self {
        Self::with_min_members(1)
    }

    fn with_min_members(min_members: u32) -> Self {
        let s = SEnv::new();
        let clock = Arc::new(AtomicClock::new());
        let census = Arc::new(StructService::new(Arc::clone(&s.pool), clock.clone()));
        let params = StructParams {
            asset_kinds: vec![],
            min_members,
            min_confidence: 0.6,
            exclude_by: vec![],
        };
        let probe = Arc::new(DbGroupScope::new(
            Arc::clone(&s.pool),
            Arc::new(FixedParams(params)),
            Some(Arc::clone(&census)),
        ));
        let t = TmdbEnv::on(
            Arc::clone(&s.pool),
            s.dir.path(),
            clock,
            probe,
            WorkerTuning::default(),
            None,
        );
        t.install(PLUGIN);
        t.keys.set(PLUGIN, Some(KEY));
        t.grants.lock().unwrap().insert(PLUGIN.to_owned());
        t.service.set_consent(PLUGIN, true).unwrap();
        t.http.set(
            "/3/search/multi",
            None,
            ok(body::multi(vec![body::tv(1399, "x", "2011-04-17")])),
        );
        t.http.set(
            "/3/tv/1399",
            None,
            ok(body::detail_tv(1399, "x", "o", None)),
        );
        Self { s, t, census }
    }

    /// 자산 `a` 의 검색 미스를 기록·flush 하고 정착 시간을 보낸다
    fn miss(&self, a: i64) {
        self.t.miss_search(PLUGIN, "x", "ko-KR", a);
        self.t.core.flush();
        self.t.advance(21_000);
    }

    /// 그룹 안·구성 소속·표시 조건 모두 충족하는 자산 `(asset, folder, group, node)`
    fn eligible_world(&self) -> (i64, i64, i64, i64) {
        let folder = self.s.folder("A", false, true);
        let group = self.s.grp("g", &[folder]);
        let node = self.s.node(&["k1"]);
        let a = self.s.asset_of("A/x.mkv", "video");
        self.s.member(a, Some(node), "", 1.0);
        (a, folder, group, node)
    }

    fn calls(&self) -> usize {
        self.t.http.count()
    }

    fn row(&self) -> Option<mam_db::tmdb::requests::RequestRow> {
        self.t.request(PLUGIN, KEY_X)
    }

    /// 워커를 여러 번 돌려도 호출이 0 이고 요청이 scope 로 미뤄졌다
    fn assert_blocked(&self, what: &str) {
        for _ in 0..3 {
            self.t.core.tick();
            self.t.advance(1_000);
        }
        assert_eq!(self.calls(), 0, "{what}: 호출 0");
        let row = self.row().unwrap_or_else(|| panic!("{what}: 요청 행 없음"));
        assert_eq!(
            (row.state, row.reason),
            (ReqState::Deferred, Some(DeferReason::Scope)),
            "{what}"
        );
    }
}

#[test]
fn t_tmdb_scope_01_asset_outside_every_group_is_never_sent_however_often_the_worker_runs() {
    // Arrange: 구성·표시 조건은 모두 충족하지만 그룹에 없는 폴더
    let w = W::new();
    let _a_folder_without_group = w.s.folder("A", false, true);
    let _other_group = w.s.grp("other", &[w.s.folder("B", false, true)]);
    let node = w.s.node(&["k1"]);
    let a = w.s.asset_of("A/x.mkv", "video");
    w.s.member(a, Some(node), "", 1.0);
    w.miss(a);

    // Act / Assert
    w.assert_blocked("그룹 밖");
    // 10분 재판정이 돌아도 마찬가지
    for _ in 0..3 {
        w.t.advance(601_000);
        w.t.core.tick();
    }
    assert_eq!(w.calls(), 0);
}

#[test]
fn t_tmdb_scope_02_asset_inside_a_group_is_sent_once() {
    // Arrange
    let w = W::new();
    let (a, ..) = w.eligible_world();
    w.miss(a);

    // Act
    w.t.core.tick();
    w.t.core.tick();

    // Assert
    assert_eq!(w.calls(), 1);
    assert_eq!(w.t.count("SELECT COUNT(*) FROM tmdb_cache"), 1);
    assert!(w.row().is_none());
}

#[test]
fn t_tmdb_scope_03_hidden_empty_absent_or_removing_groups_send_nothing() {
    // (a) 숨김 폴더만 그룹에 있다
    let w = W::new();
    let (a, folder, ..) = w.eligible_world();
    w.s.set_hidden(folder, true);
    w.miss(a);
    w.assert_blocked("숨김 폴더");

    // (b) 폴더 없는 빈 그룹
    let w = W::new();
    let _a_folder_without_group = w.s.folder("A", false, true);
    w.s.grp("empty", &[]);
    let node = w.s.node(&["k1"]);
    let a = w.s.asset_of("A/x.mkv", "video");
    w.s.member(a, Some(node), "", 1.0);
    w.miss(a);
    w.assert_blocked("빈 그룹");

    // (c) 그룹 0개
    let w = W::new();
    let _a_folder_without_group = w.s.folder("A", false, true);
    let node = w.s.node(&["k1"]);
    let a = w.s.asset_of("A/x.mkv", "video");
    w.s.member(a, Some(node), "", 1.0);
    w.miss(a);
    w.assert_blocked("그룹 0개");

    // (d) 제거 중(enabled = 0) 폴더
    let w = W::new();
    let (a, folder, ..) = w.eligible_world();
    w.s.exec(&format!(
        "UPDATE managed_folders SET enabled = 0 WHERE folder_id = {folder}"
    ));
    w.miss(a);
    w.assert_blocked("제거 중 폴더");
}

#[test]
fn t_tmdb_scope_04_unplaced_review_moved_or_missing_assets_send_nothing() {
    type Break = Box<dyn Fn(&W, i64, i64)>;
    let cases: Vec<(&str, Break)> = vec![
        (
            "eff NULL(분류되지 않음)",
            Box::new(|w: &W, a, _| w.s.member(a, None, "", 1.0)),
        ),
        (
            "eff -1(확인 필요, 신뢰도 미만)",
            Box::new(|w: &W, a, node| w.s.member(a, Some(node), "", 0.3)),
        ),
        (
            "사용자 개별 이동",
            Box::new(|w: &W, a, _| {
                let other = w.s.node(&["k2"]);
                w.s.override_in(w.s.vr, a, Some(other));
            }),
        ),
        (
            "presence 가 present 아님",
            Box::new(|w: &W, a, _| {
                w.s.exec(&format!(
                    "UPDATE file_locations SET presence = 'missing' WHERE asset_id = {a}"
                ));
            }),
        ),
        (
            "소속 행 없음(분류 전)",
            Box::new(|w: &W, a, _| {
                w.s.exec(&format!(
                    "DELETE FROM plugin_struct_members WHERE asset_id = {a}"
                ));
            }),
        ),
    ];
    for (name, brk) in cases {
        // Arrange: 적격 상태에서 한 가지를 깨뜨린다
        let w = W::new();
        let (a, _, _, node) = w.eligible_world();
        brk(&w, a, node);
        w.miss(a);

        // Act / Assert
        w.assert_blocked(name);
    }
}

#[test]
fn t_tmdb_scope_05_scope_changed_makes_deferred_requests_run_immediately_instead_of_after_ten_minutes()
 {
    // Arrange: 그룹이 없어 scope 보류 (재판정 10분 뒤)
    let w = W::new();
    let folder = w.s.folder("A", false, true);
    let node = w.s.node(&["k1"]);
    let a = w.s.asset_of("A/x.mkv", "video");
    w.s.member(a, Some(node), "", 1.0);
    w.miss(a);
    w.assert_blocked("그룹 없음");

    // Act 1: 그룹을 만들어도 알림이 없으면 10분 전에는 재판정하지 않는다
    w.s.grp("g", &[folder]);
    w.t.core.tick();
    assert_eq!(w.calls(), 0, "알림 전에는 재판정 안 함");

    // Act 2: 알림 → 즉시 queued → 같은 틱에서 조회
    let woken = w.t.service.scope_changed().unwrap();
    w.t.core.tick();

    // Assert
    assert_eq!(woken, 1);
    assert_eq!(w.calls(), 1);
    assert!(w.row().is_none());
}

#[test]
fn t_tmdb_scope_06_a_group_removed_after_queueing_is_rechecked_before_the_call() {
    // Arrange: queued 까지 올린다
    let w = W::new();
    let (a, _, group, _) = w.eligible_world();
    w.miss(a);
    let promoted = w.t.core.promote();
    assert_eq!(promoted.queued, 1);
    assert_eq!(w.row().unwrap().state, ReqState::Queued);

    // Act: 그룹 제거 → 조회 직전 재판정
    w.s.groups.delete(group).unwrap();
    let out = w.t.core.fetch_one();

    // Assert: 호출 0, 다시 scope 로
    assert_eq!(out, FetchOutcome::Handled { http: false });
    assert_eq!(w.calls(), 0);
    let row = w.row().unwrap();
    assert_eq!(
        (row.state, row.reason),
        (ReqState::Deferred, Some(DeferReason::Scope))
    );
}

#[test]
fn t_tmdb_scope_07_node_origin_requests_check_the_nodes_members_including_child_nodes() {
    // Arrange: 1단 노드 k1 의 자산은 2단 노드(k1/s1)에 있다 — 그룹 안
    let w = W::new();
    let folder = w.s.folder("A", false, true);
    w.s.grp("g", &[folder]);
    let child = w.s.node(&["k1", "s1"]);
    let a = w.s.asset_of("A/x.mkv", "video");
    w.s.member(a, Some(child), "", 1.0);
    // 그룹 밖 폴더의 노드 k2
    let out_node = w.s.node(&["k2"]);
    let b = w.s.asset_of("B/y.mkv", "video");
    w.s.member(b, Some(out_node), "", 1.0);
    let now = mam_db::Clock::now_ms(&*w.t.clock);
    let pr = w.s.pr;
    let add = |key: &str| {
        let node = NodeRef {
            p: PROVIDER.into(),
            k: key.into(),
        };
        let spec = reqspec::detail(
            mam_db::tmdb::MediaType::Tv,
            if key == "k1" { 1399 } else { 7 },
            "ko-KR",
            Some(&node),
            false,
        )
        .unwrap();
        w.s.pool
            .write(Priority::High, move |c| {
                Ok(spec.insert(c, pr, ReqState::Deferred, now, now)?)
            })
            .unwrap();
    };
    add("k1");
    add("k2");
    w.t.http
        .set("/3/tv/7", None, ok(body::detail_tv(7, "y", "o", None)));

    // Act
    w.t.core.tick();

    // Assert: 그룹 안 노드의 상세만 조회, 밖의 노드는 scope
    assert_eq!(w.t.http.count_path("/3/tv/1399"), 1);
    assert_eq!(w.t.http.count_path("/3/tv/7"), 0);
    let blocked = w.t.request(PLUGIN, "d1:tv:7:ko-KR").unwrap();
    assert_eq!(
        (blocked.state, blocked.reason),
        (ReqState::Deferred, Some(DeferReason::Scope))
    );
    assert!(w.t.request(PLUGIN, "d1:tv:1399:ko-KR").is_none());
}

#[test]
fn t_tmdb_scope_08_min_members_above_one_needs_an_existing_group_census_and_never_computes_one() {
    // Arrange: minMembers 2, 그룹 집계 캐시 없음
    let w = W::with_min_members(2);
    let (a, _, group, node) = w.eligible_world();
    w.miss(a);

    // Act / Assert: 집계 캐시가 없으면 scope 보류, 워커가 집계를 만들지 않는다
    w.assert_blocked("집계 캐시 없음");
    let params = StructParams {
        asset_kinds: vec![],
        min_members: 2,
        min_confidence: 0.6,
        exclude_by: vec![],
    };
    assert_eq!(
        w.census
            .peek_group_visible(w.s.pr, w.s.vr, &params, node)
            .unwrap(),
        None,
        "워커가 집계(census)를 호출했다면 캐시가 생겼을 것"
    );

    // Act: 노드에 서로 다른 정렬 키의 소속 2건 → 집계가 계산돼 표시 노드가 된다 (집계는 UI 경로가 만든 것)
    let b = w.s.asset_of("A/y.mkv", "video");
    w.s.member(b, Some(node), "b", 1.0);
    w.s.member(a, Some(node), "a", 1.0);
    let census = w
        .census
        .census_in(StructScope::Group(group), PLUGIN, PROVIDER, &params)
        .unwrap();
    assert!(census.is_visible(node));
    w.t.advance(601_000);
    w.t.core.tick();

    // Assert: 캐시가 있고 노드가 보이면 적격 → 호출 1
    assert_eq!(w.calls(), 1);
}

#[test]
fn t_tmdb_scope_08b_a_cached_census_that_hides_the_node_keeps_it_blocked() {
    // Arrange: minMembers 2 인데 노드 소속은 정렬 키 1종류뿐 → 작은 노드(숨김)
    let w = W::with_min_members(2);
    let (a, _, group, node) = w.eligible_world();
    let params = StructParams {
        asset_kinds: vec![],
        min_members: 2,
        min_confidence: 0.6,
        exclude_by: vec![],
    };
    let census = w
        .census
        .census_in(StructScope::Group(group), PLUGIN, PROVIDER, &params)
        .unwrap();
    assert!(!census.is_visible(node));
    w.miss(a);

    // Act / Assert
    w.assert_blocked("작은 노드");
    assert_eq!(
        w.census
            .peek_group_visible(w.s.pr, w.s.vr, &params, node)
            .unwrap(),
        Some(false)
    );
}

#[test]
fn t_tmdb_scope_09_two_groups_sharing_a_folder_still_make_one_request_and_one_call() {
    // Arrange
    let w = W::new();
    let folder = w.s.folder("A", false, true);
    w.s.grp("g1", &[folder]);
    w.s.grp("g2", &[folder]);
    let node = w.s.node(&["k1"]);
    let a = w.s.asset_of("A/x.mkv", "video");
    w.s.member(a, Some(node), "", 1.0);
    w.miss(a);

    // Act
    w.t.core.tick();

    // Assert
    assert_eq!(w.calls(), 1);
    assert_eq!(w.t.count("SELECT COUNT(*) FROM tmdb_cache"), 1);
}

#[test]
fn t_tmdb_scope_10_probe_queries_use_the_expected_indexes() {
    // Arrange: 폴더·그룹·자산을 심은 DB
    let w = W::new();
    w.eligible_world();
    let plan = |c: &Connection, sql: &str, binds: usize| -> Vec<String> {
        let mut stmt = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        stmt.query_map(
            rusqlite::params_from_iter(std::iter::repeat_n(1i64, binds)),
            |r| r.get::<_, String>(3),
        )
        .unwrap()
        .map(Result::unwrap)
        .collect()
    };
    let has = |lines: &[String], n: &str| lines.iter().any(|l| l.contains(n));

    w.s.pool
        .read(|c| {
            // 범위 질의 — 연결 행 SCAN + 폴더 PK SEARCH
            let ranges = plan(c, GROUP_RANGES_ALL_SQL, 0);
            assert!(
                has(&ranges, "SCAN gf") || has(&ranges, "SCAN library_group_folders"),
                "{ranges:#?}"
            );
            assert!(
                has(&ranges, "SEARCH f USING INTEGER PRIMARY KEY"),
                "{ranges:#?}"
            );

            // 점 조회 — 소속 PK → 자산 PK → 활성 위치 인덱스, m/l/a 전체 SCAN 없음
            let point = plan(
                c,
                mam_core::plugin_struct::placement::ASSET_PLACEMENT_SQL,
                6,
            );
            for needle in [
                "SEARCH m USING PRIMARY KEY",
                "SEARCH a USING INTEGER PRIMARY KEY",
                "SEARCH l USING INDEX uq_file_locations_active_asset",
            ] {
                assert!(has(&point, needle), "missing {needle}:\n{point:#?}");
            }
            for alias in ["m", "l", "a"] {
                assert!(
                    !point.iter().any(|l| l == &format!("SCAN {alias}")
                        || l.starts_with(&format!("SCAN {alias} "))),
                    "SCAN {alias}:\n{point:#?}"
                );
            }

            // 노드 탐침
            let probe = plan(c, NODE_MEMBER_PROBE_SQL, 2);
            assert!(has(&probe, "idx_pstruct_members_node"), "{probe:#?}");
            assert!(has(&probe, "idx_pstruct_nodes_parent"), "{probe:#?}");
            assert!(
                !probe
                    .iter()
                    .any(|l| l.starts_with("SCAN m") || l.starts_with("SCAN c")),
                "{probe:#?}"
            );

            // 깨움 질의 — 요청 인덱스
            let wake = plan(c, WAKE_SCOPE_SQL, 1);
            assert!(has(&wake, "idx_tmdb_requests_due"), "{wake:#?}");
            assert!(
                !wake.iter().any(|l| l.starts_with("SCAN tmdb_requests")),
                "{wake:#?}"
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn t_tmdb_scope_11_range_boundaries_exclude_siblings_with_the_same_prefix_and_nested_folders_merge()
{
    // Arrange: 그룹 폴더 "A" 와 그 안의 "A/sub" (겹침 — 합집합으로 병합), 접두만 같은 형제 "AB"
    let w = W::new();
    let a_folder = w.s.folder("A", false, true);
    let sub_folder = w.s.folder("A/sub", false, true);
    w.s.grp("g", &[a_folder, sub_folder]);
    let node = w.s.node(&["k1"]);
    let inside = w.s.asset_of("A/sub/deep/x.mkv", "video");
    let sibling = w.s.asset_of("AB/x.mkv", "video");
    let root_file = w.s.asset_of("A/x.mkv", "video");
    for a in [inside, sibling, root_file] {
        w.s.member(a, Some(node), "", 1.0);
    }
    let probe = DbGroupScope::new(
        Arc::clone(&w.s.pool),
        Arc::new(FixedParams(StructParams {
            asset_kinds: vec![],
            min_members: 1,
            min_confidence: 0.6,
            exclude_by: vec![],
        })),
        None,
    );
    use mam_core::tmdb::GroupScopeProbe;

    // Act / Assert
    assert!(probe.asset_eligible(PLUGIN, inside));
    assert!(probe.asset_eligible(PLUGIN, root_file));
    assert!(
        !probe.asset_eligible(PLUGIN, sibling),
        "'AB' 는 'A' 의 하위가 아니다"
    );
    // 패스 안에서는 범위를 한 번 읽어 재사용하고, 알 수 없는 플러그인은 거부
    probe.begin_pass();
    assert!(probe.asset_eligible(PLUGIN, inside));
    probe.end_pass();
    assert!(!probe.asset_eligible("com.example.unknown", inside));
    assert!(!probe.node_eligible(PLUGIN, "no-such-provider", "k1"));
}
