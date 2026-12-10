//! 업그레이드로 manifest 에서 사라진 구성(structure) provider 의 파생 데이터 정리 (T-pcleanup-01 ~ 04) — series-mapper 1.x(`tv`·`movies`) -> 2.0.0(`series`).
//! 실제 SQLite·실제 설치 경로·실제 QuickJS 워커. 이전 버전은 번들 폴더를 임시 폴더로 복사해 manifest 만 1.x 모양으로 바꾼 것이다.
//!
//! 분류: Happy(정리·재처리·그룹 트리) / Business rule(레지스트리 행 보존·다른 플러그인 불변·선언된 구성 보존·같은 ref 재사용) /
//! External(정리 실패 -> 설치 롤백) / Concurrency(캐시된 집계가 사라진 구성의 낡은 값을 주지 않음).
//! 원본 보호: 번들 폴더 불변. 전체 시험 생략 — 사용자 지시.

use crate::common_integ::Integ;
use crate::common_rt::{EN, FixedClock, T0, snapshot};
use crate::sample_series::{ID, bundle_dir, perms};
use crate::sample_series_pipeline::{
    add_files, add_folder, file, install_bundle, visible_titles, wait_all_done,
};

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use mam_core::SharedClock;
use mam_core::library_groups::LibraryGroups;
use mam_core::plugin_struct::{Census, StructParams, StructScope, StructService};

const OTHER: &str = "com.example.other";
const TABLES: [&str; 4] = [
    "plugin_struct_members",
    "plugin_struct_overrides",
    "plugin_struct_remaps",
    "plugin_struct_nodes",
];

