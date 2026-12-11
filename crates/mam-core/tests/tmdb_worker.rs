//! 워커 시험 (T-tmdb-worker-01~07) — 스텁 HTTP, 주입 시계. 단계 메서드를 스레드 없이 결정적으로 돌린다.
//!
//! 분류: Business rule(그룹 판정 전 요청 0) / Concurrency(같은 키 미스 합치기·임대) / Time(정착 20초·TTL·정리) /
//! External(재시도 표) / Boundary(버퍼·하루 상한·deferred 상한)

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use mam_core::tmdb::miss::{DAILY_BUDGET, MAX_ENTRIES};
use mam_core::tmdb::worker::{FetchOutcome, WorkerTuning};
use mam_core::tmdb::{CacheRead, MissOutcome, TransportError, reqspec};
use mam_db::tmdb::requests::{DeferReason, LastError, ReqKind, ReqState, request_get};

use crate::tmdb_support::{P, TmdbEnv, body, ok, status};

const KEY_A: &str = "s1:multi:ko-KR:숲";

/// 키만 다른 검색 요청 명세 (한도 시험용 — params 는 비어 있어도 flush 전까지는 쓰이지 않는다)
fn spec(key: &str) -> reqspec::ReqSpec {
    reqspec::ReqSpec {
        key: key.to_owned(),
        kind: ReqKind::Search,
        params: "{}".to_owned(),
        priority: 30,
    }
}

fn multi(env: &TmdbEnv) {
    env.http.set(
        "/3/search/multi",
        None,
        ok(body::multi(vec![body::tv(1399, "숲", "2011-04-17")])),
    );
}

/// 미스 → flush → 정착(21초) 후 상태
fn miss_and_settle(env: &TmdbEnv, norm: &str, asset: i64) {
    env.miss_search(P, norm, "ko-KR", asset);
    env.core.flush();
    env.advance(21_000);
}

#[test]
fn t_tmdb_worker_01_requests_stay_deferred_while_the_scope_probe_says_no_and_run_once_it_says_yes()
{
    // Arrange: 게이트 ON, 판정 거부
    let (env, scope) = TmdbEnv::new();
    env.open_gate();
    multi(&env);
    scope.eligible.store(false, Ordering::SeqCst);
    let a = env.asset();
    miss_and_settle(&env, "숲", a);

    // Act
    for _ in 0..3 {
        env.core.tick();
    }

    // Assert: scope 유지·호출 0
    let row = env.request(P, KEY_A).unwrap();
    assert_eq!(
        (row.state, row.reason),
        (ReqState::Deferred, Some(DeferReason::Scope))
    );
    assert_eq!(env.http.count(), 0);

    // Act: 표시되면 (10분 재판정 시각이 지난 뒤)
    scope.eligible.store(true, Ordering::SeqCst);
    env.advance(601_000);
    env.core.tick();

    // Assert: queued → 호출 1
    assert_eq!(env.http.count(), 1);
    assert!(env.request(P, KEY_A).is_none());
}

#[test]
fn t_tmdb_worker_02_sixteen_misses_of_one_key_make_one_request_sixteen_waiters_and_one_call() {
    // Arrange
    let (env, _) = TmdbEnv::new();
    env.open_gate();
    multi(&env);
    let assets: Vec<i64> = (0..16).map(|_| env.asset()).collect();
    for a in &assets {
        env.miss_search(P, "숲", "ko-KR", *a);
    }

    // Act
    let report = env.core.flush();
    env.advance(21_000);
    env.core.tick();

    // Assert
    assert_eq!((report.requests, report.waiters), (1, 16));
    assert_eq!(env.http.count(), 1);
    assert_eq!(env.count("SELECT COUNT(*) FROM tmdb_cache"), 1);
    let calls = env.requeue.calls.lock().unwrap();
    assert_eq!(calls.len(), 1, "대기 자산은 한 번에 재대기");
    let mut got = calls[0].1.clone();
    got.sort_unstable();
    assert_eq!(got, assets);
}

