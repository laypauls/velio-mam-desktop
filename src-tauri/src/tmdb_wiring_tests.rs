// 분류: Business rule (캐시 수명·키 비노출·범위 판정 배선) / Boundary (수명 0·만료 경계) / External (설정 파일 키) / Happy (부팅 시 동의 복원)
// T-tmdb-wire-01 ~ 06 — 실제 SQLite·실제 `PluginRuntime`·제품과 같은 `build`. 시계·HTTP·이미지·오프너는 주입.
use std::sync::atomic::{AtomicUsize, Ordering};

use mam_core::tmdb::reqspec;
use mam_db::plugin_settings::{self, META_CONSENT};
use serde_json::json;

use super::*;
use crate::struct_test_env::{MOVIES, PLUGIN, TV};
use crate::tmdb_test_env::{KEY, T0, TEnv, json as resp};

/// 시험이 손으로 움직이는 시계
fn manual_clock() -> (Arc<Mutex<Instant>>, Arc<dyn Fn() -> Instant + Send + Sync>) {
    let base = Arc::new(Mutex::new(Instant::now()));
    let b2 = Arc::clone(&base);
    (base, Arc::new(move || *b2.lock().unwrap()))
}

fn advance(base: &Mutex<Instant>, d: Duration) {
    *base.lock().unwrap() += d;
}

#[test]
fn t_tmdb_wire_01_ttl_map_remembers_per_key_until_the_ttl_and_zero_ttl_never_caches() {
    // Arrange
    let (base, now) = manual_clock();
    let map: TtlMap<u32> = TtlMap::with_clock(Duration::from_secs(2), now);
    let loads = AtomicUsize::new(0);
    let load = |v: u32| {
        loads.fetch_add(1, Ordering::SeqCst);
        v
    };

    // Act / Assert: 같은 키는 수명 안에서 한 번만 읽고, 다른 키는 따로 읽는다
    assert_eq!(map.get_or("a", || load(1)), 1);
    assert_eq!(map.get_or("a", || load(2)), 1);
    assert_eq!(map.get_or("b", || load(3)), 3);
    assert_eq!(loads.load(Ordering::SeqCst), 2);
    // 경계: 수명 직전까지는 캐시, 수명이 되면 다시 읽는다
    advance(&base, Duration::from_millis(1_999));
    assert_eq!(map.get_or("a", || load(4)), 1);
    advance(&base, Duration::from_millis(1));
    assert_eq!(map.get_or("a", || load(5)), 5);
    // 수명 0 — 매번 읽는다
    let zero: TtlMap<u32> = TtlMap::new(Duration::ZERO);
    assert_eq!((zero.get_or("k", || 1), zero.get_or("k", || 2)), (1, 2));
}

#[test]
fn t_tmdb_wire_02_cached_keys_read_the_secret_once_per_ttl_cache_absence_and_never_print_the_value()
{
    // Arrange: 키 원천 호출을 센다 (게이트는 미스마다 키를 읽는다 — 첫 실행 수천 건)
    let (base, now) = manual_clock();
    let reads = Arc::new(AtomicUsize::new(0));
    let current: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(Some(KEY.to_owned())));
    let (r2, c2) = (Arc::clone(&reads), Arc::clone(&current));
    let keys = CachedKeys::new(
        Arc::new(move |_| {
            r2.fetch_add(1, Ordering::SeqCst);
            c2.lock().unwrap().clone().map(ApiKey::new)
        }),
        TtlMap::with_clock(KEY_TTL, now),
    );

    // Act: 미스 1,000건의 게이트 판정
    for _ in 0..1_000 {
        assert!(keys.key("p").is_some());
    }

    // Assert: 원천은 한 번만, 값은 Debug 에 없다
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    let printed = format!("{:?}", keys.key("p"));
    assert!(
        !printed.contains(KEY) && printed.contains("***"),
        "{printed}"
    );
    // 키를 지워도 수명 안에서는 이전 값, 수명 뒤에는 없음 — 없음도 캐시한다
    *current.lock().unwrap() = None;
    assert!(keys.key("p").is_some());
    advance(&base, KEY_TTL);
    assert!(keys.key("p").is_none() && keys.key("p").is_none());
    assert_eq!(reads.load(Ordering::SeqCst), 2);
}

