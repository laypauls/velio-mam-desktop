//! 플러그인 IPC 계약 시험 (T-ipc-plugin-*): 오류 매핑·경로 비노출·DTO 직렬화(공유 fixture)·권한 목록.
//! 분류: Validation (계약) / Business rule (경로·플러그인 텍스트 비노출) / External (IO 실패)
//! fixture `plugin_ipc_fixture.json` 은 프론트 `ipc-plugin.test.ts` 도 읽는다 — 한쪽만 바꾸면 이 시험이 깨진다.

use mam_plugin_runtime::{
    AssetKind, BundledCopyResult, BundledPluginInfo, ChangeReason, CommandInfo, EngineError,
    ExportProviderInfo, ExportResult, InstallChange, InstallError, InstalledSummary, InvokeError,
    LocaleError, ManifestError, MenuItemInfo, Origin, PLUGIN_CHANGED_EVENT, Permission,
    PluginChanged, PluginCommandResult, PluginContributions, PluginEnrichmentInfo, PluginInfo,
    PluginPreview, PluginProviderInfo, PluginScope, PluginStatus, PluginTaskCount, ProviderKind,
    RunAllResult, RunError, STRUCT_CHANGED_EVENT, ScopeTooLarge, StructChanged, StructOpts,
};
use serde_json::{Value, json};

use crate::error::{CommandError, ErrorCode};

fn fixture() -> Value {
    // 도구가 새로 만든 파일은 CRLF 일 수 있다 — 습관대로 정규화
    serde_json::from_str(&include_str!("plugin_ipc_fixture.json").replace("\r\n", "\n"))
        .expect("fixture parses")
}

fn ser<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap()
}

fn tmdb_ref() -> crate::struct_dto::EnrichmentRef {
    crate::struct_dto::EnrichmentRef {
        plugin_id: "app.velio.tmdb".into(),
        source: "tmdb",
    }
}

fn p(perms: &[Permission]) -> Vec<Permission> {
    perms.to_vec()
}

fn info(id: &str) -> PluginInfo {
    PluginInfo {
        id: id.into(),
        version: "1.2.0".into(),
        display_name: "EXIF summary".into(),
        description: Some("Summarizes EXIF data".into()),
        status: PluginStatus::Ok,
        enabled: true,
        unsigned: true,
        permissions: p(&[
            Permission::AssetReadMetadata,
            Permission::KvWrite,
            Permission::TagWrite,
            Permission::ExportWrite,
        ]),
        granted: p(&[Permission::AssetReadMetadata, Permission::KvWrite]),
        commands: vec![CommandInfo {
            id: "summarize".into(),
            title: "Summarize".into(),
        }],
        providers: vec![
            PluginProviderInfo {
                id: "exif".into(),
                title: "EXIF".into(),
                kind: ProviderKind::Metadata,
                asset_kinds: vec![AssetKind::Image],
                file_extension: None,
                structure: None,
                enrichment: None,
            },
            PluginProviderInfo {
                id: "csv".into(),
                title: "CSV export".into(),
                kind: ProviderKind::Export,
                asset_kinds: vec![],
                file_extension: Some("csv".into()),
                structure: None,
                enrichment: None,
            },
            PluginProviderInfo {
                id: "tv".into(),
                title: "TV series".into(),
                kind: ProviderKind::Structure,
                asset_kinds: vec![AssetKind::Video],
                file_extension: None,
                structure: Some(StructOpts {
                    max_depth: 2,
                    min_members: 1,
                    min_confidence: 0.6,
                    uses_siblings: true,
                    shape: Some("series"),
                }),
                enrichment: None,
            },
        ],
        installed_at: 1_700_000_000_000,
        worker_available: true,
        scope: PluginScope::Folders {
            folder_ids: vec![1, 2],
        },
        origin: Origin::Bundled,
        bundled_available: true,
        retired_into: None,
        merge_notice: None,
        order: 100,
    }
}

