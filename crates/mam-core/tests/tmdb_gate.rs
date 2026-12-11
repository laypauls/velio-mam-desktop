//! 게이트 시험 (T-tmdb-gate-01~03) — **게이트가 닫혀 있으면 TMDB 로 요청이 나가지 않는다.**
//!
//! 분류: Business rule(요청 0건·열리면 진행·키 변경 시 표지 해제·키 비움은 데이터 유지) / Concurrency(조회 중 동의 철회)

use std::sync::atomic::Ordering;

use mam_core::tmdb::{Auth, GateState};
use mam_db::tmdb::requests::{DeferReason, ReqState};

use crate::tmdb_support::{KEY, KEY2, P, Q, TmdbEnv, body, ok, status};

/// 미스 1건을 기록해 flush·승격·조회를 `rounds` 번 돌린다 (사이에 시간을 20분씩 보낸다)
fn run(env: &TmdbEnv, rounds: usize) {
    for _ in 0..rounds {
        env.core.tick();
        env.advance(20 * 60_000);
    }
}

fn seed_miss(env: &TmdbEnv, plugin: &str) -> i64 {
    let a = env.asset();
    env.miss_search(plugin, "숲", "ko-KR", a);
    env.core.flush();
    env.advance(21_000);
    a
}

fn multi_ok(env: &TmdbEnv) {
    env.http.set(
        "/3/search/multi",
        None,
        ok(body::multi(vec![body::tv(1399, "숲", "2011-04-17")])),
    );
}

#[test]
fn t_tmdb_gate_01_closed_gate_sends_nothing_in_every_closed_state() {
    type Setup = Box<dyn Fn(&TmdbEnv)>;
    let cases: Vec<(&str, Setup)> = vec![
        (
            "동의 없음",
            Box::new(|e: &TmdbEnv| {
                e.keys.set(P, Some(KEY));
            }),
        ),
        (
            "키 비어 있음",
            Box::new(|e: &TmdbEnv| {
                e.service.set_consent(P, true).unwrap();
                e.keys.set(P, None);
            }),
        ),
        (
            "키 형식 오류",
            Box::new(|e: &TmdbEnv| {
                e.service.set_consent(P, true).unwrap();
                e.keys.set(P, Some("not-a-key"));
            }),
        ),
        (
            "키 거부 표지",
            Box::new(|e: &TmdbEnv| {
                e.service.set_consent(P, true).unwrap();
                e.gate.mark_rejected(P, &Auth::parse(KEY).unwrap());
            }),
        ),
        (
            "플러그인 꺼짐·권한 없음",
            Box::new(|e: &TmdbEnv| {
                e.service.set_consent(P, true).unwrap();
                e.grants.lock().unwrap().remove(P);
            }),
        ),
    ];
    for (name, setup) in cases {
        // Arrange
        let (env, _scope) = TmdbEnv::new();
        multi_ok(&env);
        setup(&env);
        seed_miss(&env, P);

        // Act: 워커를 여러 번 (시간도 보낸다)
        run(&env, 4);

        // Assert: 호출 0, 요청 행은 deferred(gate)
        assert_eq!(env.http.count(), 0, "{name}");
        let row = env
            .request(P, "s1:multi:ko-KR:숲")
            .unwrap_or_else(|| panic!("{name}: no request"));
        assert_eq!(
            (row.state, row.reason),
            (ReqState::Deferred, Some(DeferReason::Gate)),
            "{name}"
        );
        assert_eq!(env.count("SELECT COUNT(*) FROM tmdb_cache"), 0, "{name}");
        assert_eq!(
            env.count("SELECT COUNT(*) FROM tmdb_waiters"),
            1,
            "{name} waiter kept locally"
        );
    }
}

#[test]
fn t_tmdb_gate_01b_paused_jobs_send_nothing_and_resume_afterwards() {
    // Arrange: 게이트 ON, 일시정지
    let (env, _) = TmdbEnv::new();
    env.open_gate();
    multi_ok(&env);
    env.paused.store(true, Ordering::SeqCst);
    seed_miss(&env, P);

    // Act
    run(&env, 3);

    // Assert: 승격(로컬)은 되지만 조회는 멈춘다
    assert_eq!(env.http.count(), 0);
    assert_eq!(
        env.request(P, "s1:multi:ko-KR:숲").unwrap().state,
        ReqState::Queued
    );

    // Act: 재개
    env.paused.store(false, Ordering::SeqCst);
    env.core.tick();

    // Assert
    assert_eq!(env.http.count(), 1);
    assert!(env.request(P, "s1:multi:ko-KR:숲").is_none());
}