/// 번들 사본의 manifest 를 `providers` 로 바꿔 `version` 으로 만든 패키지 폴더
fn package(it: &Integ, name: &str, version: &str, providers: &[&str]) -> PathBuf {
    let dir = it.rt.src_root.join(name);
    fs::create_dir_all(dir.join("l10n")).unwrap();
    for f in ["main.js", "settings.json"] {
        fs::copy(bundle_dir().join(f), dir.join(f)).unwrap();
    }
    let structure: Vec<String> = providers
        .iter()
        .map(|p| {
            format!(
                r#"{{ "id": "{p}", "title": "provider.{p}", "assetKinds": ["video"], "maxDepth": 2, "minMembers": 1, "usesSiblings": true }}"#
            )
        })
        .collect();
    let events: Vec<String> = providers
        .iter()
        .map(|p| format!(r#""onProvider:{p}""#))
        .collect();
    let titles: Vec<String> = providers
        .iter()
        .map(|p| format!(r#""provider.{p}": "{p}""#))
        .collect();
    fs::write(
        dir.join("plugin.json"),
        format!(
            r#"{{ "apiVersion": 1, "id": "{ID}", "version": "{version}", "engines": {{ "mam": ">=0.1.1" }}, "main": "main.js",
  "settings": "settings.json", "displayName": "plugin.name", "description": "plugin.description",
  "permissions": ["asset.read.metadata", "asset.read.location"], "activationEvents": [{}],
  "contributes": {{ "providers": {{ "structure": [{}] }} }} }}"#,
            events.join(", "),
            structure.join(", ")
        ),
    )
    .unwrap();
    for lang in ["ko", "en"] {
        fs::write(
            dir.join("l10n").join(format!("{lang}.json")),
            format!(
                r#"{{ "plugin.name": "n", "plugin.description": "d", {} }}"#,
                titles.join(", ")
            ),
        )
        .unwrap();
    }
    dir
}

fn install(it: &Integ, dir: &Path, version: &str) -> Result<(), mam_plugin_runtime::InstallError> {
    it.rt.rt.install(dir, ID, version, perms(), EN).map(|_| ())
}

fn provider_refs(it: &Integ, plugin: &str) -> BTreeMap<String, i64> {
    let plugin = plugin.to_owned();
    it.rt
        .pool
        .read(move |c| {
            let mut st = c.prepare(
                "SELECT v.name, v.provider_ref FROM plugin_providers v JOIN plugins p USING (plugin_ref) WHERE p.plugin_id = ?1",
            )?;
            let rows = st.query_map([plugin], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<Result<BTreeMap<_, _>, _>>()?)
        })
        .unwrap()
}

/// 구성 `name` 의 파생 데이터 행 수 합 (소속·수정·재매핑·노드·세대)
fn struct_rows(it: &Integ, plugin: &str, name: &str) -> i64 {
    let mut n = it.count(&format!(
        "SELECT COUNT(*) FROM plugin_struct_gens g JOIN plugin_providers v USING (plugin_ref, provider_ref) JOIN plugins p USING (plugin_ref)
         WHERE p.plugin_id = '{plugin}' AND v.name = '{name}'"
    ));
    for t in TABLES {
        n += it.count(&format!(
            "SELECT COUNT(*) FROM {t} x JOIN plugin_providers v USING (plugin_ref, provider_ref) JOIN plugins p USING (plugin_ref)
             WHERE p.plugin_id = '{plugin}' AND v.name = '{name}'"
        ));
    }
    n
}

/// 플러그인·구성 레지스트리 행과 구성 데이터를 직접 심는다 — 이전 버전이 처리한 결과 한 벌
/// (노드 2단 + 다른 노드 1개, 자산별 소속, 수정 1건, 재매핑 1건, 세대)
fn seed(it: &Integ, plugin: &str, provider: &str, assets: &[i64]) {
    it.rt.exec(&format!(
        "INSERT OR IGNORE INTO plugins (plugin_id) VALUES ('{plugin}');
         INSERT OR IGNORE INTO plugin_providers (plugin_ref, name) SELECT plugin_ref, '{provider}' FROM plugins WHERE plugin_id = '{plugin}';"
    ));
    let sel = format!(
        "SELECT p.plugin_ref, v.provider_ref FROM plugins p JOIN plugin_providers v USING (plugin_ref) WHERE p.plugin_id = '{plugin}' AND v.name = '{provider}'"
    );
    it.rt.exec(&format!(
        "INSERT INTO plugin_struct_nodes (plugin_ref, provider_ref, parent_id, depth, key_path, title, sort_key, updated_at)
           SELECT r.plugin_ref, r.provider_ref, NULL, 1, 'show', 'Show', NULL, 1 FROM ({sel}) r;
         INSERT INTO plugin_struct_nodes (plugin_ref, provider_ref, parent_id, depth, key_path, title, sort_key, updated_at)
           SELECT r.plugin_ref, r.provider_ref, NULL, 1, 'other', 'Other', NULL, 1 FROM ({sel}) r;
         INSERT INTO plugin_struct_nodes (plugin_ref, provider_ref, parent_id, depth, key_path, title, sort_key, updated_at)
           SELECT r.plugin_ref, r.provider_ref, (SELECT node_id FROM plugin_struct_nodes WHERE key_path = 'show' AND provider_ref = r.provider_ref), 2,
                  'show' || char(31) || 's01', 'Season 1', '0001', 1 FROM ({sel}) r;
         INSERT INTO plugin_struct_remaps (from_node_id, to_node_id, origin_from, orig_to, plugin_ref, provider_ref, created_at)
           SELECT (SELECT node_id FROM plugin_struct_nodes WHERE key_path = 'show' AND provider_ref = r.provider_ref),
                  (SELECT node_id FROM plugin_struct_nodes WHERE key_path = 'other' AND provider_ref = r.provider_ref),
                  (SELECT node_id FROM plugin_struct_nodes WHERE key_path = 'show' AND provider_ref = r.provider_ref),
                  (SELECT node_id FROM plugin_struct_nodes WHERE key_path = 'other' AND provider_ref = r.provider_ref),
                  r.plugin_ref, r.provider_ref, 1 FROM ({sel}) r;
         INSERT INTO plugin_struct_gens (plugin_ref, provider_ref, generation) SELECT r.plugin_ref, r.provider_ref, 7 FROM ({sel}) r;"
    ));
    for (i, a) in assets.iter().enumerate() {
        it.rt.exec(&format!(
            "INSERT INTO plugin_struct_members (plugin_ref, provider_ref, asset_id, node_id, sort_key, label, confidence, updated_at)
               SELECT r.plugin_ref, r.provider_ref, {a},
                      (SELECT node_id FROM plugin_struct_nodes WHERE key_path = 'show' || char(31) || 's01' AND provider_ref = r.provider_ref), '{i:010}', 'E{i}', 0.9, 1
               FROM ({sel}) r;"
        ));
    }
    it.rt.exec(&format!(
        "INSERT INTO plugin_struct_overrides (plugin_ref, provider_ref, asset_id, node_id, updated_at)
           SELECT r.plugin_ref, r.provider_ref, {}, NULL, 1 FROM ({sel}) r;",
        assets[0]
    ));
}

fn census(svc: &StructService, plugin: &str, provider: &str) -> Census {
    let params = StructParams {
        asset_kinds: vec!["video".into()],
        min_members: 1,
        min_confidence: 0.6,
        exclude_by: vec![],
    };
    (*svc.census(plugin, provider, &params).unwrap()).clone()
}

fn svc(it: &Integ) -> StructService {
    let clock: SharedClock = Arc::new(FixedClock(T0));
    StructService::new(Arc::clone(&it.rt.pool), clock)
}

/// 이전 버전(`tv`·`movies`)이 처리한 라이브러리 — 관리 폴더 `Library` 에 영상 3편(회차 2·영화 1)
fn old_library(it: &Integ) -> Vec<i64> {
    add_folder(it, "Library", false);
    let ids = add_files(
        it,
        vec![
            file(
                "Library/Breaking Bad/Season 01/Breaking.Bad.S01E01.mkv",
                500_000_000,
            ),
            file(
                "Library/Breaking Bad/Season 01/Breaking.Bad.S01E02.mkv",
                500_000_000,
            ),
            file(
                "Library/Solo Film (2005)/Solo Film (2005).mkv",
                1_500_000_000,
            ),
        ],
    );
    let old = package(it, "series-old", "1.0.4", &["tv", "movies"]);
    install(it, &old, "1.0.4").expect("install the 1.x package");
    seed(it, ID, "tv", &ids[..2]);
    seed(it, ID, "movies", &ids[2..]);
    ids
}

#[test]
fn t_pcleanup_01_upgrade_to_series_removes_old_struct_rows_keeps_registry_and_other_plugins_and_reprocesses_into_series()
 {
    // Arrange — 1.x 가 처리한 결과(tv·movies) + 다른 플러그인의 같은 이름 구성 `tv` + 번들 폴더 원본 스냅샷
    let it = Integ::new();
    let before = snapshot(&bundle_dir());
    let ids = old_library(&it);
    seed(&it, OTHER, "tv", &ids[..1]);
    let refs_before = provider_refs(&it, ID);
    assert_eq!(
        refs_before.keys().cloned().collect::<Vec<_>>(),
        ["movies", "tv"]
    );
    let (tv_rows, movies_rows, other_rows) = (
        struct_rows(&it, ID, "tv"),
        struct_rows(&it, ID, "movies"),
        struct_rows(&it, OTHER, "tv"),
    );
    assert!(
        tv_rows >= 6 && movies_rows >= 6 && other_rows >= 6,
        "{tv_rows} {movies_rows} {other_rows}"
    );
    // 집계 캐시에 낡은 값을 만들어 둔다 — 정리 뒤에도 같은 서비스가 낡은 값을 주면 안 된다
    let svc = svc(&it);
    // (수정으로 "구성에서 제외"한 첫 자산은 세지 않는다 -> tv 2편 중 1편)
    assert_eq!(census(&svc, ID, "tv").classified, 1);

    // Act — 2.0.0(`series`) 업그레이드
    install_bundle(&it);

    // Assert — tv·movies 파생 데이터 0행, 레지스트리 행(같은 ref)은 그대로, 다른 플러그인 데이터는 불변
    assert_eq!(struct_rows(&it, ID, "tv"), 0);
    assert_eq!(struct_rows(&it, ID, "movies"), 0);
    assert_eq!(
        struct_rows(&it, OTHER, "tv"),
        other_rows,
        "다른 플러그인의 구성은 건드리지 않는다"
    );
    assert_eq!(
        provider_refs(&it, ID),
        refs_before,
        "registry rows are never deleted"
    );
    assert_eq!(
        census(&svc, ID, "tv").classified,
        0,
        "캐시가 사라진 구성의 낡은 집계를 주지 않는다"
    );
    assert_eq!(census(&svc, ID, "movies").classified, 0);

    // Act — 재처리(전체 실행): 영상 3편이 `series` 로 기록된다
    assert!(it.jobs.run_all(ID, "series").unwrap().started);
    wait_all_done(&it, 3);

    // Assert — series 소속 3건, 노드는 시리즈(+시즌)·영화 제목, 원본 번들 불변
    assert_eq!(
        it.count("SELECT COUNT(*) FROM plugin_struct_members m JOIN plugin_providers v USING (plugin_ref, provider_ref) WHERE v.name = 'series'"),
        3
    );
    let series = census(&svc, ID, "series");
    let titles = visible_titles(&series);
    assert_eq!(series.classified, 3);
    for t in ["브레이킹 배드", "시즌 1", "Solo Film"] {
        assert!(titles.iter().any(|x| x == t), "{t} in {titles:?}");
    }
    assert_eq!(
        (struct_rows(&it, ID, "tv"), struct_rows(&it, ID, "movies")),
        (0, 0)
    );
    assert_eq!(snapshot(&bundle_dir()), before);

    // Assert — 라이브러리 그룹(V37)이 같은 폴더를 보면 series 트리만 보인다 (명세 R4)
    let clock: SharedClock = Arc::new(FixedClock(T0));
    let groups = LibraryGroups::new(Arc::clone(&it.rt.pool), clock);
    let folder = it.count("SELECT folder_id FROM managed_folders WHERE rel_root = 'Library'");
    let g = groups.create("TV", &[folder]).unwrap();
    let params = StructParams {
        asset_kinds: vec!["video".into()],
        min_members: 1,
        min_confidence: 0.6,
        exclude_by: vec![],
    };
    let scope = StructScope::Group(g.group_id);
    let in_group = svc.census_in(scope, ID, "series", &params).unwrap();
    assert_eq!(in_group.classified, 3);
    assert!(
        visible_titles(&in_group)
            .iter()
            .any(|t| t == "브레이킹 배드")
    );
    for old in ["tv", "movies"] {
        let n = svc
            .census_in(scope, ID, old, &params)
            .map_or(0, |c| c.classified);
        assert_eq!(n, 0, "그룹에서 구 구성 {old} 의 트리는 보이지 않는다");
    }
}

#[test]
fn t_pcleanup_02_readded_provider_reuses_the_same_ref_with_no_leftover_rows_and_declared_providers_keep_their_data()
 {
    // Arrange — 1.x(tv·movies) -> 2.0.0(series) 처리 완료
    let it = Integ::new();
    old_library(&it);
    let tv_ref = provider_refs(&it, ID)["tv"];
    install_bundle(&it);
    assert!(it.jobs.run_all(ID, "series").unwrap().started);
    wait_all_done(&it, 3);
    let series_rows = struct_rows(&it, ID, "series");
    assert!(series_rows > 0);

    // Act — 3.0.0 이 `tv` 를 다시 선언한다 (series 도 그대로)
    let v3 = package(&it, "series-v3", "3.0.0", &["series", "tv"]);
    install(&it, &v3, "3.0.0").expect("install 3.0.0");

    // Assert — 같은 ref 를 다시 쓰고 `tv` 에 남은 행이 없다. 선언을 유지한 `series` 데이터는 지워지지 않는다
    assert_eq!(provider_refs(&it, ID)["tv"], tv_ref, "same ref reused");
    assert_eq!(struct_rows(&it, ID, "tv"), 0, "no leftover rows");
    assert_eq!(
        struct_rows(&it, ID, "series"),
        series_rows,
        "declared providers are untouched"
    );
}

#[test]
fn t_pcleanup_03_cleanup_failure_rolls_the_whole_install_back() {
    // Arrange — 소속 삭제를 막는 트리거로 정리를 실패시킨다
    let it = Integ::new();
    let before = snapshot(&bundle_dir());
    old_library(&it);
    let hash_before = it.rt.setting(&format!("plugin_pkg_hash:{ID}"));
    let rows_before = (struct_rows(&it, ID, "tv"), struct_rows(&it, ID, "movies"));
    it.rt.exec(
        "CREATE TRIGGER boom BEFORE DELETE ON plugin_struct_members BEGIN SELECT RAISE(ABORT, 'boom'); END;",
    );

    // Act
    let dir = bundle_dir();
    let preview = it.rt.rt.inspect_dir(&dir, EN).unwrap();
    let err = it
        .rt
        .rt
        .install(&dir, &preview.id, &preview.version, perms(), EN)
        .expect_err("cleanup failure must fail the install");

    // Assert — 설정 행·구 데이터·설치 폴더 모두 그대로 (롤백)
    eprintln!("[T-pcleanup-03] {err:?}");
    assert_eq!(it.rt.setting(&format!("plugin_pkg_hash:{ID}")), hash_before);
    assert_eq!(
        (struct_rows(&it, ID, "tv"), struct_rows(&it, ID, "movies")),
        rows_before
    );
    assert!(
        !it.rt.plugins_dir.join(ID).join("2.0.0").exists(),
        "promoted folder rolled back"
    );
    assert!(it.rt.plugins_dir.join(ID).join("1.0.4").exists());
    assert_eq!(snapshot(&bundle_dir()), before);

    // Act — 원인을 없애고 다시 설치하면 성공하고 정리된다 (멱등 재시도)
    it.rt.exec("DROP TRIGGER boom");
    install_bundle(&it);

    // Assert
    assert_eq!(
        (struct_rows(&it, ID, "tv"), struct_rows(&it, ID, "movies")),
        (0, 0)
    );
}

#[test]
fn t_pcleanup_04_fresh_install_and_same_declaration_upgrade_delete_nothing() {
    // Arrange — 처음부터 2.0.0 + series 데이터
    let it = Integ::new();
    install_bundle(&it);
    add_folder(&it, "Library", false);
    let ids = add_files(
        &it,
        vec![file("Library/Alpha/Alpha.S01E01.mkv", 500_000_000)],
    );
    seed(&it, ID, "series", &ids);
    let rows = struct_rows(&it, ID, "series");

    // Act — 같은 선언의 다른 버전(2.0.1)을 설치
    let v = package(&it, "series-201", "2.0.1", &["series"]);
    install(&it, &v, "2.0.1").unwrap();

    // Assert — 선언된 구성은 그대로
    assert_eq!(struct_rows(&it, ID, "series"), rows);
}

#[test]
fn t_pcleanup_05_upgrade_alone_processes_the_new_provider_through_the_reprocess_path_without_run_all()
 {
    // Arrange — 1.0.4(tv·movies) 가 이미 처리한 상태: 작업 행(done)·소속·모두 있고 `series` 는 레지스트리에도 없다
    let it = Integ::new();
    let ids = old_library(&it);
    for (provider, asset) in [("tv", ids[0]), ("tv", ids[1]), ("movies", ids[2])] {
        it.rt.exec(&format!(
            "INSERT INTO plugin_tasks (plugin_ref, provider_ref, asset_id, target_revision, done_revision, status, updated_at)
             SELECT p.plugin_ref, v.provider_ref, {asset}, 1, 1, 'done', 0 FROM plugins p JOIN plugin_providers v USING (plugin_ref)
             WHERE p.plugin_id = '{ID}' AND v.name = '{provider}'"
        ));
    }
    assert!(!provider_refs(&it, ID).contains_key("series"));

    // Act — 업그레이드 후 피드(재처리 표지)와 실행기만 돌린다 (수동 전체 실행 없음)
    install_bundle(&it);
    for _ in 0..3 {
        it.jobs.feed_tick();
    }
    wait_all_done(&it, 3);

    // Assert — series 결과 3건, tv·movies 파생 행·작업 행 0, 표지는 끝나 사라졌다
    assert_eq!(
        it.count("SELECT COUNT(*) FROM plugin_struct_members m JOIN plugin_providers v USING (plugin_ref, provider_ref) WHERE v.name = 'series'"),
        3
    );
    assert_eq!(
        (struct_rows(&it, ID, "tv"), struct_rows(&it, ID, "movies")),
        (0, 0)
    );
    assert_eq!(
        it.count("SELECT COUNT(*) FROM plugin_tasks t JOIN plugin_providers v USING (plugin_ref, provider_ref) WHERE v.name IN ('tv', 'movies')"),
        0
    );
    assert!(it.rt.setting(&format!("plugin_reprocess:{ID}")).is_none());
    let titles = visible_titles(&census(&svc(&it), ID, "series"));
    assert!(titles.iter().any(|t| t == "Solo Film"), "{titles:?}");
}

#[test]
fn t_pcleanup_06_providers_that_already_have_tasks_are_not_enrolled() {
    // Arrange — 처리된 `series` 가 이미 있는 2.0.0 에 같은 선언의 2.0.1 설치 + 다른 폴더의 영상
    let it = Integ::new();
    install_bundle(&it);
    add_folder(&it, "Library", false);
    add_folder(&it, "Out", false);
    let a = add_files(
        &it,
        vec![file("Library/Alpha/Alpha.S01E01.mkv", 500_000_000)],
    );
    add_files(&it, vec![file("Out/Beta/Beta.S01E01.mkv", 500_000_000)]);
    seed(&it, ID, "series", &a);
    it.rt.exec(&format!(
        "INSERT INTO plugin_tasks (plugin_ref, provider_ref, asset_id, target_revision, done_revision, status, updated_at)
         SELECT p.plugin_ref, v.provider_ref, {}, 1, 1, 'done', 0 FROM plugins p JOIN plugin_providers v USING (plugin_ref)
         WHERE p.plugin_id = '{ID}' AND v.name = 'series'",
        a[0]
    ));

    // Act — 같은 선언 업그레이드: series 는 이미 작업 행이 있어 등록 대상이 아니다(표지는 되돌리기만)
    let v = package(&it, "series-201", "2.0.1", &["series"]);
    install(&it, &v, "2.0.1").unwrap();
    let marker = it.rt.setting(&format!("plugin_reprocess:{ID}")).unwrap();

    // Assert — 표지에 등록 목록(`n`)이 없다
    assert!(!marker.contains("\"n\""), "{marker}");
}
