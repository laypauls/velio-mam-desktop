//! 통합 테스트 단일 바이너리 — 크레이트의 `tests/*.rs` 를 모듈로 모아 실행 파일 1개로 링크한다.
//!
//! 새 `tests/<파일>.rs` 는 아래에 `mod <파일>;` 로 등록한다(`autotests = false` 라 미등록 파일은 조용히 실행되지 않는다 —
//! `T-testreg-01` 가드가 잡는다). 프로세스 격리가 필요한 테스트만 `Cargo.toml` 의 `[[test]]` 예외로 둔다.

// 공용 헬퍼 — 각 테스트 모듈은 `use crate::<이름>;` 로 가져온다
mod common;
#[path = "common/resilience.rs"]
mod res;
#[path = "../../test_registration.rs"]
mod test_registration;

// 테스트 모듈 — 파일 위치는 그대로(tests/<이름>.rs)
mod analyzers;
mod commit_failure;
mod coordinator;
mod coordinator_collection_order;
mod coordinator_group;
mod coordinator_hidden;
mod coordinator_sync;
mod index_ops;
mod outbox_maintenance;
mod paging;
mod person_filter;
mod rating;
mod rebuild_request;
mod resilience_corruption;
mod resilience_crash;
mod resilience_volume_tags;
mod review_fixes;
mod search_filters;
mod sections;
mod segments_cap;
mod segments_delete;
mod segments_index;
mod segments_recovery;
mod segments_sync;
mod sync_worker;
mod transient_retry;
mod user_fields_filter;
mod user_fields_sync;