#[test]
fn t_tmdb_wire_02b_cached_language_reads_the_setting_once_per_ttl() {
    // Arrange
    let reads = Arc::new(AtomicUsize::new(0));
    let r2 = Arc::clone(&reads);
    let lang = cached_language(move || {
        r2.fetch_add(1, Ordering::SeqCst);
        "ko".to_owned()
    });

    // Act
    let all: Vec<String> = (0..50).map(|_| lang()).collect();

    // Assert
    assert!(all.iter().all(|l| l == "ko"));
    assert_eq!(reads.load(Ordering::SeqCst), 1);
}

#[test]
fn t_tmdb_wire_03_manifest_params_list_runnable_structure_providers_with_their_manifest_values() {
    // Arrange
    let t = TEnv::new();
    let probe = ManifestParams::new(Arc::clone(&t.s.rt));

    // Act
    let on: Vec<(String, StructParams)> = probe.providers(PLUGIN);
    t.s.set_enabled(false);
    let off = probe.providers(PLUGIN);
    let unknown = probe.providers("com.example.nobody");

    // Assert: 선언 순 두 구성, manifest 값(최소 소속 수·신뢰도·종류) 그대로 — 꺼졌거나 없는 플러그인은 비어 있다
    assert_eq!(
        on.iter().map(|p| p.0.as_str()).collect::<Vec<_>>(),
        [TV, MOVIES]
    );
    assert_eq!((on[0].1.min_members, on[1].1.min_members), (1, 2));
    assert!((on[0].1.min_confidence - 0.6).abs() < f64::EPSILON);
    assert_eq!(on[1].1.asset_kinds, ["video"]);
    assert!(off.is_empty() && unknown.is_empty());
}

#[test]
fn t_tmdb_wire_04_requests_leave_only_for_assets_in_a_library_group_and_group_changes_wake_deferred_ones()
 {
    // Arrange: 게이트 ON · 그룹 안 자산(inside)과 그룹 밖 자산(outside) — 실제 `DbGroupScope` + `ManifestParams`
    let t = TEnv::new();
    t.open_gate();
    let (shows, elsewhere) = (t.s.folder("shows", false), t.s.folder("elsewhere", false));
    let group = t.s.groups.create("TV", &[shows]).unwrap().group_id;
    let (n1, n2) = (t.s.node(&["inside"]), t.s.node(&["outside"]));
    let (a_in, a_out) = (
        t.s.asset_of("shows/a.mkv", "video"),
        t.s.asset_of("elsewhere/b.mkv", "video"),
    );
    t.s.member(a_in, Some(n1), "", 1.0);
    t.s.member(a_out, Some(n2), "", 1.0);
    t.http
        .set("/3/search/multi", resp(200, &json!({"results": []})));
    let miss = |q: &str, asset| {
        let spec = reqspec::search("ko-KR", q).unwrap();
        t.stack.service.miss().push_miss(PLUGIN, &spec, asset, T0);
    };
    miss("inside", a_in);
    miss("outside", a_out);

    // Act 1: 첫 실행 — 승격이 그룹 판정을 하고, 그룹 안의 요청만 나간다
    t.core().flush();
    t.advance(21_000);
    t.core().tick();

    // Assert 1
    let queries: Vec<String> = t
        .http
        .calls()
        .into_iter()
        .filter_map(|(_, q)| q.into_iter().find(|(k, _)| k == "query").map(|(_, v)| v))
        .collect();
    assert_eq!(queries, ["inside"]);
    let st = t.stack.api.status(PLUGIN).unwrap();
    assert_eq!(
        (st.counts.out_of_scope, st.counts.deferred, st.counts.queued),
        (1, 0, 0)
    );

    // Act 2: 폴더를 그룹에 넣는다 — command 가 성공 뒤 부르는 알림과 같은 호출
    t.s.groups
        .update(group, None, Some(&[shows, elsewhere]))
        .unwrap();
    t.stack.scope.changed();
    t.core().tick();

    // Assert 2: 그룹 밖 보류가 바로 풀려 조회됐다
    assert_eq!(t.http.count(), 2);
    assert_eq!(t.stack.api.status(PLUGIN).unwrap().counts.out_of_scope, 0);
}