#[test]
fn t_tmdb_worker_03_waiters_are_requeued_only_after_the_20_second_settle_delay_and_backpressure_retries()
 {
    // Arrange: 자산 A 는 T0, B 는 T0+15초에 같은 키로 미스
    let (env, _) = TmdbEnv::new();
    env.open_gate();
    multi(&env);
    let (a, b) = (env.asset(), env.asset());
    env.miss_search(P, "숲", "ko-KR", a);
    env.core.flush();
    env.advance(15_000);
    env.miss_search(P, "숲", "ko-KR", b);
    env.core.flush();
    env.advance(6_000); // T0 + 21초: 요청 정착, A 는 21초 경과 / B 는 6초

    // Act 1: 결과가 들어온다
    env.core.tick();

    // Assert: A 만 재대기, B 는 남는다
    assert_eq!(
        *env.requeue.calls.lock().unwrap(),
        vec![(P.to_owned(), vec![a])]
    );
    assert_eq!(env.count("SELECT COUNT(*) FROM tmdb_waiters"), 1);

    // Act 2: B 가 20초를 채우기 전 — 아무 일 없다
    env.advance(10_000);
    env.core.tick();
    assert_eq!(env.requeue.calls.lock().unwrap().len(), 1);

    // Act 3: Backpressure — 유지하고 나중에 다시
    env.requeue.backpressure.store(true, Ordering::SeqCst);
    env.advance(10_000);
    env.core.tick();
    assert_eq!(env.requeue.calls.lock().unwrap().len(), 1);
    assert_eq!(env.count("SELECT COUNT(*) FROM tmdb_waiters"), 1);
    env.requeue.backpressure.store(false, Ordering::SeqCst);
    env.core.tick();
    assert_eq!(
        env.requeue.calls.lock().unwrap().len(),
        1,
        "30초 전에는 다시 시도하지 않는다"
    );
    env.advance(31_000);
    env.core.tick();

    // Assert: B 재대기, 대기 행 삭제
    assert_eq!(env.requeue.calls.lock().unwrap().len(), 2);
    assert_eq!(env.requeue.calls.lock().unwrap()[1].1, vec![b]);
    assert_eq!(env.count("SELECT COUNT(*) FROM tmdb_waiters"), 0);
}

fn queued_search(env: &TmdbEnv, norm: &str) {
    let spec = reqspec::search("ko-KR", norm).unwrap();
    let pr = env.plugin_ref(P);
    let now = mam_db::Clock::now_ms(&*env.clock);
    let (spec2, key) = (spec.clone(), spec.key.clone());
    // 사용자 기원으로 바로 queued (판정 없음)
    let mut p = reqspec::parse(&spec2.params).unwrap();
    p.o = Some("u".into());
    let params = p.json().unwrap();
    env.pool
        .write(mam_db::Priority::High, move |c| {
            mam_db::tmdb::requests::request_insert(
                c,
                pr,
                &mam_db::tmdb::requests::NewRequest {
                    request_key: &key,
                    kind: ReqKind::Search,
                    params: &params,
                    state: ReqState::Queued,
                    reason: None,
                    priority: 0,
                    next_at: now,
                },
                now,
            )?;
            Ok(())
        })
        .unwrap();
}

