//! TMDB 요청·대기 자산 (T-tmdb-db-09, 11) — 멱등 삽입·임대(이중 처리 없음)·상태 전이·백오프·부팅 훑기.
//!
//! 분류: Business rule (insert-or-ignore, 상한 후 failed, 임대) / Concurrency (두 호출자가 같은 요청을 받지 않음) /
//! Boundary (기한 경계·배치) / Validation. 실제 SQLite, 시각은 인자로 주입한다.

use std::collections::BTreeSet;

use crate::common::{insert_asset, migrated_db};
use crate::tmdb_support::ids;
use mam_db::tmdb::MAX_ATTEMPTS;
use mam_db::tmdb::cache::{NewCache, cache_put};
use mam_db::tmdb::requests::{
    DeferReason, LastError, NewRequest, ReqKind, ReqState, claim_due, deferred_batch, due_requests,
    request_counts, request_defer, request_delete, request_get, request_insert, request_queue,
    request_retry, requests_expire_deferred, requests_retry_failed,
};
use mam_db::tmdb::waiters::{
    waiter_insert, waiters_delete, waiters_delete_key, waiters_of, waiters_ready_boot,
};

const NOW: i64 = 1_700_000_000_000;
const LEASE: i64 = 60_000;

fn queued(key: &str, priority: i64, next_at: i64) -> NewRequest<'_> {
    NewRequest {
        request_key: key,
        kind: ReqKind::Search,
        params: "{}",
        state: ReqState::Queued,
        reason: None,
        priority,
        next_at,
    }
}

fn deferred(key: &str, reason: DeferReason, next_at: i64) -> NewRequest<'_> {
    NewRequest {
        state: ReqState::Deferred,
        reason: Some(reason),
        ..queued(key, 50, next_at)
    }
}

#[test]
fn t_tmdb_db_09_insert_is_idempotent_and_state_transitions_follow_the_rules() {
    // Arrange
    let db = migrated_db();
    let c = &db.conn;
    let (pr, _) = ids(c, "com.example.a", "tv");

    // Act + Assert: 같은 키는 무시(우선순위·상태 불변)
    assert_eq!(
        request_insert(
            c,
            pr,
            &deferred("s1:tv:x", DeferReason::Settle, NOW + 20_000),
            NOW
        )
        .unwrap(),
        1
    );
    assert_eq!(
        request_insert(
            c,
            pr,
            &NewRequest {
                priority: 1,
                ..queued("s1:tv:x", 1, NOW)
            },
            NOW + 1
        )
        .unwrap(),
        0
    );
    let r = request_get(c, pr, "s1:tv:x").unwrap().unwrap();
    assert_eq!(
        (r.state, r.reason, r.priority, r.attempts, r.created_at),
        (ReqState::Deferred, Some(DeferReason::Settle), 50, 0, NOW)
    );

    // deferred 는 due 가 아니고 deferred_batch 에만 (기한 경계 포함)
    assert!(due_requests(c, NOW + 30_000, 10).unwrap().is_empty());
    assert!(deferred_batch(c, NOW + 19_999, 10).unwrap().is_empty());
    assert_eq!(deferred_batch(c, NOW + 20_000, 10).unwrap().len(), 1);

    // 승격: deferred → queued (이유 해제), 이미 queued 면 0행
    assert_eq!(
        request_queue(c, pr, "s1:tv:x", NOW + 20_000, NOW + 20_000).unwrap(),
        1
    );
    assert_eq!(
        request_queue(c, pr, "s1:tv:x", NOW + 20_000, NOW + 20_001).unwrap(),
        0
    );
    let r = request_get(c, pr, "s1:tv:x").unwrap().unwrap();
    assert_eq!((r.state, r.reason), (ReqState::Queued, None));
    assert_eq!(due_requests(c, NOW + 20_000, 10).unwrap().len(), 1);

    // 게이트 닫힘: queued → deferred(gate). 없는 키는 0행
    assert_eq!(
        request_defer(
            c,
            pr,
            "s1:tv:x",
            DeferReason::Gate,
            NOW + 80_000,
            NOW + 20_002
        )
        .unwrap(),
        1
    );
    assert_eq!(
        request_defer(c, pr, "missing", DeferReason::Gate, NOW, NOW).unwrap(),
        0
    );
    assert_eq!(
        request_get(c, pr, "s1:tv:x").unwrap().unwrap().reason,
        Some(DeferReason::Gate)
    );

    // 삭제 멱등
    assert_eq!(request_delete(c, pr, "s1:tv:x").unwrap(), 1);
    assert_eq!(request_delete(c, pr, "s1:tv:x").unwrap(), 0);

    // 검증 실패: deferred 인데 이유 없음 / queued 인데 이유 있음 / 비 JSON params
    let no_reason = NewRequest {
        reason: None,
        ..deferred("k-no-reason", DeferReason::Scope, NOW)
    };
    assert!(request_insert(c, pr, &no_reason, NOW).is_err());
    let with_reason = NewRequest {
        reason: Some(DeferReason::Gate),
        ..queued("k-with-reason", 50, NOW)
    };
    assert!(request_insert(c, pr, &with_reason, NOW).is_err());
    let bad_json = NewRequest {
        params: "not json",
        ..queued("k-bad-json", 50, NOW)
    };
    assert!(request_insert(c, pr, &bad_json, NOW).is_err());
}