#[test]
fn t_ipc_plugin_01_every_dto_serializes_to_the_shared_fixture() {
    // Arrange
    let fx = fixture();
    let broken = PluginInfo {
        id: "com.example.gone".into(),
        version: "0.0.0".into(),
        display_name: "com.example.gone".into(),
        description: None,
        status: PluginStatus::Broken,
        enabled: false,
        permissions: vec![],
        granted: vec![],
        commands: vec![],
        providers: vec![],
        worker_available: false,
        scope: PluginScope::All,
        origin: Origin::User,
        bundled_available: false,
        retired_into: None,
        merge_notice: None,
        ..info("com.example.gone")
    };
    let preview = PluginPreview {
        id: "com.example.exif-summary".into(),
        version: "1.3.0".into(),
        display_name: "EXIF summary".into(),
        description: None,
        permissions: p(&[
            Permission::AssetReadMetadata,
            Permission::KvWrite,
            Permission::TagWrite,
        ]),
        commands: vec![CommandInfo {
            id: "summarize".into(),
            title: "Summarize".into(),
        }],
        providers: vec![PluginProviderInfo {
            id: "exif".into(),
            title: "EXIF".into(),
            kind: ProviderKind::Analysis,
            asset_kinds: vec![AssetKind::Image, AssetKind::Video, AssetKind::Audio],
            file_extension: None,
            structure: None,
            enrichment: None,
        }],
        unsigned: true,
        installed: Some(InstalledSummary {
            version: "1.2.0".into(),
            granted: p(&[Permission::AssetReadMetadata, Permission::KvWrite]),
        }),
        change: InstallChange::Upgrade,
        added_permissions: p(&[Permission::TagWrite]),
        has_kept_data: false,
    };
    let contributions = PluginContributions {
        menu_items: vec![
            MenuItemInfo {
                plugin_id: "com.example.exif-summary".into(),
                command_id: "summarize".into(),
                title: "Summarize".into(),
                when: Some("asset.kind == 'image'".into()),
            },
            MenuItemInfo {
                plugin_id: "com.example.exif-summary".into(),
                command_id: "other".into(),
                title: "other".into(),
                when: None,
            },
        ],
        export_providers: vec![ExportProviderInfo {
            plugin_id: "com.example.exif-summary".into(),
            provider_id: "csv".into(),
            title: "CSV export".into(),
            file_extension: "csv".into(),
            asset_kinds: vec![AssetKind::Image],
        }],
    };
    let changed = PluginChanged {
        plugin_id: "com.example.exif-summary".into(),
        reason: ChangeReason::AutoDisabled,
    };

    // Act / Assert
    assert_eq!(ser(&info("com.example.exif-summary")), fx["pluginInfo"]);
    assert_eq!(ser(&broken), fx["pluginInfoBroken"]);
    assert_eq!(ser(&preview), fx["pluginPreview"]);
    assert_eq!(ser(&contributions), fx["pluginContributions"]);
    assert_eq!(
        ser(&PluginCommandResult {
            message: Some("done".into())
        }),
        fx["commandResult"]
    );
    assert_eq!(
        ser(&PluginCommandResult { message: None }),
        fx["commandResultNull"]
    );
    assert_eq!(ser(&RunAllResult { started: true }), fx["runAllResult"]);
    assert_eq!(
        ser(&ExportResult {
            bytes_written: 1234
        }),
        fx["exportResult"]
    );
    assert_eq!(
        ser(&vec![PluginTaskCount {
            plugin_id: "com.example.exif-summary".into(),
            pending: 12,
            failed: 1
        }]),
        fx["taskCounts"]
    );
    assert_eq!(ser(&changed), fx["changedEvent"]);
    assert_eq!(fx["eventName"], PLUGIN_CHANGED_EVENT);
}

#[test]
fn t_ipc_struct_01_struct_changed_event_payload_is_camel_case_and_the_name_is_fixed() {
    // Arrange / Act
    let payload = serde_json::to_value(StructChanged {
        plugin_id: "app.velio.series-mapper".into(),
        provider_id: "tv".into(),
    })
    .unwrap();

    // Assert — 프론트 `STRUCT_CHANGED_EVENT`·`StructChanged` 와 같은 계약 (명세 §7.1)
    assert_eq!(STRUCT_CHANGED_EVENT, "plugin://struct-changed");
    assert_eq!(
        payload,
        json!({ "pluginId": "app.velio.series-mapper", "providerId": "tv" })
    );
}

