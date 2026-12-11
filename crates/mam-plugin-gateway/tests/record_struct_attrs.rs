//! 구성 결과 `attrs` 기록 (T-pattrs-01 ~ 07, T-pnode-change-04) — 실제 SQLite(V39), `meta.tmdb` 허용/미허용 둘 다. TMDB 호출은 없다.
//!
//! 분류: Business rule (권한과 무관한 저장 · 생략/null/객체 의미 · 연결 우선순위) / Validation (shape 없음·위치·키·범위·같은 위치 attrs+ref —
//! 모두 DB 접근 전 거부, 아무것도 쓰지 않는다) / Boundary (범위 끝값) / External (TMDB 호출 0).

use crate::record_struct_ref::{OPTS as NO_SHAPE, R, out, tmdb, tv};
use mam_db::Priority;
use mam_db::plugin_struct::nodes::NodeChange;
use mam_db::tmdb::MediaType;
use mam_db::tmdb::links::{LinkState, link_set_user, link_upsert_enrichment};
use mam_plugin_gateway::{RecordError, StructOpts};
use serde_json::{Value, json};
use std::sync::atomic::Ordering;

const SEP: char = '\u{1f}';
/// `shape` 선언 구성 provider (경로 길이는 위치 위반 시험을 위해 3 까지 허용)
const SHAPED: StructOpts = StructOpts {
    max_depth: 3,
    shape: Some("series"),
};

/// 키 = 제목인 단계 + `attrs` (`None` = 키 없음, `Some(Value::Null)` = `attrs: null`)
fn astep(key: &str, attrs: Option<Value>) -> Value {
    let mut s = json!({"key": key, "title": key});
    if let Some(a) = attrs {
        s["attrs"] = a;
    }
    s
}

fn season(n: i64) -> Value {
    json!({"season": n})
}

