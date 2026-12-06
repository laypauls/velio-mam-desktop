//! 통합 테스트 단일 바이너리 — 크레이트의 `tests/*.rs` 를 모듈로 모아 실행 파일 1개로 링크한다.
//!
//! 새 `tests/<파일>.rs` 는 아래에 `mod <파일>;` 로 등록한다(`autotests = false` 라 미등록 파일은 조용히 실행되지 않는다 —
//! `T-testreg-01` 가드가 잡는다). 프로세스 격리가 필요한 테스트만 `Cargo.toml` 의 `[[test]]` 예외로 둔다.

// 공용 헬퍼 — 각 테스트 모듈은 `use crate::<이름>;` 로 가져온다
mod common;
#[path = "../examples/common/legacy_similar.rs"]
mod legacy_similar;
#[path = "common/resilience.rs"]
mod res;
#[path = "../../test_registration.rs"]
mod test_registration;

// 테스트 모듈 — 파일 위치는 그대로(tests/<이름>.rs)
mod active_cache;
mod determinism;
mod embed_busy;
mod embed_store;
mod engine_ops;
mod fusion_candidates;
mod fusion_plan;
mod fusion_rrf;
mod fusion_similar;
mod grouping_swap_concurrency;
mod persist_cost;
mod persist_inplace;
mod persistence;
mod put_floor;
mod raw_rebuild;
mod resilience_index;
mod search_multi;
mod similar_equivalence;