#[test]
fn t_ipc_plugin_02_permission_list_change_reasons_and_error_codes_match_the_fixture() {
    // Arrange
    let fx = fixture();
    let reasons = [
        ChangeReason::Installed,
        ChangeReason::Upgraded,
        ChangeReason::Uninstalled,
        ChangeReason::Enabled,
        ChangeReason::Disabled,
        ChangeReason::AutoDisabled,
        ChangeReason::PermissionsChanged,
    ];
    let codes = [
        ErrorCode::PluginInvalid,
        ErrorCode::PluginIncompatible,
        ErrorCode::PluginDisabled,
        ErrorCode::PluginPermissionDenied,
        ErrorCode::PluginTimeout,
        ErrorCode::PluginError,
        ErrorCode::PluginConsentRequired,
        ErrorCode::EnrichmentConflict,
    ];

    // Act / Assert
    let perms: Vec<&str> = Permission::ALL.iter().map(|p| p.as_str()).collect();
    assert_eq!(
        json!(perms),
        fx["permissions"],
        "Permission::ALL must equal the TS PluginPermission list"
    );
    assert_eq!(ser(&reasons.to_vec()), fx["changeReasons"]);
    assert_eq!(ser(&codes.to_vec()), fx["errorCodes"]);
}

fn code_of(e: impl Into<CommandError>) -> (ErrorCode, String) {
    let e: CommandError = e.into();
    let v = serde_json::to_value(&e).unwrap();
    (e.code(), v["message"].as_str().unwrap().to_owned())
}

#[test]
fn t_ipc_plugin_03_run_errors_map_to_contract_codes_without_plugin_text() {
    // Arrange: 플러그인이 만든 텍스트(경로 포함)가 실린 오류
    let secret = r"C:\Users\someone\AppData\secret.js: boom";
    let cases: Vec<(RunError, ErrorCode)> = vec![
        (RunError::NotInstalled, ErrorCode::NotFound),
        (RunError::UnknownTarget, ErrorCode::NotFound),
        (RunError::Disabled, ErrorCode::PluginDisabled),
        (
            RunError::Invoke(InvokeError::Disabled),
            ErrorCode::PluginDisabled,
        ),
        (
            RunError::PermissionDenied(Permission::ExportWrite),
            ErrorCode::PluginPermissionDenied,
        ),
        (RunError::Scope(ScopeTooLarge), ErrorCode::InvalidInput),
        (
            RunError::Invoke(InvokeError::Timeout),
            ErrorCode::PluginTimeout,
        ),
        (
            RunError::Invoke(InvokeError::Script(secret.into())),
            ErrorCode::PluginError,
        ),
        (
            RunError::Invoke(InvokeError::Plugin {
                code: "busy".into(),
                message: secret.into(),
            }),
            ErrorCode::PluginError,
        ),
        (
            RunError::Invoke(InvokeError::Start(secret.into())),
            ErrorCode::PluginError,
        ),
        (
            RunError::Invoke(InvokeError::Crashed),
            ErrorCode::PluginError,
        ),
    ];

    // Act / Assert
    for (err, want) in cases {
        let label = format!("{err:?}");
        let (code, message) = code_of(err);
        assert_eq!(code, want, "{label}");
        assert!(
            !message.contains("Users") && !message.contains("secret") && !message.contains("boom"),
            "{label}: {message}"
        );
        if code == ErrorCode::PluginError {
            assert!(
                message.starts_with("plugin.error."),
                "static i18n key expected: {message}"
            );
        }
    }
}

