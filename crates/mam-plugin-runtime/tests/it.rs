//! 통합 테스트 단일 바이너리 — 크레이트의 `tests/*.rs` 를 모듈로 모아 실행 파일 1개로 링크한다.
//!
//! 새 `tests/<파일>.rs` 는 아래에 `mod <파일>;` 로 등록한다(`autotests = false` 라 미등록 파일은 조용히 실행되지 않는다 —
//! `T-testreg-01` 가드가 잡는다). 프로세스 격리가 필요한 테스트만 `Cargo.toml` 의 `[[test]]` 예외로 둔다.

// 공용 헬퍼 — 각 테스트 모듈은 `use crate::<이름>;` 로 가져온다
mod common_integ;
mod common_jobs;
mod common_rt;
mod common_split;
#[path = "../../test_registration.rs"]
mod test_registration;

// 테스트 모듈 — 파일 위치는 그대로(tests/<이름>.rs)
mod bundled;
mod bundled_first_install;
mod consent_perm;
mod enrich_dispatch;
mod enrich_ops;
mod enrich_q6;
mod enrich_runtime;
mod export_sec;
mod install_boot;
mod install_flow;
mod install_inspect;
mod install_sec;
mod install_uninstall;
mod jobs_counts;
mod jobs_exec;
mod jobs_export;
mod jobs_export_overlap;
mod jobs_export_rules;
mod jobs_faults;
mod jobs_feed;
mod jobs_feed_scan;
mod jobs_integration;
mod jobs_outputs;
mod jobs_pause;
mod jobs_race;
mod jobs_requeue;
mod jobs_runall;
mod jobs_scope;
mod jobs_state;
mod jobs_stop;
mod plugin_settings_lifecycle;
mod reprocess;
mod reprocess_install;
mod retired_remove;
mod runtime_run;
mod runtime_scope;
mod sample_exif;
mod sample_series;
mod sample_series_pipeline;
mod split_enrichment;
mod split_enrichment_rules;
mod struct_jobs;
mod struct_provider_cleanup;
mod tmdb_merge;
mod tmdb_plugin_real;
mod worker_isolation;