#[test]
fn t_tmdb_worker_04_retry_table_timeouts_fail_on_the_fifth_offline_keeps_attempts_and_429_pauses_everything()
 {
    // --- Timeout × 5 → failed, 백오프 시각
    let (env, _) = TmdbEnv::new();
    env.open_gate();
    queued_search(&env, "숲");
    env.http
        .set("/3/search/multi", None, Err(TransportError::Timeout));
    let pr = env.plugin_ref(P);
    let get = |env: &TmdbEnv| {
        env.pool
            .read(|c| Ok(request_get(c, pr, KEY_A)?))
            .unwrap()
            .unwrap()
    };
    for n in 1..=5 {
        let before = mam_db::Clock::now_ms(&*env.clock);
        assert_eq!(env.core.fetch_one(), FetchOutcome::Handled { http: true });
        let row = get(&env);
        assert_eq!(row.attempts, n);
        assert_eq!(row.last_error, Some(LastError::Timeout));
        if n < 5 {
            assert_eq!(row.state, ReqState::Queued);
            assert_eq!(
                row.next_at,
                before + (30_000 << n).min(3_600_000),
                "backoff after attempt {n}"
            );
            assert_eq!(
                env.core.fetch_one(),
                FetchOutcome::Idle,
                "백오프 동안 다시 집지 않는다"
            );
            env.advance(3_600_001);
        } else {
            assert_eq!(row.state, ReqState::Failed);
        }
    }
    assert_eq!(env.http.count(), 5);
    env.advance(3_600_001);
    assert_eq!(
        env.core.fetch_one(),
        FetchOutcome::Idle,
        "failed 는 다시 집지 않는다"
    );

    // --- Offline: attempts 불변, 전역 오프라인 표지, 대기 30초 → 2배
    let (env, _) = TmdbEnv::new();
    env.open_gate();
    queued_search(&env, "숲");
    env.http
        .set("/3/search/multi", None, Err(TransportError::Offline));
    let pr = env.plugin_ref(P);
    let t0 = mam_db::Clock::now_ms(&*env.clock);
    assert_eq!(env.core.fetch_one(), FetchOutcome::Handled { http: true });
    let row = env
        .pool
        .read(|c| Ok(request_get(c, pr, KEY_A)?))
        .unwrap()
        .unwrap();
    assert_eq!(
        (row.attempts, row.last_error, row.next_at),
        (0, Some(LastError::Offline), t0 + 30_000)
    );
    assert!(env.core.offline());
    assert!(matches!(env.core.fetch_one(), FetchOutcome::Throttled(_)));
    env.advance(30_001);
    assert!(!env.core.offline());
    assert_eq!(env.core.fetch_one(), FetchOutcome::Handled { http: true });
    let row = env
        .pool
        .read(|c| Ok(request_get(c, pr, KEY_A)?))
        .unwrap()
        .unwrap();
    assert_eq!(row.attempts, 0);
    assert_eq!(
        row.next_at,
        mam_db::Clock::now_ms(&*env.clock) + 60_000,
        "두 번째 오프라인은 60초"
    );

    // --- 429: 전역 정지 동안 호출 0, attempts 불변
    let (env, _) = TmdbEnv::new();
    env.open_gate();
    queued_search(&env, "숲");
    queued_search(&env, "바다");
    env.http.set(
        "/3/search/multi",
        None,
        Ok(mam_core::tmdb::TmdbResponse {
            status: 429,
            retry_after: Some("120".into()),
            body: vec![],
        }),
    );
    let t0 = mam_db::Clock::now_ms(&*env.clock);
    assert_eq!(env.core.fetch_one(), FetchOutcome::Handled { http: true });
    assert_eq!(env.limiter.paused_until(), Some(t0 + 120_000));
    for _ in 0..5 {
        assert!(matches!(env.core.fetch_one(), FetchOutcome::Throttled(_)));
    }
    assert_eq!(env.http.count(), 1, "정지 동안 호출 0");
    let pr = env.plugin_ref(P);
    let rows: Vec<_> = ["숲", "바다"]
        .iter()
        .map(|n| {
            env.pool
                .read(|c| Ok(request_get(c, pr, &format!("s1:multi:ko-KR:{n}"))?))
                .unwrap()
                .unwrap()
        })
        .collect();
    assert!(rows.iter().all(|r| r.attempts == 0));
    env.advance(120_001);
    multi(&env);
    assert_eq!(env.core.fetch_one(), FetchOutcome::Handled { http: true });
    assert_eq!(env.http.count(), 2);
}

#[test]
fn t_tmdb_worker_05_two_threads_never_process_the_same_request_and_the_rate_cap_holds() {
    // Arrange: 사용자 기원 queued 요청 24건, 스텁 지연으로 두 스레드가 겹치게 한다
    let (env, _) = TmdbEnv::new();
    env.open_gate();
    multi(&env);
    env.http.set_delay(std::time::Duration::from_millis(4));
    for i in 0..24 {
        queued_search(&env, &format!("제목 {i}"));
    }

    // Act: 두 스레드가 Idle/Throttled 까지 진행한다
    let handled = Arc::new(Mutex::new(0usize));
    std::thread::scope(|s| {
        for _ in 0..2 {
            let (core, handled) = (Arc::clone(&env.core), Arc::clone(&handled));
            s.spawn(move || {
                while let FetchOutcome::Handled { .. } = core.fetch_one() {
                    *handled.lock().unwrap() += 1;
                }
            });
        }
    });

    // Assert: 같은 요청을 두 번 집지 않았다 / 초당 20 상한(시계가 멈춰 있어 순간 버킷 20)
    let calls = env.http.calls();
    let mut queries: Vec<String> = calls
        .iter()
        .map(|c| c.q("query").unwrap().to_owned())
        .collect();
    let n = queries.len();
    queries.sort();
    queries.dedup();
    assert_eq!(queries.len(), n, "중복 호출 없음");
    assert_eq!(n, 20, "버킷 20 — 21번째부터 기다린다");
    assert!(env.http.peak.load(Ordering::SeqCst) >= 1);
    assert_eq!(env.count("SELECT COUNT(*) FROM tmdb_requests"), 4);
    // 시계가 흐르면(1초 = 20토큰) 나머지가 처리된다
    env.advance(1_000);
    let mut more = 0;
    while let FetchOutcome::Handled { .. } = env.core.fetch_one() {
        more += 1;
    }
    assert_eq!(more, 4);
    assert_eq!(env.count("SELECT COUNT(*) FROM tmdb_requests"), 0);
}