#[test]
fn t_ipc_plugin_04_install_errors_map_to_contract_codes_without_host_paths() {
    // Arrange
    let long_stem = "x".repeat(300);
    let cases: Vec<(InstallError, ErrorCode)> = vec![
        (InstallError::NotAbsolute, ErrorCode::InvalidInput),
        (InstallError::NotADirectory, ErrorCode::InvalidInput),
        (InstallError::OverlapsDataDir, ErrorCode::InvalidInput),
        (InstallError::PreviewMismatch, ErrorCode::InvalidInput),
        (InstallError::UnknownPermission, ErrorCode::InvalidInput),
        (InstallError::InvalidScope, ErrorCode::InvalidInput),
        (
            InstallError::InvalidDest("destination already exists"),
            ErrorCode::InvalidInput,
        ),
        (
            InstallError::ConsentRequired,
            ErrorCode::PluginConsentRequired,
        ),
        (InstallError::ManifestMissing, ErrorCode::PluginInvalid),
        (
            InstallError::Manifest(ManifestError::MissingField { path: "id".into() }),
            ErrorCode::PluginInvalid,
        ),
        (
            InstallError::Manifest(ManifestError::UnsupportedApiVersion { found: "9".into() }),
            ErrorCode::PluginIncompatible,
        ),
        (
            InstallError::Engine(EngineError::Incompatible {
                required: ">=9".into(),
                app: "0.1.0".into(),
            }),
            ErrorCode::PluginIncompatible,
        ),
        (
            InstallError::Locale {
                file_stem: long_stem,
                source: LocaleError::TooLarge,
            },
            ErrorCode::PluginInvalid,
        ),
        (InstallError::MainMissing, ErrorCode::PluginInvalid),
        (InstallError::MainEscapes, ErrorCode::PluginInvalid),
        (InstallError::MainTooLarge, ErrorCode::PluginInvalid),
        (InstallError::MainNotUtf8, ErrorCode::PluginInvalid),
        (InstallError::TooManyLocaleFiles, ErrorCode::PluginInvalid),
        (InstallError::NotInstalled, ErrorCode::NotFound),
        (InstallError::Busy, ErrorCode::Busy),
        (
            InstallError::Io(std::io::Error::other(r"C:\Users\someone\src\plugin")),
            ErrorCode::Io,
        ),
        (
            InstallError::Io(std::io::Error::from(std::io::ErrorKind::StorageFull)),
            ErrorCode::DiskFull,
        ),
        (
            InstallError::Io(std::io::Error::from_raw_os_error(112)),
            ErrorCode::DiskFull,
        ),
    ];

    // Act / Assert
    for (err, want) in cases {
        let label: String = format!("{err:?}").chars().take(60).collect();
        let (code, message) = code_of(err);
        assert_eq!(code, want, "{label}");
        assert!(
            !message.contains("Users") && !message.contains(":\\"),
            "{label}: {message}"
        );
        assert!(message.chars().count() < 400, "{label}: message too long");
    }
}

#[test]
fn t_ipc_plugin_05_db_errors_use_the_existing_pool_mapping() {
    // Arrange / Act
    let (code, _) = code_of(InstallError::Db(mam_db::PoolError::WriterGone));

    // Assert
    assert_eq!(code, ErrorCode::Internal);
}

