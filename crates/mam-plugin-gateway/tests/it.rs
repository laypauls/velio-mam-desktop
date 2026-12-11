//! 통합 테스트 단일 바이너리 — 크레이트의 `tests/*.rs` 를 모듈로 모아 실행 파일 1개로 링크한다.
//!
//! 새 `tests/<파일>.rs` 는 아래에 `mod <파일>;` 로 등록한다(`autotests = false` 라 미등록 파일은 조용히 실행되지 않는다 —
//! `T-testreg-01` 가드가 잡는다). 프로세스 격리가 필요한 테스트만 `Cargo.toml` 의 `[[test]]` 예외로 둔다.

// 공용 헬퍼 — 각 테스트 모듈은 `use crate::<이름>;` 로 가져온다
mod common;
mod meta_support;
#[path = "../../test_registration.rs"]
mod test_registration;

// 테스트 모듈 — 파일 위치는 그대로(tests/<이름>.rs)
mod assets;
mod deadline;
mod e2e;
mod enrich_touch;
mod kv;
mod kv_meter_race;
mod logs;
mod meta_gw;
mod meta_node;
mod meta_reload;
mod meta_status;
mod perms;
mod record;
mod record_enrich;
mod record_struct_attrs;
mod record_struct_ref;
mod settings_gw;
mod settings_order;
mod settings_secret_keys;
mod struct_gw;
mod tags;
