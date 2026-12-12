//! 실패 목록·질의 계획·원본 보호 (T-dismiss-15 ~ 18).
//!
//! 분류: Business rule (15, 17, 18) / Validation (16: 경로 비노출). 실제 SQLite + 수동 시계 + 임시 볼륨.

use crate::common;
use crate::job_dismiss::job;
use crate::job_retry::{asset, fail_deriv, fail_hash, fail_job, image, seed_volumes, sql};

use common::env::{Env, snapshot};
use mam_core::ingest::failure_queries;
use mam_core::jobs::JobKind;
use mam_core::jobs::dismiss::failed_ids_sql;
use mam_core::processing::failure_code::classify_stored;
use mam_core::processing::{HASH_BACKFILL_SQL, MISSING_BATCH_SQL};

fn retryable(env: &Env, kind: JobKind) -> u64 {
    env.ingest.summary().unwrap().retryable[&kind]
}

#[test]
fn t_dismiss_15_keyset_pages_have_no_gaps_or_duplicates_and_total_matches_retryable() {
    // Arrange: 썸네일 실패 1~7 — 5 는 오프라인 볼륨, 6 은 활성 위치 없음, 7 은 `jobs` 실패만, 2 는 정리함
    let env = Env::new();
    seed_volumes(&env);
    (1..=4).for_each(|i| image(&env, i));
    asset(&env, 5, "image", "active", 2);
    image(&env, 6);
    image(&env, 7);
    (1..=6).for_each(|i| fail_deriv(&env, i, "thumb"));
    fail_job(&env, "thumb", 7);
    fail_deriv(&env, 3, "meta");
    sql(
        &env,
        "UPDATE file_locations SET detached_at = 1 WHERE asset_id = 6;",
    );
    env.ingest
        .dismiss_failed(JobKind::Thumb, Some(&[2]))
        .unwrap();

    // Act: 페이지 크기 2 로 끝까지
    let (mut cursor, mut seen, mut pages) = (None, Vec::new(), 0);
    let mut totals = Vec::new();
    loop {
        let page = env.ingest.failed_list(JobKind::Thumb, cursor, 2).unwrap();
        totals.push(page.total);
        seen.extend(page.items.iter().cloned());
        pages += 1;
        match page.next_cursor {
            Some(c) => {
                assert_eq!(Some(c), page.items.last().map(|r| r.asset_id));
                cursor = Some(c);
            }
            None => break,
        }
    }

    // Assert: 정리한 2 를 뺀 1,3,4,5,6,7 이 한 번씩 오름차순, 총계 == 집계
    let ids: Vec<i64> = seen.iter().map(|r| r.asset_id).collect();
    assert_eq!(ids, vec![1, 3, 4, 5, 6, 7]);
    assert_eq!(pages, 3);
    assert!(totals.iter().all(|t| *t == 6));
    assert_eq!(totals[0], retryable(&env, JobKind::Thumb));
    let by = |id: i64| seen.iter().find(|r| r.asset_id == id).unwrap();
    assert_eq!(by(1).file_name.as_deref(), Some("a1.bin"));
    assert!(!by(1).offline);
    assert!(by(5).offline, "오프라인 볼륨");
    assert!(by(6).file_name.is_none() && by(6).offline, "활성 위치 없음");
    assert_eq!(
        by(1).code,
        classify_stored(Some("image decode failed: bad")).as_str()
    );
    assert_eq!(
        by(7).code,
        classify_stored(Some("boom")).as_str(),
        "`jobs` 실패 행의 원인으로 채운다"
    );
    // 정확히 한 페이지 크기만큼 남은 경계: limit == 남은 수면 다음 커서 없음
    let tail = env.ingest.failed_list(JobKind::Thumb, Some(5), 2).unwrap();
    assert_eq!(tail.items.len(), 2);
    assert_eq!(tail.next_cursor, None);
}