#[test]
fn t_tmdb_db_09b_claim_leases_rows_so_two_callers_never_double_claim() {
    // Arrange: queued 4건(우선순위 다름) + 미래 기한 1건 + deferred 1건
    let db = migrated_db();
    let c = &db.conn;
    let (pr, _) = ids(c, "com.example.a", "tv");
    for (key, prio) in [("q-50", 50), ("q-0", 0), ("q-90", 90), ("q-10", 10)] {
        request_insert(c, pr, &queued(key, prio, NOW), NOW).unwrap();
    }
    request_insert(c, pr, &queued("future", 0, NOW + 1_000_000), NOW).unwrap();
    request_insert(c, pr, &deferred("def", DeferReason::Gate, NOW), NOW).unwrap();

    // Act: 두 "스레드" 가 연달아 임대
    let first = claim_due(c, NOW, 3, LEASE).unwrap();
    let second = claim_due(c, NOW, 3, LEASE).unwrap();
    let third = claim_due(c, NOW, 3, LEASE).unwrap();

    // Assert: 우선순위 순으로 3건, 나머지 1건, 그다음은 없음 — 겹치지 않는다
    assert_eq!(
        first
            .iter()
            .map(|r| r.request_key.as_str())
            .collect::<Vec<_>>(),
        ["q-0", "q-10", "q-50"]
    );
    assert_eq!(
        second
            .iter()
            .map(|r| r.request_key.as_str())
            .collect::<Vec<_>>(),
        ["q-90"]
    );
    assert!(third.is_empty());
    let all: BTreeSet<_> = first
        .iter()
        .chain(&second)
        .map(|r| r.request_key.clone())
        .collect();
    assert_eq!(all.len(), 4);
    assert!(
        first
            .iter()
            .all(|r| r.next_at == NOW + LEASE && r.state == ReqState::Queued)
    );
    // 임대 중에는 due 가 아니고, 임대가 끝나면(처리 실패·크래시) 다시 잡힌다. 미래 기한·deferred 는 계속 제외
    assert!(due_requests(c, NOW + LEASE - 1, 10).unwrap().is_empty());
    assert_eq!(claim_due(c, NOW + LEASE, 10, LEASE).unwrap().len(), 4);
    // 처리 완료(삭제)한 요청은 더 잡히지 않는다
    for k in &all {
        request_delete(c, pr, k).unwrap();
    }
    assert!(
        claim_due(c, NOW + 10 * LEASE, 10, LEASE)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        claim_due(c, NOW + 2_000_000, 10, LEASE).unwrap().len(),
        1,
        "future row becomes due later"
    );
}