#[test]
fn t_tmdb_worker_06_ttl_stale_hit_keeps_the_old_value_when_refresh_fails_and_180_days_expire_it() {
    // Arrange: 캐시를 채운다
    let (env, _) = TmdbEnv::new();
    env.open_gate();
    multi(&env);
    let a = env.asset();
    miss_and_settle(&env, "숲", a);
    env.core.tick();
    let now = |env: &TmdbEnv| mam_db::Clock::now_ms(&*env.clock);
    let read = |env: &TmdbEnv| env.service.read_search(P, KEY_A, now(env)).unwrap();
    assert!(matches!(read(&env), CacheRead::Hit { stale: false, .. }));

    // Act: 7일 지남 → 히트이지만 stale
    env.advance(7 * 86_400_000 + 1);
    let CacheRead::Hit { stale, body, .. } = read(&env) else {
        panic!("expected hit")
    };
    assert!(stale);
    assert!(body.unwrap().contains("\"id\":1399"));

    // Act: 새로 받기 요청(우선순위 90) — 원천이 실패하면 기존 값이 유지된다
    env.http.set("/3/search/multi", None, status(503));
    env.miss_refresh_search(P, "숲", "ko-KR", a);
    env.core.flush();
    env.advance(21_000);
    env.core.tick();
    assert_eq!(env.http.count(), 2);
    assert!(
        matches!(read(&env), CacheRead::Hit { stale: true, .. }),
        "원천 실패 → stale 값 유지"
    );
    let row = env.request(P, KEY_A).unwrap();
    assert_eq!((row.priority, row.attempts), (90, 1));
    assert_eq!(
        env.requeue.calls.lock().unwrap().len(),
        1,
        "새로 받기는 자산을 다시 재대기하지 않는다(첫 조회의 1회뿐)"
    );

    // Act: 새로 받기 성공 → stale 해제
    multi(&env);
    env.advance(3_600_001);
    env.core.tick();
    assert!(matches!(read(&env), CacheRead::Hit { stale: false, .. }));
    assert_eq!(env.requeue.calls.lock().unwrap().len(), 1);
    assert_eq!(env.count("SELECT COUNT(*) FROM tmdb_waiters"), 0);

    // Act: 180일 지나면 히트로 보지 않고, 정리가 지운다
    env.advance(180 * 86_400_000);
    assert_eq!(read(&env), CacheRead::Miss);
    assert_eq!(env.count("SELECT COUNT(*) FROM tmdb_cache"), 1);
    let report = env.core.cleanup();
    assert_eq!(report.cache_rows, 1);
    assert_eq!(env.count("SELECT COUNT(*) FROM tmdb_cache"), 0);
}