#[test]
fn t_tmdb_wire_05_build_connects_the_gateway_registers_the_image_source_and_restores_consent_at_boot()
 {
    // Arrange: 이전 실행이 동의를 남겼다 (부팅 때 DB 에서 읽는지)
    let t = TEnv::with_prepare(|s| {
        s.pool
            .write(mam_db::Priority::High, |c| {
                plugin_settings::put(
                    c,
                    META_CONSENT,
                    PLUGIN,
                    r#"{"v":1,"source":"tmdb","at":123}"#,
                )
                .unwrap();
                Ok(())
            })
            .unwrap();
    });

    // Act / Assert: 동의 복원, 이미지 원천 등록, 게이트웨이 연결(두 번째 연결은 거부), 키는 설정 파일에서
    assert_eq!(t.stack.service.gate().consent_at(PLUGIN), Some(123));
    assert!(t.stack.images.sources().get("tmdb").is_some());
    let spec_service = Arc::clone(&t.stack.service);
    assert!(
        !t.s.rt.gateway().set_meta(spec_service),
        "build 가 이미 연결했다"
    );
    assert_eq!(t.stack.api.status(PLUGIN).unwrap().key, "empty");
    t.set_key(KEY);
    assert_eq!(t.stack.api.status(PLUGIN).unwrap().key, "set");
    assert!(
        t.stack.worker.is_none() && t.stack.core.is_some(),
        "시험 구성은 스레드를 만들지 않는다"
    );
}

#[test]
fn t_tmdb_wire_06_jobs_requeue_maps_backpressure_and_failures_and_requeues_done_tasks() {
    // Arrange
    let t = TEnv::new();
    let (_, asset) = t.member("k1", "A/1.mkv");
    t.seed_done_task(asset);
    let requeue = JobsRequeue(Arc::clone(&t.jobs));

    // Act / Assert: 끝난 작업이 대기로, 상한이면 Backpressure, 제거된 플러그인은 Failed
    assert_eq!(requeue.requeue(PLUGIN, &[asset]), Ok(1));
    assert_eq!(t.pending_tasks(), 1);
    t.jobs.set_tuning(mam_plugin_runtime::jobs::JobsTuning {
        pending_cap: 1,
        ..Default::default()
    });
    assert_eq!(
        requeue.requeue(PLUGIN, &[asset]),
        Err(RequeueError::Backpressure)
    );
    assert_eq!(
        requeue.requeue("com.example.gone", &[asset]),
        Err(RequeueError::Failed)
    );
}

/// 분리 환경: 노드 1개(소유자 `PLUGIN`)에 E(`ENRICHER`)가 쓴 linked 연결 + 분리가 복사한 상세 캐시(포스터 파일명은 있고 `poster_image_id` 는 NULL)
fn split_with_copied_detail() -> (TEnv, i64) {
    let t = TEnv::split();
    let (_, _) = t.member("k1", "A/1.mkv");
    let e =
        t.s.pool
            .write(mam_db::Priority::High, |c| {
                Ok(mam_db::plugin_registry::ensure(c, crate::struct_test_env::ENRICHER).unwrap())
            })
            .unwrap();
    let (pr, vr, now) = (t.s.pr, t.s.vr, T0);
    let body = json!({"id":1399,"type":"tv","title":"Show","originalTitle":"Show","year":2011,"genres":[],"overview":"o",
        "voteAverage":8.0,"voteCount":10,"numberOfSeasons":1,"seasons":[],"posterPath":"p.jpg","cast":[]})
    .to_string();
    t.s.pool
        .write(mam_db::Priority::High, move |c| {
            mam_db::tmdb::links::link_upsert_enrichment(
                c,
                e,
                pr,
                vr,
                "k1",
                mam_db::tmdb::links::LinkState::Linked,
                Some((mam_db::tmdb::MediaType::Tv, 1399)),
                now,
            )?;
            mam_core::tmdb::store::write_ok(c, e, "d1:tv:1399:ko-KR", "tv", &body, now)?;
            Ok(())
        })
        .unwrap();
    (t, e)
}