#[test]
fn t_tmdb_db_09c_retry_counts_attempts_until_failed_and_user_retry_requeues() {
    // Arrange
    let db = migrated_db();
    let c = &db.conn;
    let (pr, _) = ids(c, "com.example.a", "tv");
    request_insert(c, pr, &queued("s1:tv:x", 50, NOW), NOW).unwrap();

    // Act + Assert: 시도를 세지 않는 오류(오프라인·429·설정)는 attempts 그대로
    for e in [
        LastError::Offline,
        LastError::RateLimited,
        LastError::Config,
    ] {
        assert_eq!(
            request_retry(c, pr, "s1:tv:x", NOW + 10, e, false, NOW).unwrap(),
            Some(ReqState::Queued)
        );
    }
    let r = request_get(c, pr, "s1:tv:x").unwrap().unwrap();
    assert_eq!(
        (r.attempts, r.next_at, r.last_error),
        (0, NOW + 10, Some(LastError::Config))
    );

    // 세는 오류는 상한 직전까지 queued, 상한째 failed
    for i in 1..MAX_ATTEMPTS {
        let s = request_retry(
            c,
            pr,
            "s1:tv:x",
            NOW + i * 100,
            LastError::Timeout,
            true,
            NOW,
        )
        .unwrap();
        assert_eq!(s, Some(ReqState::Queued), "attempt {i}");
    }
    assert_eq!(
        request_retry(c, pr, "s1:tv:x", NOW, LastError::Server, true, NOW).unwrap(),
        Some(ReqState::Failed)
    );
    let r = request_get(c, pr, "s1:tv:x").unwrap().unwrap();
    assert_eq!(
        (r.state, r.attempts, r.last_error),
        (ReqState::Failed, MAX_ATTEMPTS, Some(LastError::Server))
    );
    // failed 는 due 가 아니고 더 이상 재시도·미루기로 바뀌지 않는다
    assert!(due_requests(c, NOW + 10_000_000, 10).unwrap().is_empty());
    assert_eq!(
        request_retry(c, pr, "s1:tv:x", NOW, LastError::Timeout, true, NOW).unwrap(),
        None
    );
    assert_eq!(
        request_defer(c, pr, "s1:tv:x", DeferReason::Gate, NOW, NOW).unwrap(),
        0
    );
    assert_eq!(request_counts(c, pr).unwrap().failed, 1);

    // 사용자 재시도: 다른 플러그인은 건드리지 않는다
    let (other, _) = ids(c, "com.example.b", "tv");
    request_insert(c, other, &queued("s1:tv:x", 50, NOW), NOW).unwrap();
    request_retry(c, other, "s1:tv:x", NOW, LastError::Server, true, NOW).unwrap();
    assert_eq!(requests_retry_failed(c, pr, NOW + 5).unwrap(), 1);
    let r = request_get(c, pr, "s1:tv:x").unwrap().unwrap();
    assert_eq!(
        (r.state, r.attempts, r.next_at),
        (ReqState::Queued, 0, NOW + 5)
    );
    assert_eq!(
        request_get(c, other, "s1:tv:x").unwrap().unwrap().attempts,
        1
    );
    assert_eq!(
        request_retry(c, pr, "s1:tv:x", NOW, LastError::Image, true, NOW).unwrap(),
        Some(ReqState::Queued)
    );
}

#[test]
fn t_tmdb_db_09d_expire_deferred_and_counts() {
    // Arrange: 오래된 deferred 2건(scope·gate), 새 deferred, 오래된 queued, poster 종류
    let db = migrated_db();
    let c = &db.conn;
    let (pr, _) = ids(c, "com.example.a", "tv");
    let old = NOW - 31 * 86_400_000;
    request_insert(c, pr, &deferred("old-scope", DeferReason::Scope, old), old).unwrap();
    request_insert(c, pr, &deferred("old-gate", DeferReason::Gate, old), old).unwrap();
    request_insert(c, pr, &deferred("fresh", DeferReason::Settle, NOW), NOW).unwrap();
    request_insert(c, pr, &queued("old-queued", 50, old), old).unwrap();
    request_insert(
        c,
        pr,
        &NewRequest {
            kind: ReqKind::Poster,
            ..queued("poster", 50, NOW)
        },
        NOW,
    )
    .unwrap();
    // 집계는 kind search 요청만: queued 1(old-queued), deferred 3
    let counts = request_counts(c, pr).unwrap();
    assert_eq!((counts.queued, counts.deferred, counts.failed), (1, 3, 0));

    // Act: 30일 지난 deferred 만 지운다 (배치 1 → 반복)
    let cutoff = NOW - 30 * 86_400_000;
    let a = requests_expire_deferred(c, cutoff, 1).unwrap();
    let b = requests_expire_deferred(c, cutoff, 1).unwrap();
    let none = requests_expire_deferred(c, cutoff, 1).unwrap();

    // Assert
    let mut keys: Vec<_> = a.iter().chain(&b).map(|k| k.request_key.as_str()).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["old-gate", "old-scope"]);
    assert!(none.is_empty());
    assert!(
        request_get(c, pr, "old-queued").unwrap().is_some(),
        "queued rows are never expired here"
    );
    assert!(request_get(c, pr, "fresh").unwrap().is_some());
    let counts = request_counts(c, pr).unwrap();
    assert_eq!((counts.queued, counts.deferred), (1, 1));
}