#[test]
fn t_pscope_40_plugin_scope_wire_format_round_trips_and_rejects_unknown_modes() {
    // Arrange: 프론트가 보내는 인자 모양 (`plugin_set_scope` 의 `scope`)
    let all = json!({ "mode": "all" });
    let folders = json!({ "mode": "folders", "folderIds": [3, 5] });

    // Act
    let parsed_all: PluginScope = serde_json::from_value(all.clone()).unwrap();
    let parsed_folders: PluginScope = serde_json::from_value(folders.clone()).unwrap();

    // Assert: 양방향 동일 + 잘못된 모양은 command 경계에서 역직렬화 오류
    assert_eq!(parsed_all, PluginScope::All);
    assert_eq!(
        parsed_folders,
        PluginScope::Folders {
            folder_ids: vec![3, 5]
        }
    );
    assert_eq!(ser(&parsed_all), all);
    assert_eq!(ser(&parsed_folders), folders);
    for bad in [
        json!({ "mode": "everything" }),
        json!({ "mode": "folders" }),
        json!({ "mode": "folders", "folderIds": ["x"] }),
        json!({ "folderIds": [1] }),
    ] {
        assert!(
            serde_json::from_value::<PluginScope>(bad.clone()).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn t_pscope_41_set_scope_errors_map_to_not_found_and_invalid_input_without_paths() {
    // Arrange / Act
    let (invalid, invalid_msg) = code_of(InstallError::InvalidScope);
    let (missing, _) = code_of(InstallError::NotInstalled);
    let (busy, _) = code_of(InstallError::Busy);

    // Assert
    assert_eq!(invalid, ErrorCode::InvalidInput);
    assert_eq!(invalid_msg, "invalid plugin scope");
    assert_eq!(missing, ErrorCode::NotFound);
    assert_eq!(busy, ErrorCode::Busy);
}

#[test]
fn t_ipc_struct_02_bundled_dtos_serialize_to_the_shared_fixture() {
    // Arrange
    let fx = fixture();
    let listed = |installed: bool, removed: bool| BundledPluginInfo {
        id: "app.velio.series-mapper".into(),
        version: "1.0.0".into(),
        display_name: "Series mapper".into(),
        installed,
        removed,
    };

    // Act / Assert
    assert_eq!(ser(&listed(true, false)), fx["bundledPluginInfo"]);
    assert_eq!(ser(&listed(false, true)), fx["bundledPluginInfoRemoved"]);
    assert_eq!(
        ser(&BundledCopyResult {
            path: "D:/Work/series-mapper".into()
        }),
        fx["bundledCopyResult"]
    );
    assert_eq!(ser(&Origin::Bundled), "bundled");
    assert_eq!(ser(&Origin::User), "user");
    assert_eq!(fx["pluginInfo"]["origin"], "bundled");
    assert_eq!(fx["pluginInfoBroken"]["bundledAvailable"], false);
}

#[test]
fn t_ipc_enrich_conflict_maps_to_the_enrichment_conflict_code() {
    // Arrange / Act
    let (code, message) = code_of(InstallError::EnrichmentConflict);

    // Assert — 전용 코드 (프론트가 문자열로 전용 문구를 고른다), 다른 플러그인 id·경로를 싣지 않는다
    assert_eq!(ser(&code), "enrichment_conflict");
    assert_ne!(ser(&code), ser(&ErrorCode::PluginConsentRequired));
    assert!(!message.contains('\\') && !message.contains('/'));
}

#[test]
fn t_ipc_struct_03_consent_required_has_its_own_code_distinct_from_the_ai_consent_code() {
    // Arrange / Act
    let (code, message) = code_of(InstallError::ConsentRequired);

    // Assert
    assert_eq!(ser(&code), "plugin_consent_required");
    assert_ne!(ser(&code), ser(&ErrorCode::ConsentRequired));
    assert!(!message.contains("Users"));
    // 복사본 거부 메시지는 계약 상수 그대로 전달된다 (프론트가 문자열로 전용 문구를 고른다)
    for m in [
        mam_plugin_runtime::install::bundled_copy::MSG_OVERLAPS_MANAGED,
        mam_plugin_runtime::install::bundled_copy::MSG_OVERLAPS_DATA,
        mam_plugin_runtime::install::bundled_copy::MSG_EXISTS,
        mam_plugin_runtime::install::bundled_copy::MSG_BAD_DEST,
    ] {
        let (code, message) = code_of(InstallError::InvalidDest(m));
        assert_eq!((code, message.as_str()), (ErrorCode::InvalidInput, m));
    }
}

// ── 구성 보기 계약 (T-ipc-struct-04..06) ──────────────────────────────────────────────

fn path_entries(items: &[(i64, &str)]) -> Vec<mam_core::plugin_struct::PathEntry> {
    items
        .iter()
        .map(|(node_id, title)| mam_core::plugin_struct::PathEntry {
            node_id: *node_id,
            title: (*title).into(),
        })
        .collect()
}

fn node_info(
    node_id: i64,
    title: &str,
    depth: i64,
    count: i64,
    has_children: bool,
    merged: bool,
) -> mam_core::plugin_struct::NodeInfo {
    mam_core::plugin_struct::NodeInfo {
        node_id,
        title: title.into(),
        depth,
        count,
        has_children,
        merged,
    }
}

#[test]
fn t_ipc_struct_04_tree_node_children_and_path_dtos_serialize_to_the_shared_fixture() {
    // Arrange
    let fx = fixture();
    let tree = crate::struct_api::StructTreeInfo {
        plugin_id: "app.velio.series-mapper".into(),
        provider_id: "tv".into(),
        title: "TV series".into(),
        plugin_name: "Series mapper".into(),
        max_depth: 2,
        classified: 120,
        unclassified: 4,
        review: 3,
        unprocessed: 0,
        root_count: 18,
        excluded_by: vec![crate::struct_api::StructExcludedBy {
            provider_id: "movies".into(),
            title: "Movie series".into(),
        }],
        enrichments: vec![],
    };
    let page = mam_core::plugin_struct::ChildrenPage {
        items: vec![
            node_info(12, "Season 1", 2, 7, false, false),
            node_info(13, "Season 2", 2, 13, false, true),
        ],
        next_cursor: Some("c1:2".into()),
    };
    let last = mam_core::plugin_struct::ChildrenPage {
        items: vec![],
        next_cursor: None,
    };
    let path = mam_core::plugin_struct::NodePath {
        path: path_entries(&[(11, "Breaking Bad"), (12, "Season 1")]),
        count: 7,
    };

    // Act / Assert
    assert_eq!(ser(&tree), fx["structTreeInfo"]);
    assert_eq!(
        ser(&node_info(11, "Breaking Bad", 1, 62, true, false)),
        fx["structNodeInfo"]
    );
    assert_eq!(ser(&page), fx["structChildrenPage"]);
    assert_eq!(ser(&last), fx["structChildrenPageLast"]);
    assert_eq!(ser(&path), fx["structNodePath"]);
}

#[test]
fn t_ipc_struct_04b_group_series_dtos_serialize_to_the_shared_fixture() {
    // 분류: Happy — 시리즈 카드·페이지·구간 (Rust <-> TS 동시 변경). 프론트 쪽 가드는 `T-ui-ipc-struct-*`
    // Arrange
    use crate::struct_dto::{StructSeriesItem, StructSeriesPage};
    use mam_core::query::{IndexKind, IndexSection, SearchIndex};
    let fx = fixture();
    let item = StructSeriesItem {
        plugin_id: "app.velio.series-mapper".into(),
        provider_id: "series".into(),
        node_id: 11,
        title: "Breaking Bad".into(),
        count: 62,
        cover_asset_id: Some(501),
        enrichments: vec![tmdb_ref()],
    };
    let plain = StructSeriesItem {
        plugin_id: "app.velio.series-mapper".into(),
        provider_id: "tv".into(),
        node_id: 14,
        title: "나의 아저씨".into(),
        count: 16,
        cover_asset_id: None,
        enrichments: vec![],
    };
    let page = StructSeriesPage {
        items: vec![item.clone()],
        next_cursor: Some("sr1:1".into()),
        total: 48,
    };
    let last = StructSeriesPage {
        items: vec![],
        next_cursor: None,
        total: 0,
    };
    let section = |key: &str, count| IndexSection {
        key: key.into(),
        label: None,
        count,
    };
    let index = SearchIndex {
        total: 48,
        generation: 123_456_789,
        kind: IndexKind::Initial,
        sections: vec![section("b", 40), section("ㄴ", 8)],
    };

    // Act / Assert
    assert_eq!(ser(&item), fx["structSeriesItem"]);
    assert_eq!(ser(&plain), fx["structSeriesItemPlain"]);
    assert_eq!(ser(&page), fx["structSeriesPage"]);
    assert_eq!(ser(&last), fx["structSeriesPageLast"]);
    assert_eq!(ser(&index), fx["structSeriesIndex"]);
}

#[test]
fn t_ipc_enrich_01_enrichment_provider_shape_and_enrichments_serialize_to_the_shared_fixture() {
    // 분류: Validation(계약) — 보강 provider·구성 shape·트리/카드의 enrichments 가 공유 fixture 와 같다 (TS 쪽은 T-ui-ipc-enrich-01)
    // Arrange
    let fx = fixture();
    let ext = PluginInfo {
        id: "app.velio.tmdb".into(),
        version: "1.0.0".into(),
        display_name: "TMDB metadata".into(),
        description: None,
        permissions: p(&[Permission::MetaTmdb]),
        granted: p(&[Permission::MetaTmdb]),
        commands: vec![],
        scope: PluginScope::All,
        providers: vec![PluginProviderInfo {
            id: "tmdb".into(),
            title: "TMDB".into(),
            kind: ProviderKind::Enrichment,
            asset_kinds: vec![],
            file_extension: None,
            structure: None,
            enrichment: Some(PluginEnrichmentInfo {
                target_shape: "series",
                source: "tmdb",
            }),
        }],
        order: 200,
        ..info("app.velio.tmdb")
    };
    let tree = crate::struct_api::StructTreeInfo {
        plugin_id: "app.velio.series-mapper".into(),
        provider_id: "series".into(),
        title: "Series".into(),
        plugin_name: "Series mapper".into(),
        max_depth: 2,
        classified: 80,
        unclassified: 0,
        review: 5,
        unprocessed: 0,
        root_count: 9,
        excluded_by: vec![],
        enrichments: vec![tmdb_ref()],
    };

    // Act / Assert
    assert_eq!(ser(&ext), fx["pluginInfoExtension"]);
    assert_eq!(ser(&tree), fx["structTreeInfoTmdb"]);
    assert!(
        ser(&tree).get("metaSource").is_none(),
        "metaSource 는 계약에서 사라졌다"
    );
    assert_eq!(
        ser(&info("x"))["providers"][2]["structure"]["shape"],
        "series"
    );
}

#[test]
fn t_ipc_struct_05_match_asset_info_merge_updated_and_event_dtos_match_the_fixture() {
    // Arrange
    let fx = fixture();
    let found = mam_core::plugin_struct::NodeMatch {
        info: node_info(12, "Season 1", 2, 7, false, true),
        path: path_entries(&[(11, "Breaking Bad"), (12, "Season 1")]),
    };
    let review = mam_core::plugin_struct::AssetStructInfo {
        asset_id: 501,
        label: Some("S01E03".into()),
        overridden: false,
        suggestion: Some(path_entries(&[(11, "Breaking Bad"), (12, "Season 1")])),
    };
    let plain = mam_core::plugin_struct::AssetStructInfo {
        asset_id: 502,
        label: None,
        overridden: true,
        suggestion: None,
    };

    // Act / Assert
    assert_eq!(
        ser(&found),
        fx["structNodeMatch"],
        "NodeMatch flattens NodeInfo"
    );
    assert_eq!(ser(&review), fx["structAssetInfo"]);
    assert_eq!(ser(&plain), fx["structAssetInfoPlain"]);
    assert_eq!(
        ser(&crate::struct_api::StructMergeInfo {
            node_id: 30,
            title: "Breaking Bad (2008)".into()
        }),
        fx["structMergeInfo"]
    );
    assert_eq!(
        ser(&crate::struct_api::StructUpdated { updated: 3 }),
        fx["structUpdated"]
    );
    assert_eq!(
        ser(&StructChanged {
            plugin_id: "app.velio.series-mapper".into(),
            provider_id: "tv".into()
        }),
        fx["structChanged"]
    );
    assert_eq!(STRUCT_CHANGED_EVENT, fx["structEventName"]);
}

#[test]
fn t_ipc_struct_06_search_filters_accept_the_ts_struct_node_shapes_and_reject_unknown_ones() {
    // Arrange: 프론트가 보내는 모양 — 노드 id(숫자) 또는 "unclassified"/"review"
    use mam_core::query::{SearchFilters, StructNodeSel, StructVirtualNode};
    let base = ser(&SearchFilters {
        media_types: vec![],
        include_offline: true,
        include_missing: false,
        captured_from: None,
        captured_to: None,
        size_min: None,
        size_max: None,
        duration_min_ms: None,
        duration_max_ms: None,
        folder: None,
        favorites_only: false,
        collection_id: None,
        tag_ids: vec![],
        person_ids: vec![],
        rating_min: None,
        rating_max: None,
        user_fields: vec![],
        struct_node: None,
        group_id: None,
    });
    assert!(
        base.get("structNode").is_none(),
        "absent when not used (old saved searches stay equal)"
    );
    let with = |node: Value| {
        let mut v = base.clone();
        v["structNode"] = json!({"pluginId": "p", "providerId": "v", "node": node});
        serde_json::from_value::<SearchFilters>(v)
    };

    // Act
    let numeric = with(json!(11)).unwrap();
    let unclassified = with(json!("unclassified")).unwrap();
    let review = with(json!("review")).unwrap();

    // Assert
    assert_eq!(numeric.struct_node.unwrap().node, StructNodeSel::Node(11));
    assert_eq!(
        unclassified.struct_node.unwrap().node,
        StructNodeSel::Virtual(StructVirtualNode::Unclassified)
    );
    assert_eq!(
        review.struct_node.unwrap().node,
        StructNodeSel::Virtual(StructVirtualNode::Review)
    );
    assert!(with(json!("bogus")).is_err());
    assert!(with(json!(null)).is_err());
    assert_eq!(
        ser(&mam_core::query::SortField::StructOrder),
        "structOrder",
        "sort field wire name"
    );
}

#[test]
fn t_ipc_struct_07_the_removed_singles_node_selector_is_rejected_and_the_tree_info_has_no_singles_keys()
 {
    // 분류: Validation — 단독 묶음 제거 계약 (Rust <-> TS 동시 변경)
    // Arrange
    use mam_core::query::{SearchFilters, StructNodeSel, StructVirtualNode};
    let fx = fixture();
    let filters = |node: Value| {
        serde_json::from_value::<SearchFilters>(json!({
            "mediaTypes": [], "includeOffline": true, "includeMissing": false, "favoritesOnly": false, "tagIds": [],
            "structNode": {"pluginId": "p", "providerId": "v", "node": node}
        }))
    };
    let tree = fx["structTreeInfo"].as_object().unwrap();

    // Act / Assert
    assert!(filters(json!("singles")).is_err(), "removed virtual node");
    assert!(filters(json!("Singles")).is_err());
    assert_eq!(
        filters(json!("unclassified"))
            .unwrap()
            .struct_node
            .unwrap()
            .node,
        StructNodeSel::Virtual(StructVirtualNode::Unclassified)
    );
    assert!(!tree.contains_key("singles") && !tree.contains_key("singlesTitle"));
    assert!(tree.contains_key("excludedBy"));
}

#[test]
fn t_ipc_psettings_01_settings_dtos_serialize_to_the_shared_fixture() {
    // Arrange
    use crate::plugin_settings_dto::{
        IssueKindDto, OpenAction, PluginSettingsIssue, PluginSettingsOpenResult,
        PluginSettingsStatus, SecretStateDto,
    };
    let fx = fixture();
    let path = r"D:\MAMData\plugin-data\app.velio.series-mapper\settings.json";
    let status = PluginSettingsStatus {
        declared: true,
        path: Some(path.into()),
        exists: true,
        error: Some(PluginSettingsIssue {
            kind: IssueKindDto::Syntax,
            line: Some(12),
            column: Some(5),
        }),
        unknown_keys: vec!["minConfidenc".into()],
        invalid_keys: vec!["extraNoise".into()],
        secrets: [("tmdbApiKey".to_owned(), SecretStateDto::Set)].into(),
        modified_at: Some(1_764_900_000_000),
        changed_since_last_run: true,
    };
    let undeclared = PluginSettingsStatus {
        declared: false,
        path: None,
        exists: false,
        error: None,
        unknown_keys: vec![],
        invalid_keys: vec![],
        secrets: Default::default(),
        modified_at: None,
        changed_since_last_run: false,
    };
    let open = |action| PluginSettingsOpenResult {
        action,
        path: path.into(),
    };

    // Act / Assert: 키 집합·camelCase·값이 공유 픽스처와 같다
    assert_eq!(ser(&status), fx["pluginSettingsStatus"]);
    assert_eq!(ser(&undeclared), fx["pluginSettingsStatusUndeclared"]);
    assert_eq!(
        ser(&open(OpenAction::Opened)),
        fx["pluginSettingsOpenResult"]
    );
    assert_eq!(
        ser(&open(OpenAction::Revealed)),
        fx["pluginSettingsOpenResultRevealed"]
    );
    let kinds: Vec<Value> = [
        IssueKindDto::Syntax,
        IssueKindDto::TooLarge,
        IssueKindDto::NotObject,
        IssueKindDto::NotUtf8,
        IssueKindDto::Unreadable,
    ]
    .iter()
    .map(ser)
    .collect();
    assert_eq!(Value::Array(kinds), fx["pluginSettingsIssueKinds"]);
    assert_eq!(ser(&SecretStateDto::Empty), json!("empty"));
}

// 분류: Validation(계약 — `order` 는 camelCase 정수로 직렬화되고 공유 fixture 와 같다) / Boundary(Broken 은 기본 100)
#[test]
fn t_ipc_order_01_plugin_info_order_serializes_as_order_and_matches_the_fixture() {
    // Arrange
    let fx = fixture();
    let plain = info("com.example.exif-summary");
    let ext = PluginInfo {
        order: 200,
        ..info("app.velio.tmdb")
    };
    let broken = PluginInfo {
        status: PluginStatus::Broken,
        ..info("com.example.gone")
    };

    // Act
    let (a, b, c) = (ser(&plain), ser(&ext), ser(&broken));

    // Assert
    assert_eq!(a["order"], json!(100));
    assert_eq!(b["order"], json!(200));
    assert_eq!(c["order"], json!(100));
    assert_eq!(a["order"], fx["pluginInfo"]["order"]);
    assert_eq!(b["order"], fx["pluginInfoExtension"]["order"]);
    assert_eq!(c["order"], fx["pluginInfoBroken"]["order"]);
}

// 분류: Validation(계약 — 은퇴·이관 안내 필드는 camelCase 로 직렬화, 값이 없으면 null) / Business rule(안내는 links 만 싣는다)
#[test]
fn t_ipc_plugin_merge_01_retired_into_and_merge_notice_serialize_camel_case() {
    // Arrange
    let retired = PluginInfo {
        retired_into: Some("app.velio.series-mapper".into()),
        ..info("app.velio.tmdb-mapper")
    };
    let notice = PluginInfo {
        merge_notice: Some(mam_plugin_runtime::MergeNotice { links: 37 }),
        ..info("app.velio.series-mapper")
    };

    // Act
    let (a, b) = (ser(&retired), ser(&notice));

    // Assert
    assert_eq!(a["retiredInto"], "app.velio.series-mapper");
    assert_eq!(a["mergeNotice"], Value::Null);
    assert_eq!(b["retiredInto"], Value::Null);
    assert_eq!(b["mergeNotice"], json!({ "links": 37 }));
}