#[test]
fn t_tmdb_gate_01c_closed_gate_blocks_the_ipc_paths_too() {
    let (env, _) = TmdbEnv::new();
    multi_ok(&env);
    // 동의 없음
    assert!(matches!(
        env.service.direct_search(P, "숲", "ko-KR"),
        Err(mam_core::tmdb::ServiceError::Gate(
            mam_core::tmdb::GateBlock::ConsentMissing
        ))
    ));
    assert!(matches!(
        env.service.check_key(P),
        Err(mam_core::tmdb::ServiceError::Gate(
            mam_core::tmdb::GateBlock::ConsentMissing
        ))
    ));
    // 권한 없는 플러그인
    env.service.set_consent(Q, true).unwrap();
    env.keys.set(Q, Some(KEY));
    assert!(matches!(
        env.service.direct_search(Q, "숲", "ko-KR"),
        Err(mam_core::tmdb::ServiceError::Gate(
            mam_core::tmdb::GateBlock::PluginInactive
        ))
    ));
    assert_eq!(env.http.count(), 0);
}

#[test]
fn t_tmdb_gate_02_opening_the_gate_releases_deferred_requests_and_key_changes_clear_the_rejection()
{
    // Arrange: 동의 없음 상태에서 미스
    let (env, _) = TmdbEnv::new();
    multi_ok(&env);
    seed_miss(&env, P);
    run(&env, 2);
    assert_eq!(env.http.count(), 0);

    // Act: 동의 (키는 이미 있다) — 자동으로 진행된다 (전체 다시 실행 불필요)
    env.service.set_consent(P, true).unwrap();
    env.advance(61_000);
    env.core.tick();

    // Assert
    assert_eq!(env.http.count(), 1);
    assert_eq!(
        env.count("SELECT COUNT(*) FROM tmdb_cache WHERE cache_key = 's1:multi:ko-KR:숲'"),
        1
    );
    assert!(env.request(P, "s1:multi:ko-KR:숲").is_none());

    // Act: 401 → 거부 표지, 같은 키는 계속 닫힘, 키가 바뀌면 열림
    env.http.set("/3/search/multi", None, status(401));
    let a = env.asset();
    env.miss_search(P, "다른 제목", "ko-KR", a);
    env.core.flush();
    env.advance(21_000);
    env.core.tick();
    assert_eq!(env.http.count(), 2);
    assert!(matches!(
        env.gate.state(P, &|_| true),
        GateState::KeyRejected
    ));
    env.advance(61_000);
    env.core.tick();
    assert_eq!(env.http.count(), 2, "거부된 키로는 더 보내지 않는다");
    env.keys.set(P, Some(KEY2));
    assert!(matches!(env.gate.state(P, &|_| true), GateState::Open(_)));
}

#[test]
fn t_tmdb_gate_02b_clearing_the_key_closes_the_gate_but_keeps_cache_and_images() {
    // Arrange: 캐시·이미지가 있는 상태
    let (env, _) = TmdbEnv::new();
    env.open_gate();
    multi_ok(&env);
    seed_miss(&env, P);
    env.core.tick();
    let pr = env.plugin_ref(P);
    env.exec(&format!(
        "INSERT INTO plugin_images (plugin_ref, image_id, source, source_ref, bytes, width, height, fetched_at, last_used_at)
         VALUES ({pr}, '{}', 'tmdb', 'w342/a.jpg', 10, 5, 5, 1, 1)",
        "a".repeat(32)
    ));
    let (cache, images) = (
        env.count("SELECT COUNT(*) FROM tmdb_cache"),
        env.count("SELECT COUNT(*) FROM plugin_images WHERE source = 'tmdb'"),
    );
    assert_eq!((cache, images), (1, 1));

    // Act: 키 비움
    env.keys.set(P, None);

    // Assert: 게이트만 닫힌다 (Q4)
    assert!(matches!(
        env.gate.state(P, &|_| true),
        GateState::KeyMissing
    ));
    assert_eq!(env.count("SELECT COUNT(*) FROM tmdb_cache"), cache);
    assert_eq!(
        env.count("SELECT COUNT(*) FROM plugin_images WHERE source = 'tmdb'"),
        images
    );
}

#[test]
fn t_tmdb_gate_03_consent_revoked_during_a_lookup_discards_the_result() {
    // Arrange: 조회가 시작되면(스텁이 받을 때) 동의를 철회한다
    let (env, _) = TmdbEnv::new();
    env.open_gate();
    multi_ok(&env);
    let service = env.service.clone();
    env.http.set_hook(move || {
        service.set_consent(P, false).unwrap();
    });
    seed_miss(&env, P);

    // Act
    env.core.tick();

    // Assert: 호출은 1건 일어났지만 결과는 기록되지 않았다 (캐시 0행, 요청·대기 0행)
    assert_eq!(env.http.count(), 1);
    assert_eq!(env.count("SELECT COUNT(*) FROM tmdb_cache"), 0);
    assert_eq!(env.count("SELECT COUNT(*) FROM tmdb_requests"), 0);
    assert_eq!(env.count("SELECT COUNT(*) FROM tmdb_waiters"), 0);
    assert!(env.changed.lock().unwrap().is_empty());
    assert!(env.requeue.calls.lock().unwrap().is_empty());
}
