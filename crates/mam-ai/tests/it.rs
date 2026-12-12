//! 통합 테스트 단일 바이너리 — 크레이트의 `tests/*.rs` 를 모듈로 모아 실행 파일 1개로 링크한다.
//!
//! 새 `tests/<파일>.rs` 는 아래에 `mod <파일>;` 로 등록한다(`autotests = false` 라 미등록 파일은 조용히 실행되지 않는다 —
//! `T-testreg-01` 가드가 잡는다). 프로세스 격리가 필요한 테스트만 `Cargo.toml` 의 `[[test]]` 예외로 둔다.

// 공용 헬퍼 — 각 테스트 모듈은 `use crate::<이름>;` 로 가져온다
mod common;
#[path = "../../test_registration.rs"]
mod test_registration;

// 테스트 모듈 — 파일 위치는 그대로(tests/<이름>.rs)
mod embed;
mod external_adapters;
mod external_client;
mod external_keys;
mod external_payload;
mod external_support;
mod external_umeta;
mod face;
mod models;
mod stt;
mod stt_detect;
mod stt_job;

// 외부 AI 테스트 모듈은 헬퍼를 `crate::support` 로 가져온다 — 파일은 `external_support` 한 번만 로드한다
use external_support as support;