#[test]
fn t_dismiss_15b_hash_and_ai_lists_use_the_same_failure_set_as_the_counts() {
    // Arrange: 해시 실패 1·2(2 정리) + AI 실패 단계 3(describe 1건, 최신 코드) + `jobs` 실패만 4
    let env = Env::new();
    seed_volumes(&env);
    (1..=4).for_each(|i| image(&env, i));
    fail_hash(&env, 1);
    fail_hash(&env, 2);
    sql(
        &env,
        "INSERT INTO ai_task_state (asset_id, kind, state, error_code, attempts, updated_at) VALUES
           (3, 'describe', 'failed', 'rate_limited', 1, 100), (3, 'ocr', 'failed', 'timeout', 1, 200);",
    );
    fail_job(&env, "ai", 4);
    env.ingest
        .dismiss_failed(JobKind::Hash, Some(&[2]))
        .unwrap();

    // Act
    let hash = env.ingest.failed_list(JobKind::Hash, None, 10).unwrap();
    let ai = env.ingest.failed_list(JobKind::Ai, None, 10).unwrap();

    // Assert
    assert_eq!(
        hash.items.iter().map(|r| r.asset_id).collect::<Vec<_>>(),
        vec![1]
    );
    assert_eq!(hash.items[0].code, "unreadable");
    assert_eq!(hash.total, retryable(&env, JobKind::Hash));
    assert_eq!(
        ai.items
            .iter()
            .map(|r| (r.asset_id, r.code.as_str(), r.failed_at))
            .collect::<Vec<_>>(),
        vec![(3, "timeout", 200), (4, "unknown", 0)]
    );
    assert_eq!(ai.total, retryable(&env, JobKind::Ai));
}

