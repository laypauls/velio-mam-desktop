//! 구성 결과 `ref` 기록 (T-tmdb-ref-01 ~ 09) — 실제 SQLite(V38 포함), `meta.tmdb` 허용/미허용 둘 다. TMDB 호출은 없다(요청 행만 만든다).
//!
//! 분류: Validation(`ref` 모양·권한) / Business rule(생략=유지·null=unlinked 행·고정 불변·요청 생성·movie 시즌) / Boundary(범위 끝값) / External(서비스 없음)

use crate::common::*;
use crate::meta_support::*;
use mam_db::Priority;
use mam_db::plugin_settings::{INSTALLED, put};
use mam_db::tmdb::MediaType;
use mam_db::tmdb::links::link_set_user;
use mam_plugin_gateway::{Completion, RecordError, Recorded, StructChanges, StructOpts};
use mam_plugin_manifest::Permission as Perm;
use serde_json::{Value, json};

pub const PROVIDER: &str = "series";
pub const OPTS: StructOpts = StructOpts {
    max_depth: 3,
    shape: None,
};
const SEP: char = '\u{1f}';

pub struct R {
    pub m: MetaFx,
}

pub fn tmdb(extra: Value) -> Value {
    let mut v = json!({"source": "tmdb"});
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

pub fn step(key: &str, title: &str, r: Option<Value>) -> Value {
    let mut s = json!({"key": key, "title": title});
    if let Some(r) = r {
        s["ref"] = r;
    }
    s
}

pub fn out(path: Vec<Value>) -> Value {
    json!({"path": path})
}

impl R {
    /// 활성 플러그인 `P`(`meta.tmdb` 허용 여부 선택) + 설치 + 구성 폴더
    pub fn new(allow_meta: bool) -> Self {
        let m = MetaFx::new();
        if allow_meta {
            m.plugin();
        } else {
            let perms: Vec<Perm> = ALL_PERMS
                .into_iter()
                .filter(|p| *p != Perm::MetaTmdb)
                .collect();
            m.fx.plugin(P, &ALL_PERMS, Some(&granted_json(&perms)), Some("true"));
        }
        m.fx.pool
            .write(Priority::High, |c| {
                put(c, INSTALLED, P, r#"{"version":"1.0.0","installedAt":1}"#).unwrap();
                Ok(())
            })
            .unwrap();
        m.fx.add_folder("Shows");
        Self { m }
    }

    /// 자산 + 대기 작업(provider `series`)
    pub fn asset(&self, rel: &str) -> i64 {
        let a = self.m.fx.add_asset("video", rel);
        self.m.fx.exec(&format!(
            "INSERT OR IGNORE INTO plugins (plugin_id) VALUES ('{P}')"
        ));
        self.m.fx.exec(&format!("INSERT OR IGNORE INTO plugin_providers (plugin_ref, name) SELECT plugin_ref, '{PROVIDER}' FROM plugins WHERE plugin_id = '{P}'"));
        self.m.fx.exec(&format!("INSERT INTO plugin_tasks (plugin_ref, provider_ref, asset_id, target_revision, updated_at) SELECT p.plugin_ref, v.provider_ref, {a}, 1, 0 FROM plugins p JOIN plugin_providers v USING (plugin_ref) WHERE p.plugin_id = '{P}' AND v.name = '{PROVIDER}'"));
        a
    }

    pub fn record(&self, asset: i64, o: Value) -> Result<Recorded, RecordError> {
        self.record_with(asset, o, OPTS).map(|(r, _)| r)
    }

    /// `record` + 옵션(shape)·노드/시즌 변화 보고
    pub fn record_with(
        &self,
        asset: i64,
        o: Value,
        opts: StructOpts,
    ) -> Result<(Recorded, StructChanges), RecordError> {
        // 같은 자산을 여러 번 기록하는 시험 — 작업을 다시 대기로 되돌린다
        self.m.fx.exec(&format!(
            "UPDATE plugin_tasks SET status = 'pending', done_revision = 0 WHERE asset_id = {asset}"
        ));
        let task = self.m.fx.count(&format!(
            "SELECT task_id FROM plugin_tasks WHERE asset_id = {asset}"
        ));
        self.m.fx.gw.record_structure_output_with_changes(
            P,
            PROVIDER,
            asset,
            o,
            Completion {
                task_id: task,
                processed_rev: 1,
            },
            opts,
            soon(),
        )
    }

    pub fn n(&self, table: &str) -> i64 {
        self.m.fx.count(&format!("SELECT COUNT(*) FROM {table}"))
    }

    /// 아무 TMDB 행·구성 행도 없다
    pub fn assert_nothing_written(&self, asset: i64, why: &str) {
        for t in [
            "tmdb_links",
            "tmdb_season_refs",
            "tmdb_episode_refs",
            "tmdb_requests",
            "plugin_struct_nodes",
            "plugin_struct_members",
        ] {
            assert_eq!(self.n(t), 0, "{t}: {why}");
        }
        let status: String = self.m.fx.read(|c| {
            c.query_row(
                "SELECT status FROM plugin_tasks WHERE asset_id = ?1",
                [asset],
                |r| r.get(0),
            )
            .unwrap()
        });
        assert_eq!(status, "pending", "{why}");
    }

    pub fn link(&self, key: &str) -> Option<(String, String, Option<String>, Option<i64>)> {
        self.m.fx.read(|c| {
            c.query_row(
                "SELECT origin, state, media_type, tmdb_id FROM tmdb_links WHERE key_path = ?1",
                [key],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .ok()
        })
    }

    /// `(request_key, kind, state, reason, next_at, params)` 전부
    pub fn requests(&self) -> Vec<(String, String, String, Option<String>, i64, String)> {
        self.m.fx.read(|c| {
            let mut st = c
                .prepare("SELECT request_key, kind, state, reason, next_at, params FROM tmdb_requests ORDER BY request_key")
                .unwrap();
            st.query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
            })
            .unwrap()
            .map(Result::unwrap)
            .collect()
        })
    }

    pub fn keys(&self) -> Vec<String> {
        self.requests().into_iter().map(|r| r.0).collect()
    }
}

pub fn tv(id: i64) -> Value {
    tmdb(json!({"type": "tv", "id": id}))
}

#[test]
fn t_tmdb_ref_01_invalid_ref_shapes_are_rejected_and_nothing_is_written() {
    // Arrange
    let r = R::new(true);
    let a = r.asset("Shows/Show/E01.mkv");
    let s2 = |season: Value| tmdb(json!({"season": season}));
    let path0 = |rf: Value| out(vec![step("show", "Show", Some(rf))]);
    let path1 = |rf: Value| {
        out(vec![
            step("show", "Show", Some(tv(1))),
            step("s01", "S1", Some(rf)),
        ])
    };
    let cases: Vec<(&str, Value)> = vec![
        ("empty object", path0(json!({}))),
        ("no type/id", path0(tmdb(json!({})))),
        (
            "wrong source",
            path0(json!({"source": "imdb", "type": "tv", "id": 1})),
        ),
        (
            "person type",
            path0(tmdb(json!({"type": "person", "id": 1}))),
        ),
        ("id 0", path0(tmdb(json!({"type": "tv", "id": 0})))),
        (
            "id 2^31",
            path0(tmdb(json!({"type": "tv", "id": 2_147_483_648_i64}))),
        ),
        ("id float", path0(tmdb(json!({"type": "tv", "id": 1.5})))),
        ("id string", path0(tmdb(json!({"type": "tv", "id": "1"})))),
        (
            "review string",
            path0(tmdb(json!({"type": "tv", "id": 1, "review": "yes"}))),
        ),
        (
            "extra key",
            path0(tmdb(json!({"type": "tv", "id": 1, "season": 1}))),
        ),
        ("scalar", path0(json!(5))),
        ("string", path0(json!("tv"))),
        ("array", path0(json!([]))),
        ("season: -1", path1(s2(json!(-1)))),
        ("season: 1001", path1(s2(json!(1001)))),
        ("season float", path1(s2(json!(1.5)))),
        ("season string", path1(s2(json!("1")))),
        (
            "season + type",
            path1(tmdb(json!({"season": 1, "type": "tv"}))),
        ),
        ("season + id", path1(tmdb(json!({"season": 1, "id": 5})))),
        ("work shape in path[1]", path1(tv(2))),
        // 영화 + 시즌 (E3: 시즌 ref 는 tv 와만)
        (
            "movie + season ref",
            out(vec![
                step(
                    "show",
                    "Show",
                    Some(tmdb(json!({"type": "movie", "id": 3}))),
                ),
                step("s01", "S1", Some(s2(json!(1)))),
            ]),
        ),
        // path[2..] 는 ref 불가 (null 포함)
        (
            "ref on path[2]",
            out(vec![
                step("show", "Show", None),
                step("s01", "S1", None),
                step("e01", "E1", Some(s2(json!(1)))),
            ]),
        ),
        (
            "null ref on path[2]",
            out(vec![
                step("show", "Show", None),
                step("s01", "S1", None),
                step("e01", "E1", Some(Value::Null)),
            ]),
        ),
        (
            "top: no season",
            json!({"path": [step("a", "A", None)], "ref": tmdb(json!({}))}),
        ),
        (
            "top: episode -1",
            json!({"path": [step("a", "A", None)], "ref": tmdb(json!({"season": 1, "episode": -1}))}),
        ),
        (
            "top: episode 10001",
            json!({"path": [step("a", "A", None)], "ref": tmdb(json!({"season": 1, "episode": 10001}))}),
        ),
        (
            "top: season 1001",
            json!({"path": [step("a", "A", None)], "ref": tmdb(json!({"season": 1001}))}),
        ),
        (
            "top: extra key",
            json!({"path": [step("a", "A", None)], "ref": tmdb(json!({"season": 1, "type": "tv"}))}),
        ),
        (
            "top: scalar",
            json!({"path": [step("a", "A", None)], "ref": 5}),
        ),
    ];

    for (name, o) in cases {
        // Act
        let res = r.record(a, o);

        // Assert
        assert_eq!(
            res,
            Err(RecordError::OutputInvalid("invalid ref")),
            "{name}"
        );
        r.assert_nothing_written(a, name);
    }
}

#[test]
fn t_tmdb_ref_01b_range_ends_are_accepted() {
    // Arrange / Act / Assert — id 1·2^31-1, season 0·1000, episode 0·10000
    let r = R::new(true);
    let a = r.asset("Shows/Show/E01.mkv");
    for id in [1_i64, 2_147_483_647] {
        r.record(a, out(vec![step("show", "Show", Some(tv(id)))]))
            .expect("id end");
    }
    for season in [0_i64, 1000] {
        r.record(
            a,
            out(vec![
                step("show", "Show", Some(tv(5))),
                step("s", "S", Some(tmdb(json!({"season": season})))),
            ]),
        )
        .expect("season end");
    }
    for ep in [0_i64, 10_000] {
        let o = json!({"path": [step("show", "Show", None)], "ref": tmdb(json!({"season": 1000, "episode": ep}))});
        r.record(a, o).expect("episode end");
    }
    assert_eq!(r.link("show").unwrap().3, Some(5));
}

#[test]
fn t_tmdb_ref_02_without_meta_tmdb_any_ref_key_is_rejected_even_null() {
    // Arrange — `meta.tmdb` 미허용 플러그인 (게이트웨이는 기록 시점의 살아 있는 권한을 본다)
    let r = R::new(false);
    let a = r.asset("Shows/Show/E01.mkv");
    let s = |rf| {
        out(vec![
            step("show", "Show", None),
            step("s01", "S1", Some(rf)),
        ])
    };
    let cases = [
        out(vec![step("show", "Show", Some(tv(1)))]),
        out(vec![step("show", "Show", Some(Value::Null))]),
        s(Value::Null),
        s(tmdb(json!({"season": 1}))),
        json!({"path": [step("show", "Show", None)], "ref": tmdb(json!({"season": 1}))}),
        json!({"path": [step("show", "Show", None)], "ref": null}),
        // 모양이 틀려도 권한 오류가 먼저다 (모양 탐색 금지)
        out(vec![step("show", "Show", Some(json!({"garbage": true})))]),
    ];
    for o in cases {
        // Act
        let res = r.record(a, o.clone());

        // Assert
        assert_eq!(
            res,
            Err(RecordError::OutputInvalid("ref requires meta.tmdb")),
            "{o}"
        );
        r.assert_nothing_written(a, &o.to_string());
    }
    // ref 가 없으면 같은 플러그인도 정상 (apiVersion 1 호환)
    r.record(a, out(vec![step("show", "Show", None)]))
        .expect("no ref is fine");
    assert_eq!(r.n("tmdb_links") + r.n("tmdb_requests"), 0);
}

#[test]
fn t_tmdb_ref_03_omitted_keeps_null_clears_and_user_pin_survives_both() {
    // Arrange
    let r = R::new(true);
    let a = r.asset("Shows/Show/E01.mkv");
    let two = |work: Option<Value>, season: Option<Value>| {
        out(vec![step("show", "Show", work), step("s02", "S2", season)])
    };
    let k2 = format!("show{SEP}s02");

    // Act / Assert — 연결: 값 → 생략(유지) → null(삭제)
    r.record(a, two(Some(tv(1399)), Some(tmdb(json!({"season": 2})))))
        .unwrap();
    assert_eq!(
        r.link("show"),
        Some((
            "auto".into(),
            "linked".into(),
            Some("tv".into()),
            Some(1399)
        ))
    );
    let season = |r: &R| -> Option<i64> {
        r.m.fx.read(|c| {
            c.query_row(
                "SELECT season FROM tmdb_season_refs WHERE key_path = ?1",
                [&k2],
                |x| x.get(0),
            )
            .ok()
        })
    };
    assert_eq!(season(&r), Some(2));
    r.record(a, two(None, None)).unwrap();
    assert!(r.link("show").is_some(), "omitted keeps the link");
    assert_eq!(season(&r), Some(2), "omitted keeps the season number");
    r.record(a, two(Some(Value::Null), Some(Value::Null)))
        .unwrap();
    assert_eq!(
        r.link("show"),
        Some(("auto".into(), "unlinked".into(), None, None)),
        "null turns the auto link into an unlinked row (not deleted)"
    );
    assert_eq!(season(&r), None, "null clears the season number");

    // 사용자 고정: 값·null 어느 쪽으로도 바뀌지 않는다
    let pr = r.m.fx.count(&format!(
        "SELECT plugin_ref FROM plugins WHERE plugin_id = '{P}'"
    ));
    let vr =
        r.m.fx
            .count("SELECT provider_ref FROM plugin_providers LIMIT 1");
    r.m.fx
        .pool
        .write(Priority::High, move |c| {
            link_set_user(c, pr, vr, "show", Some((MediaType::Movie, 77)), 1).unwrap();
            Ok(())
        })
        .unwrap();
    let pinned = Some((
        "user".to_owned(),
        "linked".to_owned(),
        Some("movie".to_owned()),
        Some(77),
    ));
    r.record(a, two(Some(tv(5)), None)).unwrap();
    assert_eq!(r.link("show"), pinned, "auto ref must not override the pin");
    r.record(a, two(Some(Value::Null), None)).unwrap();
    assert_eq!(r.link("show"), pinned, "null must not clear the pin");

    // 회차 번호: 최상위 ref 값 → 없음(그 자산 행 삭제)
    let top = json!({"path": [step("show", "Show", None)], "ref": tmdb(json!({"season": 2, "episode": 5}))});
    r.record(a, top).unwrap();
    let ep = |r: &R| -> Option<(i64, Option<i64>)> {
        r.m.fx.read(|c| {
            c.query_row(
                "SELECT season, episode FROM tmdb_episode_refs WHERE asset_id = ?1",
                [a],
                |x| Ok((x.get(0)?, x.get(1)?)),
            )
            .ok()
        })
    };
    assert_eq!(ep(&r), Some((2, Some(5))));
    r.record(a, out(vec![step("show", "Show", None)])).unwrap();
    assert_eq!(
        ep(&r),
        None,
        "an output without top-level ref removes this asset's row"
    );
    let top_no_ep =
        json!({"path": [step("show", "Show", None)], "ref": tmdb(json!({"season": 3}))});
    r.record(a, top_no_ep).unwrap();
    assert_eq!(ep(&r), Some((3, None)));
    r.record(a, Value::Null).unwrap();
    assert_eq!(
        ep(&r),
        None,
        "a null result (left the structure) removes it too"
    );
}

#[test]
fn t_tmdb_ref_04_linked_creates_one_deferred_detail_request_review_creates_none() {
    // Arrange
    let r = R::new(true);
    let a = r.asset("Shows/Show/E01.mkv");

    // Act — linked
    r.record(a, out(vec![step("show", "Show", Some(tv(1399)))]))
        .unwrap();
    r.record(a, out(vec![step("show", "Show", Some(tv(1399)))]))
        .unwrap();

    // Assert — 요청 1행(재기록해도 1행), deferred·settle·20초 지연, 노드 기원(자산 id 없음)
    let reqs = r.requests();
    assert_eq!(reqs.len(), 1);
    let (key, kind, state, reason, next_at, params) = &reqs[0];
    assert_eq!(key, "d1:tv:1399:ko-KR");
    assert_eq!((kind.as_str(), state.as_str()), ("tv", "deferred"));
    assert_eq!(reason.as_deref(), Some("settle"));
    assert_eq!(*next_at, T0 + 20_000);
    let p: Value = serde_json::from_str(params).unwrap();
    assert_eq!(p["n"], json!({"p": PROVIDER, "k": "show"}));
    let mut pk: Vec<&str> = p.as_object().unwrap().keys().map(String::as_str).collect();
    pk.sort_unstable();
    assert_eq!(
        pk,
        ["i", "l", "n", "t"],
        "no asset id or path in params (a = {a})"
    );
    assert_eq!(r.n("tmdb_waiters"), 0);

    // 캐시가 이미 있으면 새 요청 0
    let b = r.asset("Shows/Other/E01.mkv");
    r.m.seed_detail(&detail(55, MediaType::Movie, "Other"), "ko-KR", T0);
    r.record(
        b,
        out(vec![step(
            "other",
            "Other",
            Some(tmdb(json!({"type": "movie", "id": 55}))),
        )]),
    )
    .unwrap();
    assert_eq!(
        r.keys(),
        vec!["d1:tv:1399:ko-KR".to_owned()],
        "fresh cache → no request"
    );
    assert_eq!(r.link("other").unwrap().2.as_deref(), Some("movie"));

    // review: 연결은 review 로 남고 요청은 만들지 않는다
    let c = r.asset("Shows/Maybe/E01.mkv");
    let rev = tmdb(json!({"type": "tv", "id": 900, "review": true}));
    r.record(c, out(vec![step("maybe", "Maybe", Some(rev))]))
        .unwrap();
    assert_eq!(r.link("maybe").unwrap().1, "review");
    assert_eq!(
        r.keys(),
        vec!["d1:tv:1399:ko-KR".to_owned()],
        "review creates no request"
    );
}

#[test]
fn t_tmdb_ref_05_outputs_without_ref_behave_as_before() {
    // Arrange — series-mapper 형태(ref 없음): 허용·미허용 플러그인 모두
    for allow in [true, false] {
        let r = R::new(allow);
        let a = r.asset("Shows/Show/E01.mkv");

        // Act
        let rec = r
            .record(
                a,
                json!({"path": [step("show", "Show", None), step("s01", "S1", None)], "sort": 1, "label": "E01", "confidence": 0.9}),
            )
            .expect("record");

        // Assert — 구성은 기록되고 TMDB 표는 비어 있다
        assert_eq!(rec.done_rev, 1);
        assert_eq!(r.n("plugin_struct_nodes"), 2);
        assert_eq!(r.n("plugin_struct_members"), 1);
        for t in [
            "tmdb_links",
            "tmdb_season_refs",
            "tmdb_episode_refs",
            "tmdb_requests",
        ] {
            assert_eq!(r.n(t), 0, "{t} allow={allow}");
        }
    }
}

#[test]
fn t_tmdb_ref_06_movie_link_keeps_season_refs_but_makes_no_season_requests() {
    // Arrange — 먼저 tv 로 시즌 번호 3 이 저장돼 있다
    let r = R::new(true);
    let a = r.asset("Shows/Show/E01.mkv");
    let two = |work: Option<Value>, season: Option<Value>| {
        out(vec![step("show", "Show", work), step("s03", "S3", season)])
    };
    r.record(a, two(Some(tv(10)), Some(tmdb(json!({"season": 3})))))
        .unwrap();
    assert_eq!(
        r.keys(),
        vec!["d1:tv:10:ko-KR".to_owned(), "n1:10:3:ko-KR".to_owned()]
    );
    r.m.fx.exec("DELETE FROM tmdb_requests");

    // Act — 같은 노드를 movie 로 (시즌 2단이 있어도 path[1].ref 는 생략)
    r.record(a, two(Some(tmdb(json!({"type": "movie", "id": 10}))), None))
        .unwrap();

    // Assert — media_type movie, 시즌 요청 0(상세 요청만), 저장된 시즌 번호는 남는다
    assert_eq!(r.link("show").unwrap().2.as_deref(), Some("movie"));
    assert_eq!(r.keys(), vec!["d1:movie:10:ko-KR".to_owned()]);
    assert_eq!(r.n("tmdb_season_refs"), 1);

    // 사용자 고정 movie 위에 자동 tv ref 가 와도(고정이 유효 연결) 시즌 요청은 없다
    let b = r.asset("Shows/Pinned/E01.mkv");
    let pr = r.m.fx.count(&format!(
        "SELECT plugin_ref FROM plugins WHERE plugin_id = '{P}'"
    ));
    let vr =
        r.m.fx
            .count("SELECT provider_ref FROM plugin_providers LIMIT 1");
    r.m.fx
        .pool
        .write(Priority::High, move |c| {
            link_set_user(c, pr, vr, "pinned", Some((MediaType::Movie, 20)), 1).unwrap();
            Ok(())
        })
        .unwrap();
    r.m.fx.exec("DELETE FROM tmdb_requests");
    r.record(
        b,
        out(vec![
            step("pinned", "Pinned", Some(tv(30))),
            step("s01", "S1", Some(tmdb(json!({"season": 1})))),
        ]),
    )
    .unwrap();
    assert!(
        r.keys().iter().all(|k| !k.starts_with("n1:")),
        "effective movie link → no season request: {:?}",
        r.keys()
    );
}

#[test]
fn t_tmdb_ref_07_switching_movie_to_tv_requests_the_stored_season_again() {
    // Arrange — tv(시즌 번호 3 저장) → movie → tv
    let r = R::new(true);
    let a = r.asset("Shows/Show/E01.mkv");
    let two = |work: Option<Value>, season: Option<Value>| {
        out(vec![step("show", "Show", work), step("s03", "S3", season)])
    };
    r.record(a, two(Some(tv(10)), Some(tmdb(json!({"season": 3})))))
        .unwrap();
    r.record(a, two(Some(tmdb(json!({"type": "movie", "id": 10}))), None))
        .unwrap();
    r.m.fx.exec("DELETE FROM tmdb_requests");

    // Act — 다시 tv (path[1].ref 는 생략 — 저장된 값을 쓴다)
    r.record(a, two(Some(tv(10)), None)).unwrap();

    // Assert — 시즌 요청이 다시 생긴다(노드 기원, 1단 key)
    let reqs = r.requests();
    let season = reqs
        .iter()
        .find(|q| q.0 == "n1:10:3:ko-KR")
        .expect("season request");
    assert_eq!(
        (season.1.as_str(), season.2.as_str()),
        ("season", "deferred")
    );
    let p: Value = serde_json::from_str(&season.5).unwrap();
    assert_eq!(p["n"], json!({"p": PROVIDER, "k": "show"}));
    assert_eq!(r.link("show").unwrap().2.as_deref(), Some("tv"));

    // 시즌 캐시가 이미 있으면 요청하지 않는다
    r.m.fx.exec("DELETE FROM tmdb_requests");
    r.m.seed_ok(
        "n1:10:3:ko-KR",
        "season",
        r#"{"seasonNumber":3,"episodes":[]}"#.to_owned(),
        T0,
    );
    r.record(a, two(Some(tv(10)), None)).unwrap();
    assert!(
        r.keys().iter().all(|k| !k.starts_with("n1:")),
        "{:?}",
        r.keys()
    );
}

#[test]
fn t_tmdb_ref_09_null_ref_writes_an_unlinked_auto_row_idempotently_and_pin_is_kept() {
    // Arrange
    let r = R::new(true);
    let a = r.asset("Shows/Show/E01.mkv");
    let one = |work: Option<Value>| out(vec![step("show", "Show", work)]);
    let unlinked = Some(("auto".to_owned(), "unlinked".to_owned(), None, None));

    // Act / Assert — 처음부터 null: 행 없음이 아니라 unlinked, 요청은 없다
    r.record(a, one(Some(Value::Null))).unwrap();
    assert_eq!(
        r.link("show"),
        unlinked,
        "null with no prior row writes unlinked"
    );
    assert_eq!(
        r.n("tmdb_requests"),
        0,
        "no detail request for an unlinked row"
    );

    // 재실행은 쓰지 않는다 (updated_at 을 표시해 두고 유지 확인)
    r.m.fx.exec("UPDATE tmdb_links SET updated_at = 999");
    r.record(a, one(Some(Value::Null))).unwrap();
    r.record(a, one(None)).unwrap();
    assert_eq!(r.link("show"), unlinked, "omitted keeps unlinked");
    assert_eq!(
        r.m.fx.count("SELECT updated_at FROM tmdb_links"),
        999,
        "same value is not rewritten"
    );

    // 이후 유효 ref → linked (상세 요청 생성)
    r.record(a, one(Some(tv(1399)))).unwrap();
    assert_eq!(
        r.link("show"),
        Some((
            "auto".into(),
            "linked".into(),
            Some("tv".into()),
            Some(1399)
        ))
    );
    assert_eq!(r.n("tmdb_requests"), 1);

    // 사용자 고정은 null 로도 덮이지 않는다
    r.m.fx.exec("UPDATE tmdb_links SET origin = 'user'");
    r.record(a, one(Some(Value::Null))).unwrap();
    assert_eq!(
        r.link("show"),
        Some((
            "user".into(),
            "linked".into(),
            Some("tv".into()),
            Some(1399)
        )),
        "null must not touch a user pin"
    );
}

#[test]
fn t_tmdb_ref_08_without_a_meta_service_links_are_written_but_no_requests() {
    // Arrange — `with_meta` 없는 게이트웨이 (언어를 알 수 없어 요청 키를 만들 수 없다)
    let fx = Fx::new();
    fx.full_plugin(P);
    fx.pool
        .write(Priority::High, |c| {
            put(c, INSTALLED, P, r#"{"version":"1.0.0","installedAt":1}"#).unwrap();
            Ok(())
        })
        .unwrap();
    fx.add_folder("Shows");
    let a = fx.add_asset("video", "Shows/Show/E01.mkv");
    fx.exec(&format!("INSERT INTO plugins (plugin_id) VALUES ('{P}')"));
    fx.exec(&format!("INSERT INTO plugin_providers (plugin_ref, name) SELECT plugin_ref, '{PROVIDER}' FROM plugins WHERE plugin_id = '{P}'"));
    fx.exec(&format!("INSERT INTO plugin_tasks (plugin_ref, provider_ref, asset_id, target_revision, updated_at) SELECT p.plugin_ref, v.provider_ref, {a}, 1, 0 FROM plugins p JOIN plugin_providers v USING (plugin_ref) WHERE p.plugin_id = '{P}'"));
    let task = fx.count(&format!(
        "SELECT task_id FROM plugin_tasks WHERE asset_id = {a}"
    ));

    // Act
    fx.gw
        .record_structure_output(
            P,
            PROVIDER,
            a,
            out(vec![step("show", "Show", Some(tv(1399)))]),
            Completion {
                task_id: task,
                processed_rev: 1,
            },
            OPTS,
            soon(),
        )
        .expect("record");

    // Assert
    assert_eq!(fx.count("SELECT COUNT(*) FROM tmdb_links"), 1);
    assert_eq!(fx.count("SELECT COUNT(*) FROM tmdb_requests"), 0);
}