#[test]
fn t_tmdb_worker_07_buffer_daily_budget_and_deferred_caps_drop_new_requests() {
    // --- MissBuffer 4,096 초과 → 버림
    let (env, _) = TmdbEnv::new();
    let mut outcomes = Vec::new();
    for i in 0..=MAX_ENTRIES {
        outcomes.push(
            env.miss
                .push_miss(P, &spec(&format!("s1:multi:ko-KR:k{i}")), 1, 0),
        );
    }
    assert_eq!(
        outcomes
            .iter()
            .filter(|o| **o == MissOutcome::Recorded)
            .count(),
        MAX_ENTRIES
    );
    assert_eq!(outcomes.last(), Some(&MissOutcome::Full));
    assert_eq!(env.miss.dropped(), 1);
    // 같은 키의 자산 추가는 한도와 무관하다
    assert_eq!(
        env.miss.push_miss(P, &spec("s1:multi:ko-KR:k0"), 2, 0),
        MissOutcome::Recorded
    );
    env.miss.drain();

    // --- 하루 상한 20,000 → budgetExceeded, 다음 날 풀림
    let day0 = 5 * 86_400_000;
    let mut n = 0u32;
    while n < DAILY_BUDGET {
        for _ in 0..1000 {
            assert_eq!(
                env.miss
                    .push_miss(P, &spec(&format!("s1:multi:ko-KR:b{n}")), 1, day0),
                MissOutcome::Recorded
            );
            n += 1;
        }
        env.miss.drain();
    }
    assert!(!env.miss.budget_exceeded(P, day0));
    assert_eq!(
        env.miss.push_miss(P, &spec("s1:multi:ko-KR:over"), 1, day0),
        MissOutcome::BudgetExceeded
    );
    assert!(env.miss.budget_exceeded(P, day0));
    assert!(env.miss.is_empty(), "초과분은 기록하지 않는다");
    assert_eq!(
        env.miss
            .push_miss(P, &spec("s1:multi:ko-KR:next-day"), 1, day0 + 86_400_000),
        MissOutcome::Recorded
    );
    assert!(!env.miss.budget_exceeded(P, day0 + 86_400_000));

    // --- deferred 상한: flush 가 새 요청을 버린다 (상한을 3 으로 낮춰 확인)
    let tuning = WorkerTuning {
        deferred_cap: 3,
        ..WorkerTuning::default()
    };
    let (env, _) = TmdbEnv::with_tuning(tuning);
    for i in 0..5 {
        let a = env.asset();
        env.miss_search(P, &format!("제목{i}"), "ko-KR", a);
    }
    let report = env.core.flush();
    assert_eq!((report.requests, report.dropped_cap), (3, 2));
    assert_eq!(
        env.count("SELECT COUNT(*) FROM tmdb_requests WHERE state = 'deferred'"),
        3
    );
}

#[test]
fn t_tmdb_worker_08_corrupt_request_params_are_dropped_without_a_call() {
    // Arrange: 해석할 수 없는 params 의 queued 요청 (손상) — 다시 시도해도 같으므로 버린다
    let (env, _) = TmdbEnv::new();
    env.open_gate();
    let pr = env.plugin_ref(P);
    let now = mam_db::Clock::now_ms(&*env.clock);
    env.exec(&format!(
        "INSERT INTO tmdb_requests (plugin_ref, request_key, kind, params, state, priority, next_at, created_at, updated_at)
         VALUES ({pr}, 's1:multi:ko-KR:x', 'search', '[1,2]', 'queued', 0, {now}, {now}, {now})"
    ));

    // Act
    let out = env.core.fetch_one();

    // Assert
    assert_eq!(out, FetchOutcome::Handled { http: false });
    assert_eq!(env.http.count(), 0);
    assert_eq!(env.count("SELECT COUNT(*) FROM tmdb_requests"), 0);
}

#[test]
fn t_tmdb_worker_09_product_threads_process_a_queued_request_and_stop_cleanly() {
    // Arrange: 제품 스레드(2개) — 완료는 on_change 채널로만 기다린다 (폴링 없음)
    let (env, scope) = TmdbEnv::new();
    env.open_gate();
    multi(&env);
    queued_search(&env, "숲");
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let tx = Mutex::new(tx);
    let worker = mam_core::tmdb::TmdbWorker::start(mam_core::tmdb::TmdbWorkerDeps {
        shared: env.shared.clone(),
        scope,
        requeue: env.requeue.clone(),
        node_requeue: env.node_requeue.clone(),
        targets: env.targets.clone(),
        paused: Arc::new(|| false),
        on_change: Arc::new(move |id| {
            let _ = tx.lock().unwrap().send(id.to_owned());
        }),
        tuning: WorkerTuning::default(),
    })
    .unwrap();

    // Act
    worker.wake();
    let changed = rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("worker finished the request");
    worker.stop();
    worker.stop(); // 여러 번 호출해도 안전하다

    // Assert
    assert_eq!(changed, P);
    assert_eq!(env.http.count(), 1);
    assert_eq!(env.count("SELECT COUNT(*) FROM tmdb_cache"), 1);
    assert!(worker.core().stopped());
}