#[test]
fn t_tmdb_db_11_waiters_insert_once_read_by_key_and_boot_sweep_needs_a_cache_row() {
    // Arrange
    let db = migrated_db();
    let c = &db.conn;
    let (pr, _) = ids(c, "com.example.a", "tv");
    let (a1, a2, a3) = (insert_asset(c), insert_asset(c), insert_asset(c));

    // Act + Assert: 같은 대기 자산은 한 번만(처음 시각 유지)
    assert_eq!(waiter_insert(c, pr, "s1:tv:x", a1, NOW).unwrap(), 1);
    assert_eq!(waiter_insert(c, pr, "s1:tv:x", a1, NOW + 99).unwrap(), 0);
    waiter_insert(c, pr, "s1:tv:x", a2, NOW + 30_000).unwrap();
    waiter_insert(c, pr, "s1:tv:y", a3, NOW).unwrap();
    let of = waiters_of(c, pr, "s1:tv:x", 10).unwrap();
    assert_eq!(of.len(), 2);
    assert_eq!(
        of.iter().find(|w| w.asset_id == a1).unwrap().created_at,
        NOW
    );
    assert_eq!(waiters_of(c, pr, "s1:tv:x", 1).unwrap().len(), 1);
    assert!(waiters_of(c, pr, "s1:none", 10).unwrap().is_empty());
    assert!(
        waiter_insert(c, pr, "s1:tv:z", 999_999, NOW).is_err(),
        "unknown asset violates FK"
    );

    // 부팅 훑기: 캐시 행이 있는 키의 것만, created_at <= before
    assert!(
        waiters_ready_boot(c, NOW + 100_000, 10).unwrap().is_empty(),
        "no cache rows yet"
    );
    let cache = NewCache {
        cache_key: "s1:tv:x",
        kind: "search",
        status: "ok",
        body: Some("{}"),
        fetched_at: NOW,
        refresh_after: NOW,
        expires_at: NOW,
    };
    cache_put(c, pr, &cache).unwrap();
    let ready = waiters_ready_boot(c, NOW + 20_000, 10).unwrap();
    assert_eq!(
        ready
            .iter()
            .map(|w| (w.request_key.as_str(), w.asset_id))
            .collect::<Vec<_>>(),
        [("s1:tv:x", a1)]
    );
    assert_eq!(waiters_ready_boot(c, NOW + 30_000, 10).unwrap().len(), 2);
    assert_eq!(waiters_ready_boot(c, NOW + 30_000, 1).unwrap().len(), 1);

    // 삭제: 지정한 자산만, 키 전체, 멱등
    assert_eq!(waiters_delete(c, pr, "s1:tv:x", &[a1, 424_242]).unwrap(), 1);
    assert_eq!(waiters_delete(c, pr, "s1:tv:x", &[a1]).unwrap(), 0);
    assert_eq!(waiters_of(c, pr, "s1:tv:x", 10).unwrap().len(), 1);
    assert_eq!(waiters_delete_key(c, pr, "s1:tv:x").unwrap(), 1);
    assert_eq!(waiters_delete_key(c, pr, "s1:tv:x").unwrap(), 0);
    assert_eq!(
        waiters_of(c, pr, "s1:tv:y", 10).unwrap().len(),
        1,
        "other key untouched"
    );
}

#[test]
fn t_tmdb_db_14_scope_count_counts_only_deferred_scope_search_requests_of_the_plugin() {
    // Arrange: scope 2 · gate 1 · queued 1 · 다른 종류(detail) scope 1 · 다른 플러그인 scope 1
    let db = migrated_db();
    let c = &db.conn;
    let (pr, _) = ids(c, "com.example.a", "tv");
    let (other, _) = ids(c, "com.example.b", "tv");
    for k in ["s1:multi:ko-KR:a", "s1:multi:ko-KR:b"] {
        request_insert(c, pr, &deferred(k, DeferReason::Scope, NOW), NOW).unwrap();
    }
    request_insert(
        c,
        pr,
        &deferred("s1:multi:ko-KR:c", DeferReason::Gate, NOW),
        NOW,
    )
    .unwrap();
    request_insert(c, pr, &queued("s1:multi:ko-KR:d", 30, NOW), NOW).unwrap();
    request_insert(
        c,
        pr,
        &NewRequest {
            kind: ReqKind::Tv,
            ..deferred("d1:tv:1:ko-KR", DeferReason::Scope, NOW)
        },
        NOW,
    )
    .unwrap();
    request_insert(
        c,
        other,
        &deferred("s1:multi:ko-KR:a", DeferReason::Scope, NOW),
        NOW,
    )
    .unwrap();

    // Act
    let scope = mam_db::tmdb::requests::request_scope_count(c, pr).unwrap();
    let counts = request_counts(c, pr).unwrap();

    // Assert: 상세 요청·다른 플러그인은 세지 않고, deferred 합계에는 scope 가 들어 있다
    assert_eq!(scope, 2);
    assert_eq!((counts.queued, counts.deferred), (1, 3));
    assert_eq!(
        mam_db::tmdb::requests::request_scope_count(c, other).unwrap(),
        1
    );
}