fn seasons(r: &R) -> Vec<(String, i64)> {
    r.m.fx.read(|c| {
        let mut st = c
            .prepare("SELECT key_path, season FROM tmdb_season_refs ORDER BY key_path")
            .unwrap();
        st.query_map([], |x| Ok((x.get(0)?, x.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    })
}

fn episodes(r: &R, asset: i64) -> Option<(i64, Option<i64>)> {
    r.m.fx.read(|c| {
        c.query_row(
            "SELECT season, episode FROM tmdb_episode_refs WHERE asset_id = ?1",
            [asset],
            |x| Ok((x.get(0)?, x.get(1)?)),
        )
        .ok()
    })
}

/// `(plugin_ref, provider_ref)` — 첫 기록 뒤에 만들어진 레지스트리 행
fn owner(r: &R) -> (i64, i64) {
    (
        r.m.fx
            .count("SELECT plugin_ref FROM plugin_providers LIMIT 1"),
        r.m.fx
            .count("SELECT provider_ref FROM plugin_providers LIMIT 1"),
    )
}

fn rec(r: &R, a: i64, o: Value) -> Result<(), RecordError> {
    r.record_with(a, o, SHAPED).map(|_| ())
}

#[test]
fn t_pattrs_01_attrs_are_stored_with_the_meta_grant_off_and_with_it_on_and_never_call_tmdb() {
    for allow_meta in [false, true] {
        // Arrange
        let r = R::new(allow_meta);
        let a = r.asset("Shows/Show/E01.mkv");
        let o = json!({
            "path": [astep("show", None), astep("s01", Some(season(1)))],
            "attrs": {"season": 1, "episode": 3},
        });

        // Act
        let res = r.record_with(a, o, SHAPED);

        // Assert: 권한과 무관하게 시즌·회차 번호가 저장된다. 연결·요청·TMDB 호출은 0
        assert!(res.is_ok(), "allow_meta={allow_meta}: {res:?}");
        assert_eq!(
            seasons(&r),
            vec![(format!("show{SEP}s01"), 1)],
            "allow_meta={allow_meta}"
        );
        assert_eq!(
            episodes(&r, a),
            Some((1, Some(3))),
            "allow_meta={allow_meta}"
        );
        assert_eq!(
            r.n("tmdb_links") + r.n("tmdb_requests"),
            0,
            "allow_meta={allow_meta}"
        );
        assert_eq!(r.n("plugin_struct_members"), 1);
        assert_eq!(r.m.http.0.load(Ordering::SeqCst), 0);
    }
}

#[test]
fn t_pattrs_02_attrs_without_a_declared_shape_are_output_invalid_and_nothing_is_written() {
    for allow_meta in [false, true] {
        // Arrange
        let r = R::new(allow_meta);
        let a = r.asset("Shows/Show/E01.mkv");
        let cases = [
            (
                "path[1] object",
                out(vec![astep("show", None), astep("s01", Some(season(1)))]),
            ),
            (
                "path[1] null",
                out(vec![astep("show", None), astep("s01", Some(Value::Null))]),
            ),
            (
                "top object",
                json!({"path": [astep("show", None)], "attrs": {"season": 1}}),
            ),
            (
                "top null",
                json!({"path": [astep("show", None)], "attrs": null}),
            ),
        ];

        for (name, o) in cases {
            // Act: shape 를 선언하지 않은 provider
            let res = r.record(a, o);

            // Assert
            assert_eq!(
                res,
                Err(RecordError::OutputInvalid("attrs requires a shape")),
                "{name} allow_meta={allow_meta}"
            );
            r.assert_nothing_written(a, name);
        }

        // 대조군: 같은 출력이 shape 를 선언한 provider 에서는 통과한다
        let ok = out(vec![astep("show", None), astep("s01", Some(season(1)))]);
        assert!(rec(&r, a, ok).is_ok());
        // 대조군: attrs 키가 없는 출력은 shape 가 없어도 통과한다
        assert!(r.record(a, out(vec![astep("show", None)])).is_ok());
    }
}

#[test]
fn t_pattrs_03_unknown_keys_bad_values_and_wrong_positions_are_rejected_before_any_write() {
    // Arrange
    let r = R::new(false);
    let a = r.asset("Shows/Show/E01.mkv");
    let top = |attrs: Value| json!({"path": [astep("show", None)], "attrs": attrs});
    let node = |attrs: Value| out(vec![astep("show", None), astep("s01", Some(attrs))]);
    let cases: Vec<(&str, Value)> = vec![
        ("node: unknown key", node(json!({"season": 1, "x": 1}))),
        (
            "node: episode key not allowed at depth 2",
            node(json!({"season": 1, "episode": 1})),
        ),
        ("node: no season", node(json!({}))),
        ("node: season -1", node(season(-1))),
        ("node: season 1001", node(season(1001))),
        ("node: season float", node(json!({"season": 1.5}))),
        ("node: season float 1.0", node(json!({"season": 1.0}))),
        ("node: season string", node(json!({"season": "1"}))),
        ("node: scalar", node(json!(5))),
        ("node: array", node(json!([1]))),
        ("top: unknown key", top(json!({"season": 1, "type": "tv"}))),
        ("top: no season", top(json!({"episode": 1}))),
        ("top: season 1001", top(season(1001))),
        ("top: episode -1", top(json!({"season": 1, "episode": -1}))),
        (
            "top: episode 10001",
            top(json!({"season": 1, "episode": 10001})),
        ),
        (
            "top: episode string",
            top(json!({"season": 1, "episode": "2"})),
        ),
        ("top: scalar", top(json!("x"))),
        // 위치: path[0] 과 path[2..] 에는 attrs 가 올 수 없다 (null 포함)
        ("path[0] object", out(vec![astep("show", Some(season(1)))])),
        ("path[0] null", out(vec![astep("show", Some(Value::Null))])),
        (
            "path[2] object",
            out(vec![
                astep("show", None),
                astep("s01", None),
                astep("e01", Some(season(1))),
            ]),
        ),
        (
            "path[2] null",
            out(vec![
                astep("show", None),
                astep("s01", None),
                astep("e01", Some(Value::Null)),
            ]),
        ),
    ];

    for (name, o) in cases {
        // Act
        let res = r.record_with(a, o, SHAPED);

        // Assert
        assert!(
            matches!(res, Err(RecordError::OutputInvalid(_))),
            "{name}: {res:?}"
        );
        r.assert_nothing_written(a, name);
    }

    // Assert: 범위 끝값은 통과 — season 0·1000, episode 0·10000
    for (s, e) in [(0, 0), (1000, 10_000)] {
        let o = json!({"path": [astep("show", None), astep("s", Some(season(s)))], "attrs": {"season": s, "episode": e}});
        rec(&r, a, o).unwrap_or_else(|err| panic!("({s},{e}): {err}"));
        assert_eq!(episodes(&r, a), Some((s, Some(e))));
    }
}

#[test]
fn t_pattrs_04_attrs_and_ref_at_the_same_position_are_output_invalid_but_different_positions_mix() {
    // Arrange: 레거시 ref 가 허용되는 상태(grant ON)여도 모호한 조합은 거부한다
    let r = R::new(true);
    let a = r.asset("Shows/Show/E01.mkv");
    let both_node = |attrs: Value, rf: Value| {
        out(vec![
            json!({"key": "show", "title": "show"}),
            json!({"key": "s01", "title": "s01", "attrs": attrs, "ref": rf}),
        ])
    };
    let both_top =
        |attrs: Value, rf: Value| json!({"path": [astep("show", None)], "attrs": attrs, "ref": rf});
    let cases = [
        (
            "path[1] object+object",
            both_node(season(1), tmdb(json!({"season": 1}))),
        ),
        ("path[1] null+null", both_node(Value::Null, Value::Null)),
        ("path[1] object+null", both_node(season(1), Value::Null)),
        (
            "top object+object",
            both_top(season(1), tmdb(json!({"season": 1}))),
        ),
        ("top null+null", both_top(Value::Null, Value::Null)),
    ];
    for (name, o) in cases {
        // Act
        let res = r.record_with(a, o, SHAPED);

        // Assert
        assert_eq!(
            res.map(|_| ()),
            Err(RecordError::OutputInvalid(
                "attrs and ref at the same position"
            )),
            "{name}"
        );
        r.assert_nothing_written(a, name);
    }

    // Act: 서로 다른 위치는 섞어 쓸 수 있다 — path[0] 레거시 ref + path[1] attrs + 최상위 attrs
    let mixed = json!({
        "path": [
            {"key": "show", "title": "show", "ref": tv(5)},
            astep("s02", Some(season(2))),
        ],
        "attrs": {"season": 2, "episode": 4},
    });
    rec(&r, a, mixed).unwrap();

    // Assert: 연결은 레거시 경로, 번호는 attrs 경로
    assert_eq!(r.link("show").map(|l| l.3), Some(Some(5)));
    assert_eq!(seasons(&r), vec![(format!("show{SEP}s02"), 2)]);
    assert_eq!(episodes(&r, a), Some((2, Some(4))));
}

#[test]
fn t_pattrs_05_omitted_keeps_the_node_season_and_deletes_the_member_row_null_clears() {
    // Arrange: shape 선언 provider, grant OFF
    let r = R::new(false);
    let a = r.asset("Shows/Show/E01.mkv");
    let k2 = format!("show{SEP}s01");
    let full = |s_attrs: Option<Value>, top: Option<Value>| {
        let mut o = out(vec![astep("show", None), astep("s01", s_attrs)]);
        if let Some(t) = top {
            o["attrs"] = t;
        }
        o
    };

    // Act + Assert: 값 → 시즌 번호·회차 행 생김
    rec(
        &r,
        a,
        full(Some(season(1)), Some(json!({"season": 1, "episode": 2}))),
    )
    .unwrap();
    assert_eq!(seasons(&r), vec![(k2.clone(), 1)]);
    assert_eq!(episodes(&r, a), Some((1, Some(2))));

    // 생략 → 노드 시즌 번호는 유지(같은 노드를 여러 자산이 공유), 회차 행은 삭제
    rec(&r, a, full(None, None)).unwrap();
    assert_eq!(
        seasons(&r),
        vec![(k2.clone(), 1)],
        "omitted keeps the node season"
    );
    assert_eq!(
        episodes(&r, a),
        None,
        "omitted top attrs delete this asset's member row"
    );

    // 다시 값, 그 뒤 path[1] null → 시즌 번호 삭제, 회차는 새 값
    rec(&r, a, full(Some(season(1)), Some(json!({"season": 1})))).unwrap();
    assert_eq!(episodes(&r, a), Some((1, None)));
    rec(
        &r,
        a,
        full(Some(Value::Null), Some(json!({"season": 1, "episode": 3}))),
    )
    .unwrap();
    assert_eq!(seasons(&r), vec![], "null clears the node season");
    assert_eq!(episodes(&r, a), Some((1, Some(3))));

    // 최상위 null → 회차 행 삭제
    rec(&r, a, full(None, Some(Value::Null))).unwrap();
    assert_eq!(episodes(&r, a), None);

    // 구성 밖(null 결과) → 회차 행 삭제 (shape 선언 provider 는 권한과 무관하게 정리한다)
    rec(
        &r,
        a,
        full(Some(season(2)), Some(json!({"season": 2, "episode": 9}))),
    )
    .unwrap();
    assert_eq!(episodes(&r, a), Some((2, Some(9))));
    rec(&r, a, Value::Null).unwrap();
    assert_eq!(episodes(&r, a), None);
    assert_eq!(
        seasons(&r),
        vec![(k2, 2)],
        "a null result leaves the shared node season alone"
    );
}

#[test]
fn t_pattrs_06_legacy_ref_is_accepted_with_the_grant_on_and_rejected_off_while_attrs_always_pass() {
    // Arrange
    let on = R::new(true);
    let off = R::new(false);
    let (a_on, a_off) = (
        on.asset("Shows/Show/E01.mkv"),
        off.asset("Shows/Show/E01.mkv"),
    );
    let legacy = || out(vec![json!({"key": "show", "title": "show", "ref": tv(7)})]);

    // Act + Assert: shape 선언 여부와 무관하게 ref 는 grant 에 달렸다
    for opts in [NO_SHAPE, SHAPED] {
        assert!(on.record_with(a_on, legacy(), opts).is_ok());
        assert_eq!(
            on.link("show").map(|l| l.3),
            Some(Some(7)),
            "grant ON 은 연결을 쓴다"
        );
        assert_eq!(
            off.record_with(a_off, legacy(), opts).map(|_| ()),
            Err(RecordError::OutputInvalid("ref requires meta.tmdb")),
            "grant OFF 는 ref 를 거부한다"
        );
        off.assert_nothing_written(a_off, "ref rejected");
    }

    // Assert: grant OFF 에서도 attrs 만 있는 출력은 통과한다 (ref 와 대비)
    let attrs_only = out(vec![astep("show", None), astep("s01", Some(season(1)))]);
    assert!(off.record_with(a_off, attrs_only, SHAPED).is_ok());
    assert_eq!(seasons(&off).len(), 1);
}

#[test]
fn t_pattrs_07_legacy_ref_never_overwrites_an_enrichment_row_and_a_user_pin_stays() {
    // Arrange: 레거시 ref 로 연결 1399 를 쓴다 (작성자 NULL)
    let r = R::new(true);
    let a = r.asset("Shows/Show/E01.mkv");
    let legacy = |id: i64| out(vec![json!({"key": "show", "title": "show", "ref": tv(id)})]);
    let state = |r: &R| r.link("show").map(|l| (l.0, l.2, l.3));
    r.record_with(a, legacy(1399), SHAPED).unwrap();
    assert_eq!(
        state(&r),
        Some(("auto".into(), Some("tv".into()), Some(1399)))
    );
    let (pr, vr) = owner(&r);

    // Act 1: 보강 플러그인이 같은 노드 연결을 가져간다 (작성자 = 보강 플러그인)
    r.m.fx
        .exec("INSERT INTO plugins (plugin_id) VALUES ('app.velio.tmdb')");
    let e =
        r.m.fx
            .count("SELECT plugin_ref FROM plugins WHERE plugin_id = 'app.velio.tmdb'");
    r.m.fx
        .pool
        .write(Priority::High, move |c| {
            let n = link_upsert_enrichment(
                c,
                e,
                pr,
                vr,
                "show",
                LinkState::Linked,
                Some((MediaType::Tv, 2)),
                1,
            )
            .unwrap();
            assert_eq!(n, 1);
            Ok(())
        })
        .unwrap();
    // 레거시가 다른 값·같은 값·"연결 없음(null)" 을 차례로 쓰려 한다 — 기록은 성공하지만 연결은 그대로다
    for o in [
        legacy(3),
        legacy(2),
        out(vec![json!({"key": "show", "title": "show", "ref": null})]),
    ] {
        assert!(r.record_with(a, o, SHAPED).is_ok());
        assert_eq!(
            state(&r),
            Some(("auto".into(), Some("tv".into()), Some(2))),
            "보강이 쓴 행은 레거시가 덮지 않는다"
        );
    }
    let writer: i64 =
        r.m.fx
            .count("SELECT enrich_plugin_ref FROM tmdb_links WHERE key_path = 'show'");
    assert_eq!(writer, e);

    // Act 2: 사용자가 고정한다 — 보강이 쓴 행 위에서도 고정이 이긴다
    r.m.fx
        .pool
        .write(Priority::High, move |c| {
            link_set_user(c, pr, vr, "show", Some((MediaType::Movie, 77)), 2).unwrap();
            Ok(())
        })
        .unwrap();
    for o in [
        legacy(5),
        out(vec![json!({"key": "show", "title": "show", "ref": null})]),
    ] {
        assert!(r.record_with(a, o, SHAPED).is_ok());
        assert_eq!(
            state(&r),
            Some(("user".into(), Some("movie".into()), Some(77))),
            "사용자 고정은 그대로"
        );
    }
}

#[test]
fn t_pnode_change_04_record_reports_root_node_changes_and_season_changes_for_the_next_phase() {
    // Arrange
    let r = R::new(false);
    let a = r.asset("Shows/Show/E01.mkv");
    let o = |title: &str, season_no: i64| {
        out(vec![
            json!({"key": "show", "title": title}),
            astep("s01", Some(season(season_no))),
        ])
    };

    // Act + Assert: 첫 기록 — 1단 노드 생성 + 시즌 번호 새로 생김
    let (_, c) = r.record_with(a, o("Show", 1), SHAPED).unwrap();
    assert_eq!(c.root_key_path.as_deref(), Some("show"));
    assert_eq!(c.root_change, Some(NodeChange::Created));
    assert!(c.season_changed);

    // 같은 내용 재기록 — 변화 없음 (touch 할 일이 없다)
    let (_, c) = r.record_with(a, o("Show", 1), SHAPED).unwrap();
    assert_eq!((c.root_change, c.season_changed), (None, false));

    // 제목만 바뀜 — Retitled, 시즌은 그대로
    let (_, c) = r.record_with(a, o("Show (2020)", 1), SHAPED).unwrap();
    assert_eq!(
        (c.root_change, c.season_changed),
        (Some(NodeChange::Retitled), false)
    );

    // 시즌 번호만 바뀜 — 1단 노드는 그대로, 시즌 변화 보고
    let (_, c) = r.record_with(a, o("Show (2020)", 2), SHAPED).unwrap();
    assert_eq!((c.root_change, c.season_changed), (None, true));

    // 시즌 attrs 생략 — 값 유지이므로 변화 없음 / null 삭제는 변화로 보고하지 않는다
    let omitted = out(vec![
        json!({"key": "show", "title": "Show (2020)"}),
        astep("s01", None),
    ]);
    let (_, c) = r.record_with(a, omitted, SHAPED).unwrap();
    assert_eq!((c.root_change, c.season_changed), (None, false));
    let cleared = out(vec![
        json!({"key": "show", "title": "Show (2020)"}),
        astep("s01", Some(Value::Null)),
    ]);
    let (_, c) = r.record_with(a, cleared, SHAPED).unwrap();
    assert_eq!((c.root_change, c.season_changed), (None, false));

    // 구성 밖(null 결과) — 보고할 노드 없음
    let (_, c) = r.record_with(a, Value::Null, SHAPED).unwrap();
    assert_eq!(
        (c.root_key_path, c.root_change, c.season_changed),
        (None, None, false)
    );

    // 거부된 출력은 변화를 만들지 않는다 (DB 접근 전 실패)
    assert!(r.record_with(a, o("X", 5000), SHAPED).is_err());
}
