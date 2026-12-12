#![recursion_limit = "256"] // 계약 JSON 리터럴이 커서 json! 기본 재귀 한도(128)를 넘는다
//! 통합 테스트 단일 바이너리 — 크레이트의 `tests/*.rs` 를 모듈로 모아 실행 파일 1개로 링크한다.
//!
//! 새 `tests/<파일>.rs` 는 아래에 `mod <파일>;` 로 등록한다(`autotests = false` 라 미등록 파일은 조용히 실행되지 않는다 —
//! `T-testreg-01` 가드가 잡는다). 프로세스 격리가 필요한 테스트만 `Cargo.toml` 의 `[[test]]` 예외로 둔다.

// 공용 헬퍼 — 각 테스트 모듈은 `use crate::<이름>;` 로 가져온다
mod common;
mod scene_support;
#[path = "../../test_registration.rs"]
mod test_registration;
mod tmdb_support;

// 테스트 모듈 — 파일 위치는 그대로(tests/<이름>.rs)
mod ai_task_origin_migration;
mod ai_task_wait_since_migration;
mod ai_usage_auth_mode;
mod asset_rating_migration;
mod asset_title_migration;
mod backup_inspect;
mod collection_position_migration;
mod custom_metadata_migration;
mod drop_saved_searches_migration;
mod edge_sig_migration;
mod enrich_db;
mod enrich_eqp;
mod enrich_links;
mod enrich_migration;
mod enrich_purge;
mod enrich_split;
mod enrich_waiters;
mod faces_migration;
mod folder_change_detection_migration;
mod folder_hidden_migration;
mod folder_resume_enabled_migration;
mod hash_failed_index_migration;
mod ignored_volumes;
mod ingest_schema;
mod job_pause;
mod library_groups_schema;
mod migrate_apply;
mod migrate_fk;
mod migrate_guards;
mod nextest_slow_group;
mod play_ranges_migration;
mod plugin_images;
mod plugin_kv;
mod plugin_registry;
mod plugin_reprocess;
mod plugin_scope;
mod plugin_settings;
mod plugin_struct;
mod plugin_struct_change;
mod plugin_struct_edits;
mod plugin_struct_eqp;
mod plugin_struct_provider_purge;
mod plugin_tasks_eqp;
mod plugin_tasks_rules;
mod plugins_eqp;
mod plugins_migration;
mod pool;
mod pool_deadline;
mod processing_schema;
mod query_plans;
mod restore_backup;
mod scene_cuts_codec;
mod scene_cuts_edit;
mod scene_cuts_jobs;
mod scene_cuts_migration;
mod scene_cuts_origin;
mod scene_cuts_plans;
mod schema_constraints;
mod schema_integrity;
mod schema_rules;
mod settings_backup;
mod settings_close_viewer;
mod settings_controls_overlay;
mod settings_gallery_card;
mod settings_language;
mod settings_original_actions;
mod settings_play_ranges;
mod settings_player_volume;
mod settings_resume;
mod settings_scan_cap;
mod settings_scene;
mod settings_scene_search;
mod settings_step_layout;
mod settings_subtitle;
mod settings_theme;
mod settings_view_options;
mod settings_viewer_placement;
mod tmdb_backup;
mod tmdb_eqp;
mod tmdb_merge;
mod tmdb_purge;
mod tmdb_queries;
mod tmdb_requests;
mod tmdb_schema;
mod tmdb_split;
mod user_data_schema;