fn poster_requests(t: &TEnv, e: i64) -> i64 {
    t.s.count(&format!(
        "SELECT COUNT(*) FROM tmdb_requests WHERE plugin_ref = {e} AND kind = 'poster'"
    ))
}

// 분류: Business rule (IPC 밖 상태 변경도 보수 패스를 앞당긴다) / Time (시계가 repair_every_ms 만큼 가지 않는다) / Concurrency (kick 은 한 번 소비)
#[test]
fn t_psplit_13b_a_split_style_consent_move_requests_the_copied_posters_without_waiting_for_the_repair_interval()
 {
    // Arrange: 부팅 때 첫 보수 패스는 게이트가 닫혀 있어 아무것도 만들지 못했다 (분리는 그 뒤에 도착한다)
    let (t, e) = split_with_copied_detail();
    t.set_key_of(crate::struct_test_env::ENRICHER, KEY);
    t.core().maintenance();
    assert_eq!(poster_requests(&t, e), 0, "gate closed at boot");

    // Act: `split_enrichment` 의 동의 이동과 같은 경로 — 서비스가 동의+허용을 쓰고 런타임이 허용을 다시 읽는다 (TmdbApi 를 거치지 않는다).
    //      시계는 그대로(10분이 지나지 않았다)
    t.stack
        .service
        .set_consent(crate::struct_test_env::ENRICHER, true)
        .unwrap();
    t.s.rt
        .reload_granted(crate::struct_test_env::ENRICHER)
        .unwrap();
    t.core().maintenance();

    // Assert: 복사된 상세의 포스터 요청이 E 의 것으로 만들어졌다
    assert_eq!(poster_requests(&t, e), 1);
    // 같은 알림은 한 번 소비된다 — 시계가 가지 않은 다음 점검은 패스를 다시 돌리지 않는다 (요청은 늘지 않고, 지워도 되살아나지 않는다)
    t.s.exec(&format!("DELETE FROM tmdb_requests WHERE plugin_ref = {e}"));
    t.core().maintenance();
    assert_eq!(poster_requests(&t, e), 0);
}

#[test]
fn t_psplit_13c_enabling_an_enrichment_plugin_with_consent_already_stored_requests_posters_promptly()
 {
    // Arrange: 동의·키가 이미 있고(게이트 열림) 보강 플러그인만 꺼져 있다가 켜진다 — 켜기는 IPC(`tmdb_api`) 밖이다
    let (t, e) = split_with_copied_detail();
    t.open_gate_of(crate::struct_test_env::ENRICHER);
    // 부팅 점검과 동의 직후의 kick 을 모두 소비해 둔다 (`first` 는 kick 을 소비하지 않는다)
    t.core().maintenance();
    t.core().maintenance();
    t.s.rt
        .set_enabled(crate::struct_test_env::ENRICHER, false, "en")
        .unwrap();
    t.core().maintenance();

    // Act: 같은 시계에서 켠다
    t.s.rt
        .set_enabled(crate::struct_test_env::ENRICHER, true, "en")
        .unwrap();
    t.s.exec(&format!("DELETE FROM tmdb_requests WHERE plugin_ref = {e}"));
    t.core().maintenance();

    // Assert: 켜기가 보수 패스를 앞당겼다
    assert_eq!(poster_requests(&t, e), 1);
}

// 분류: External (워커·리스너 없음) — 알림이 없어도 런타임 상태 변경은 패닉 없이 끝난다
#[test]
fn t_psplit_13d_without_a_worker_listener_state_changes_still_complete() {
    // Arrange: TMDB 스택(`build`)을 만들지 않은 런타임 — 리스너가 연결되지 않았다
    let s = crate::struct_test_env::SEnv::new_with(crate::struct_test_env::MANIFEST_SHAPED);
    s.install_enricher(crate::struct_test_env::ENRICHER);

    // Act / Assert: 허용 반영(= refresh_grants)·끄기·켜기가 모두 성공한다
    s.grant_meta_tmdb(crate::struct_test_env::ENRICHER);
    s.rt.set_enabled(crate::struct_test_env::ENRICHER, false, "en")
        .unwrap();
    assert!(
        s.rt.set_enabled(crate::struct_test_env::ENRICHER, true, "en")
            .is_ok()
    );
}