#[test]
fn t_dismiss_16_serialized_rows_never_contain_paths_or_raw_error_text() {
    // Arrange: 하위 폴더 속 파일 + 경로·계정명이 든 실패 원문 + 경로가 든 AI 오류 코드
    let env = Env::new();
    seed_volumes(&env);
    (1..=2).for_each(|i| image(&env, i));
    sql(
        &env,
        r"UPDATE file_locations SET rel_path = 'private\bob\clip.mov', path_key = 'k1' WHERE asset_id = 1;
          INSERT INTO asset_derivatives (asset_id, kind, state, error, updated_at)
            VALUES (1, 'thumb', 'failed', 'image decode failed: C:\Users\bob\secret\photo.png', 5);
          INSERT INTO ai_task_state (asset_id, kind, state, error_code, attempts, updated_at)
            VALUES (2, 'describe', 'failed', 'C:\Users\bob\token', 1, 5);",
    );

    // Act
    let thumb =
        serde_json::to_string(&env.ingest.failed_list(JobKind::Thumb, None, 10).unwrap()).unwrap();
    let ai =
        serde_json::to_string(&env.ingest.failed_list(JobKind::Ai, None, 10).unwrap()).unwrap();

    // Assert: 파일 이름은 basename 뿐, 원문·경로·계정명 없음. 알 수 없는 AI 코드는 `unknown`
    assert!(thumb.contains(r#""fileName":"clip.mov""#), "{thumb}");
    for leak in [
        "private",
        "bob",
        "secret",
        "photo.png",
        "C:",
        "\\\\",
        "decode failed",
    ] {
        assert!(!thumb.contains(leak), "leaked {leak}: {thumb}");
        assert!(!ai.contains(leak), "leaked {leak}: {ai}");
    }
    assert!(ai.contains(r#""code":"unknown""#), "{ai}");
}

/// `EXPLAIN QUERY PLAN` 의 detail 줄 (자리표시자는 호출자가 바인딩)
fn plan(env: &Env, sql: &str, params: Vec<rusqlite::types::Value>) -> Vec<String> {
    let q = format!("EXPLAIN QUERY PLAN {sql}");
    env.read(move |c| {
        let mut stmt = c.prepare(&q).unwrap();
        stmt.query_map(rusqlite::params_from_iter(params.iter()), |r| {
            r.get::<_, String>(3)
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
    })
}

/// 전수 스캔(인덱스 없는 `SCAN <표>`) 금지 — `USING INDEX` 가 붙은 부분 인덱스 탐색과 이미 좁혀진 서브쿼리 결과 스캔은 허용
fn assert_no_full_scan(lines: &[String], what: &str) {
    for l in lines {
        assert!(
            !(l.starts_with("SCAN ")
                && !l.contains(" USING ")
                && !l.starts_with("SCAN (subquery")
                && !l.starts_with("SCAN json_each")),
            "{what}: full scan `{l}`\n{}",
            lines.join("\n")
        );
    }
}

#[test]
fn t_dismiss_17_queries_use_indexes_and_probe_the_dismissal_table_by_primary_key() {
    // Arrange
    let env = Env::new();
    let int = |v: i64| rusqlite::types::Value::Integer(v);
    let text = |s: &str| rusqlite::types::Value::Text(s.to_owned());

    // Act / Assert: 집계 질의 — 전수 스캔 없음 + 정리 표시는 PK 탐색
    for (name, q) in failure_queries() {
        let lines = plan(&env, &q, vec![]);
        assert_no_full_scan(&lines, name);
        if matches!(name, "meta" | "thumb" | "hash") {
            assert!(
                lines.iter().any(|l| l.starts_with("SEARCH x USING")),
                "{name}\n{}",
                lines.join("\n")
            );
        }
    }
    // 목록 페이지(keyset)·자산 지정 — 4종
    for kind in [JobKind::Meta, JobKind::Thumb, JobKind::Hash, JobKind::Ai] {
        let after = plan(&env, &failed_ids_sql(kind, false), vec![int(0), int(10)]);
        assert_no_full_scan(&after, &format!("{kind:?} page"));
        let by_ids = plan(&env, &failed_ids_sql(kind, true), vec![text("[1,2]")]);
        assert_no_full_scan(&by_ids, &format!("{kind:?} ids"));
        if kind != JobKind::Ai {
            assert!(
                after.iter().any(|l| l.starts_with("SEARCH x USING")),
                "{kind:?}"
            );
        }
    }
    // 백필 — 정리 표시 탐색은 PK, 메타·썸네일 후보는 기본키 범위 (전수 스캔 없음)
    let lines = plan(
        &env,
        MISSING_BATCH_SQL,
        vec![int(0), text("meta"), int(1000)],
    );
    assert_no_full_scan(&lines, "missing_batch");
    assert!(
        lines.iter().any(|l| l.starts_with("SEARCH x USING")),
        "{lines:?}"
    );
    let lines = plan(&env, HASH_BACKFILL_SQL, vec![int(30), int(0)]);
    assert!(
        lines.iter().any(|l| l.starts_with("SEARCH x USING")),
        "{lines:?}"
    );
    assert!(lines.iter().all(|l| !l.starts_with("SCAN x")), "{lines:?}");
    // 상세 배너 질의 — 자산 보조 인덱스
    let lines = plan(
        &env,
        "SELECT kind FROM job_dismissals WHERE asset_id = ?1 AND reason = 'cancelled' AND kind IN ('meta', 'thumb', 'hash')",
        vec![int(1)],
    );
    assert!(
        lines
            .iter()
            .any(|l| l.contains("idx_job_dismissals_asset") || l.contains("PRIMARY KEY")),
        "{lines:?}"
    );
}

#[test]
fn t_dismiss_18_cancel_dismiss_retry_and_list_never_touch_the_original_files() {
    // Arrange: 실제 파일(임시 볼륨)을 가리키는 자산 — 실패·대기 상태
    let env = Env::new();
    seed_volumes(&env);
    for i in 1..=3 {
        image(&env, i);
        env.write(&format!("a{i}.bin"), i as u8);
    }
    fail_deriv(&env, 1, "thumb");
    fail_hash(&env, 2);
    job(&env, "meta", 3, "pending");
    let before = snapshot(&env.vol);
    assert_eq!(before.len(), 3);

    // Act: 새 5단계 경로 전부
    env.ingest.cancel_pending(JobKind::Meta).unwrap();
    env.ingest.dismiss_failed(JobKind::Thumb, None).unwrap();
    env.ingest
        .dismiss_failed(JobKind::Hash, Some(&[2]))
        .unwrap();
    env.ingest.failed_list(JobKind::Thumb, None, 10).unwrap();
    env.ingest.retry_processing(None, Some(1)).unwrap();
    env.ingest.retry_processing(None, Some(3)).unwrap();

    // Assert: 내용 해시·수정 시각 불변
    assert_eq!(snapshot(&env.vol), before);
}

#[test]
fn t_dismiss_16b_failure_code_strings_match_their_serialization() {
    use mam_core::processing::failure_code::ProcessingFailureCode as C;
    // Arrange / Act / Assert: 목록의 코드 문자열(`as_str`)이 상세 `processingFailures` 의 직렬화와 같다 (프론트 번역 키 공유)
    for c in [
        C::ToolMissing,
        C::Timeout,
        C::Unreadable,
        C::Corrupt,
        C::TooLarge,
        C::Unsupported,
        C::EncodeFailed,
        C::Other,
    ] {
        assert_eq!(serde_json::to_value(c).unwrap(), c.as_str());
    }
}
