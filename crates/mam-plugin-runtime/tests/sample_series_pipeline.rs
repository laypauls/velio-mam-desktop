//! 기본 플러그인 `series-mapper` 시험 2/2 (T-pseries-10 ~ 15) — 실제 게이트웨이·SQLite·워커를 모두 거친다.
//! 사례마다 임시 DB 에 관리 폴더·파일 위치·형제를 만들어 `asset.get`(relPath·sizeBytes)·`asset.siblings` 가 진짜로 돌게 하고,
//! 전체 실행(`run_all`) -> 실행기 -> `record_structure_output` 으로 기록된 결과를 스냅샷과 비교한다(= 출력 계약 검증 포함).
//!
//! 분류: Happy / Business rule(구성 2개 분리·minMembers·숨김·수정본·사용자 수정) / External(출력 계약 위반 0건).
//! 원본 보호: 번들 폴더 불변. 대기는 큐 condvar 뿐이다.

use crate::common_integ::Integ;
use crate::common_rt::{EN, FixedClock, T0, copy_dir, snapshot};
use crate::sample_series::{ID, PROVIDERS, bundle_dir, corpus, perms, snapshots};

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use mam_core::SharedClock;
use mam_core::plugin_struct::{StructParams, StructService};
use mam_db::Priority;
use serde_json::Value;

/// 파일 하나 (`rel` 은 볼륨 기준)
struct File {
    rel: String,
    size: i64,
    media: String,
}

fn file(rel: &str, size: i64) -> File {
    File {
        rel: rel.to_owned(),
        size,
        media: "video".to_owned(),
    }
}

/// 한 트랜잭션으로 자산·위치를 만든다 -> 자산 id (입력 순)
fn add_files(it: &Integ, files: Vec<File>) -> Vec<i64> {
    it.rt
        .pool
        .write(Priority::High, move |c| {
            let tx = c.transaction()?;
            let mut ids = Vec::new();
            for f in &files {
                tx.execute(
                    "INSERT INTO media_assets (media_type, file_size, modified_at, created_at, updated_at) VALUES (?1, ?2, 1, 1, 1)",
                    rusqlite::params![f.media, f.size],
                )?;
                let id = tx.last_insert_rowid();
                tx.execute(
                    "INSERT INTO file_locations (asset_id, volume_id, rel_path, path_key, last_seen_at)
                     VALUES (?1, (SELECT volume_id FROM volumes LIMIT 1), ?2, ?3, 1)",
                    rusqlite::params![id, f.rel, mam_db::path_key(&f.rel).unwrap()],
                )?;
                ids.push(id);
            }
            tx.commit()?;
            Ok(ids)
        })
        .unwrap()
}

fn add_folder(it: &Integ, rel_root: &str, hidden: bool) {
    it.rt.exec(&format!(
        "INSERT INTO managed_folders (volume_id, rel_root, path_key, display_path, created_at, hidden)
         SELECT volume_id, '{rel_root}', '{}', '{rel_root}', 1, {} FROM volumes LIMIT 1",
        rel_root.to_lowercase(),
        i64::from(hidden)
    ));
}

fn install_bundle(it: &Integ) {
    let dir = bundle_dir();
    let preview = it.rt.rt.inspect_dir(&dir, EN).unwrap();
    it.rt
        .rt
        .install(&dir, &preview.id, &preview.version, perms(), EN)
        .unwrap();
}

/// 작업이 모두 끝날 때까지 (`n` 건이 만들어지고 `done`) 기다린다
fn wait_all_done(it: &Integ, n: i64) {
    it.start_runner();
    it.wait_until("all plugin tasks done", |it| {
        it.count("SELECT COUNT(*) FROM plugin_tasks") == n
            && it.count("SELECT COUNT(*) FROM plugin_tasks WHERE status <> 'done'") == 0
    });
}

/// 기록된 소속 한 건 — 플러그인이 돌려준 모양으로 되돌린 값
#[derive(Debug, PartialEq)]
struct Recorded {
    keys: Vec<String>,
    /// 경로 각 노드의 정렬 문자열(노드 행의 `sort_key`)
    node_sorts: Vec<Option<String>>,
    sort: String,
    label: Option<String>,
    confidence: f64,
}

fn recorded(it: &Integ, provider: &str) -> BTreeMap<i64, Option<Recorded>> {
    let provider = provider.to_owned();
    it.rt
        .pool
        .read(move |c| {
            let mut sorts: BTreeMap<String, Option<String>> = BTreeMap::new();
            let mut st = c.prepare(
                "SELECT n.key_path, n.sort_key FROM plugin_struct_nodes n JOIN plugin_providers v ON v.provider_ref = n.provider_ref WHERE v.name = ?1",
            )?;
            for r in st.query_map([&provider], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))? {
                let (k, s) = r?;
                sorts.insert(k, s);
            }
            let mut st = c.prepare(
                "SELECT m.asset_id, n.key_path, m.sort_key, m.label, m.confidence
                 FROM plugin_struct_members m JOIN plugin_providers v ON v.provider_ref = m.provider_ref
                 LEFT JOIN plugin_struct_nodes n ON n.node_id = m.node_id WHERE v.name = ?1",
            )?;
            let mut out = BTreeMap::new();
            let rows = st.query_map([&provider], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, f64>(4)?))
            })?;
            for r in rows {
                let (asset, key_path, sort, label, confidence) = r?;
                let rec = key_path.map(|kp| {
                    let keys: Vec<String> = kp.split('\u{1f}').map(str::to_owned).collect();
                    let node_sorts = (1..=keys.len())
                        .map(|i| sorts.get(&keys[..i].join("\u{1f}")).cloned().flatten())
                        .collect();
                    Recorded { keys, node_sorts, sort, label, confidence }
                });
                out.insert(asset, rec);
            }
            Ok(out)
        })
        .unwrap()
}

/// 스냅샷 출력 -> 기록되는 모양 (정수 정렬은 10자리 0 채움, 생략은 `""`)
fn expected(v: &Value) -> Option<Recorded> {
    if v.is_null() {
        return None;
    }
    let sort_text = |s: &Value| -> Option<String> {
        match s {
            Value::Number(n) => Some(format!("{:010}", n.as_i64().unwrap())),
            Value::String(s) => Some(s.clone()),
            _ => None,
        }
    };
    let path = v["path"].as_array().unwrap();
    Some(Recorded {
        keys: path
            .iter()
            .map(|n| n["key"].as_str().unwrap().to_owned())
            .collect(),
        node_sorts: path.iter().map(|n| sort_text(&n["sort"])).collect(),
        sort: sort_text(&v["sort"]).unwrap_or_default(),
        label: v["label"].as_str().map(str::to_owned),
        confidence: v["confidence"].as_f64().unwrap_or(1.0),
    })
}

#[test]
fn t_pseries_10_corpus_through_the_real_gateway_and_recorder_matches_the_snapshots() {
    // Arrange — 사례마다 자기 관리 폴더 `c<n>`(또는 폴더 밖 `u<n>`)에 자기 파일과 형제를 만든다. 실제 게이트웨이가 형제를 같은 폴더 직계로 돌려준다
    let it = Integ::new();
    install_bundle(&it);
    let snaps = snapshots();
    let before = snapshot(&bundle_dir());
    let mut asset_case: BTreeMap<i64, String> = BTreeMap::new();
    let (mut ran, mut skipped) = (0usize, Vec::new());
    for (n, c) in corpus().into_iter().flat_map(|(_, g)| g).enumerate() {
        let (id, i) = (c["id"].as_str().unwrap(), &c["input"]);
        // 실제 게이트웨이가 만들 수 없는 입력은 대역 시험(T-pseries-02/04)이 맡는다: 잘림·오류 코드·relPath 키 없음·자기 자신이 없는 형제
        let (Some(name), Some(size)) = (i["fileName"].as_str(), i["sizeBytes"].as_i64()) else {
            skipped.push(id.to_owned());
            continue;
        };
        let sibs = i["siblings"].as_array().cloned().unwrap_or_default();
        let lowered: Vec<String> = sibs
            .iter()
            .map(|s| s["fileName"].as_str().unwrap().to_lowercase())
            .collect();
        let unique = lowered.iter().collect::<BTreeSet<_>>().len() == lowered.len();
        let has_self = sibs.iter().any(|s| s["fileName"] == name);
        let usable = i
            .get("relPath")
            .is_some_and(|r| r.is_string() || r.is_null())
            && i.get("siblingsError").is_none()
            && i["truncated"] != true
            && unique
            && has_self
            && !sibs.is_empty();
        if !usable {
            skipped.push(id.to_owned());
            continue;
        }
        let (root, dir) = match i["relPath"].as_str() {
            Some(rel) => {
                add_folder(&it, &format!("c{n}"), false);
                (
                    format!("c{n}"),
                    rel.rsplit_once('/').map_or("", |(d, _)| d).to_owned(),
                )
            }
            None => (format!("u{n}"), String::new()), // 관리 폴더 밖 -> relPath null
        };
        let prefix = if dir.is_empty() {
            format!("{root}/")
        } else {
            format!("{root}/{dir}/")
        };
        let files: Vec<File> = sibs
            .iter()
            .map(|s| File {
                rel: format!("{prefix}{}", s["fileName"].as_str().unwrap()),
                size: if s["fileName"] == name {
                    size
                } else {
                    s["sizeBytes"].as_i64().unwrap_or(1)
                },
                media: s["mediaType"].as_str().unwrap_or("video").to_owned(),
            })
            .collect();
        let ids = add_files(&it, files);
        let me = sibs.iter().position(|s| s["fileName"] == name).unwrap();
        asset_case.insert(ids[me], id.to_owned());
        ran += 1;
    }
    let video_assets = it.count("SELECT COUNT(*) FROM media_assets WHERE media_type = 'video'");

    // Act — 두 구성을 모든 영상에 실행
    for p in PROVIDERS {
        assert!(it.jobs.run_all(ID, p).unwrap().started);
    }
    wait_all_done(&it, video_assets * 2);

    // Assert — 작업이 모두 정상(failed 0 = 출력 계약 위반 없음), 기록 결과가 스냅샷과 같다
    eprintln!(
        "[T-pseries-10] real gateway: {ran} cases ({} assets incl. siblings), skipped for the stub-only run: {}",
        video_assets,
        skipped.len()
    );
    assert!(
        ran >= 100,
        "the real-gateway subset must stay large: {ran} (skipped {skipped:?})"
    );
    assert_eq!(
        it.count(
            "SELECT COUNT(*) FROM plugin_tasks WHERE status = 'failed' OR last_error IS NOT NULL"
        ),
        0
    );
    let mut diffs = Vec::new();
    for p in PROVIDERS {
        let rec = recorded(&it, p);
        for (asset, case) in &asset_case {
            let want = expected(&snaps[case][p]);
            let got = rec
                .get(asset)
                .unwrap_or_else(|| panic!("{case}/{p}: no member row"));
            if *got != want {
                diffs.push(format!("{case}/{p}: {got:?} != {want:?}"));
            }
        }
    }
    assert!(
        diffs.is_empty(),
        "{} differences:\n{}",
        diffs.len(),
        diffs.join("\n")
    );
    assert_eq!(snapshot(&bundle_dir()), before);
}

/// 라이브러리 한 벌 — TV 3회차·영화 속편 2편·단독 영화 1편·숨김 폴더의 TV 1회차
fn library(it: &Integ) {
    add_folder(it, "Library", false);
    add_folder(it, "Hidden", true);
    let gb = 1_500_000_000;
    add_files(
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
                "Library/Breaking Bad/Season 01/Breaking.Bad.S01E03.mkv",
                500_000_000,
            ),
            file("Library/Alpha Run (2010)/Alpha Run (2010).mkv", gb),
            file("Library/Alpha Run 2 (2013)/Alpha Run 2 (2013).mkv", gb),
            file("Library/Solo Film (2005)/Solo Film (2005).mkv", gb),
            file(
                "Hidden/Secret Show/Season 01/Secret.Show.S01E01.mkv",
                500_000_000,
            ),
        ],
    );
    for p in PROVIDERS {
        assert!(it.jobs.run_all(ID, p).unwrap().started);
    }
    wait_all_done(it, 14);
}

fn census(it: &Integ, provider: &str, min_members: u32) -> Arc<mam_core::plugin_struct::Census> {
    let clock: SharedClock = Arc::new(FixedClock(T0));
    StructService::new(Arc::clone(&it.rt.pool), clock)
        .census(
            ID,
            provider,
            &StructParams {
                asset_kinds: vec!["video".into()],
                min_members,
                min_confidence: 0.6,
                exclude_by: vec![],
            },
        )
        .unwrap()
}

fn visible_titles(c: &mam_core::plugin_struct::Census) -> BTreeSet<String> {
    c.nodes
        .values()
        .filter(|n| n.visible)
        .map(|n| n.title.clone())
        .collect()
}

#[test]
fn t_pseries_11_two_structures_are_separate_trees_and_min_members_sends_a_lone_movie_to_unclassified()
 {
    // Arrange / Act
    let it = Integ::new();
    install_bundle(&it);
    library(&it);
    let tv = census(&it, "tv", 1);
    let movies = census(&it, "movies", 2);

    // Assert — TV 트리는 시리즈 > 시즌, 영화 트리는 시리즈(속편 묶음) 하나. 서로의 노드가 섞이지 않는다
    let tv_titles = visible_titles(&tv);
    let movie_titles = visible_titles(&movies);
    eprintln!(
        "[T-pseries-11] tv nodes={tv_titles:?} classified={} | movies nodes={movie_titles:?} classified={} unclassified={}",
        tv.classified, movies.classified, movies.unclassified
    );
    assert_eq!(tv.classified, 3, "Library 의 3회차만 (숨김 폴더 제외)");
    assert!(tv_titles.iter().any(|t| t == "시즌 1"));
    assert!(
        !tv_titles.iter().any(|t| t.contains("Alpha")),
        "영화는 TV 트리에 없다"
    );
    assert_eq!(movies.classified, 2, "Alpha Run 과 속편 2편");
    assert!(movie_titles.iter().any(|t| t.starts_with("Alpha Run")));
    assert!(
        movie_titles
            .iter()
            .all(|t| !t.contains("시즌") && !t.contains("Solo"))
    );
    // minMembers=2: 단독 영화(Solo Film)의 1단 노드는 숨겨지고(1.0.4 manifest 는 minMembers 1 이라 숨기지 않는다) 그 자산은 분류되지 않음
    assert_eq!(movies.small_roots.len(), 1);
    assert!(movies.unclassified >= 1);
    // minMembers=1 이면 같은 영화도 보인다
    assert!(
        visible_titles(&census(&it, "movies", 1))
            .iter()
            .any(|t| t.contains("Solo"))
    );
}

/// 동봉 manifest 값(`struct_view_spec`)으로 만든 집계 값 — 실제 앱(`struct_dto::params_from`)과 같은 조립
fn census_from_manifest(it: &Integ, provider: &str) -> Arc<mam_core::plugin_struct::Census> {
    use mam_plugin_runtime::ProviderInvoker;
    let spec = it.rt.rt.provider(ID, provider).unwrap();
    let opts = spec.structure.unwrap();
    let view = it.rt.rt.struct_view_spec(ID, provider, EN).unwrap();
    let clock: SharedClock = Arc::new(FixedClock(T0));
    StructService::new(Arc::clone(&it.rt.pool), clock)
        .census(
            ID,
            provider,
            &StructParams {
                asset_kinds: vec!["video".into()],
                min_members: opts.min_members,
                min_confidence: opts.min_confidence,
                exclude_by: view
                    .exclude
                    .iter()
                    .map(|x| mam_core::plugin_struct::ExcludeRef {
                        provider_id: x.provider_id.clone(),
                        asset_kinds: vec!["video".into()],
                        min_confidence: x.min_confidence,
                    })
                    .collect(),
            },
        )
        .unwrap()
}

#[test]
fn t_pseries_15_bundled_exclude_field_and_min_members_one_show_a_standalone_film_as_a_movies_node() {
    // Arrange — 동봉 manifest 의 `excludeClassifiedBy` 와 movies `minMembers` 1
    let it = Integ::new();
    let before = snapshot(&bundle_dir());
    install_bundle(&it);
    let tv_view = it.rt.rt.struct_view_spec(ID, "tv", "ko").unwrap();
    let movies_view = it.rt.rt.struct_view_spec(ID, "movies", "ko").unwrap();
    assert_eq!(tv_view.exclude.len(), 1);
    assert_eq!(tv_view.exclude[0].provider_id, "movies");
    assert_eq!(tv_view.exclude[0].title, "영화");
    assert_eq!(movies_view.exclude[0].provider_id, "tv");
    assert_eq!(movies_view.exclude[0].title, "TV");
    assert_eq!(
        it.rt
            .rt
            .struct_view_spec(ID, "tv", "fr")
            .unwrap()
            .exclude[0]
            .title,
        "Movies",
        "로케일에 없으면 en"
    );

    // Act
    library(&it);
    let tv = census_from_manifest(&it, "tv");
    let movies = census_from_manifest(&it, "movies");

    // Assert — Solo Film 은 영화 트리의 1단 노드(minMembers 1)라 숨겨지지 않는다. 회차는 영화 분류되지 않음에서 빠지고
    // 영화는 TV 분류되지 않음에서 빠진다. 숨김 폴더 회차는 어느 건수에도 없다
    eprintln!(
        "[T-pseries-15] movies classified={} unclassified={} excluded={} small_roots={} | tv unclassified={} excluded={}",
        movies.classified,
        movies.unclassified,
        movies.excluded,
        movies.small_roots.len(),
        tv.unclassified,
        tv.excluded
    );
    assert!(movies.small_roots.is_empty());
    assert!(visible_titles(&movies).iter().any(|t| t.contains("Solo")));
    assert_eq!(movies.classified, 3, "Alpha Run·속편·Solo Film");
    assert_eq!(movies.unclassified, 0);
    assert_eq!(movies.excluded, 3);
    assert_eq!(tv.unclassified, 0);
    assert_eq!(tv.excluded, 3);
    assert_eq!(snapshot(&bundle_dir()), before);
}

#[test]
fn t_pseries_12_hidden_folder_results_are_recorded_but_never_shown() {
    // Arrange / Act
    let it = Integ::new();
    install_bundle(&it);
    library(&it);
    let tv = census(&it, "tv", 1);

    // Assert — 숨김 폴더의 회차도 처리돼 소속·노드가 DB 에 있지만, 표시 집계에는 나오지 않는다(V13)
    assert_eq!(
        it.count("SELECT COUNT(*) FROM plugin_struct_nodes WHERE key_path = 'secretshow'"),
        1
    );
    assert_eq!(tv.classified, 3);
    assert!(!visible_titles(&tv).iter().any(|t| t.contains("Secret")));
    // 숨김을 풀면 재처리 없이 나타난다
    it.rt
        .exec("UPDATE managed_folders SET hidden = 0 WHERE rel_root = 'Hidden'");
    let tv = census(&it, "tv", 1);
    assert_eq!(tv.classified, 4);
    assert!(visible_titles(&tv).iter().any(|t| t.contains("Secret")));
}

#[test]
fn t_pseries_13_a_modified_copy_reinstalled_under_the_same_id_changes_results_and_keeps_user_edits()
{
    // Arrange — 원본 설치 + 한 회차 처리 + 사용자 수정(그 회차를 "구성에서 제외")
    let it = Integ::new();
    install_bundle(&it);
    add_folder(&it, "Library", false);
    let a = add_files(
        &it,
        vec![file(
            "Library/Breaking Bad/Season 01/Breaking.Bad.S01E01.mkv",
            500_000_000,
        )],
    )[0];
    assert!(it.jobs.run_all(ID, "tv").unwrap().started);
    wait_all_done(&it, 1);
    let before = recorded(&it, "tv");
    let old_key = before[&a].as_ref().unwrap().keys[0].clone();
    it.rt.exec(&format!(
        "INSERT INTO plugin_struct_overrides (plugin_ref, provider_ref, asset_id, node_id, updated_at)
         SELECT v.plugin_ref, v.provider_ref, {a}, NULL, 1 FROM plugin_providers v WHERE v.name = 'tv'"
    ));

    // Act — 사본의 `aliases` 한 줄만 고쳐 같은 id·버전으로 다시 설치하고, 자산을 다시 처리시킨다
    let copy = it.rt.src_root.join("series-mapper-edit");
    for sub in ["l10n"] {
        copy_dir(&bundle_dir().join(sub), &copy.join(sub));
    }
    for f in ["plugin.json", "main.js", "settings.json"] {
        std::fs::copy(bundle_dir().join(f), copy.join(f)).unwrap();
    }
    let js = std::fs::read_to_string(copy.join("main.js")).unwrap();
    assert!(
        js.contains("'breaking bad': '브레이킹 배드'"),
        "the alias row to edit must exist"
    );
    std::fs::write(
        copy.join("main.js"),
        js.replace(
            "'breaking bad': '브레이킹 배드'",
            "'breaking bad': 'BB Remix'",
        ),
    )
    .unwrap();
    it.rt
        .rt
        .install(&copy, ID, "1.0.4", perms(), EN)
        .expect("reinstall the edited copy");
    it.edit(a, "again");
    it.jobs.feed_tick();
    it.wait_until("task re-run", |it| {
        recorded(it, "tv")[&a]
            .as_ref()
            .is_some_and(|r| r.keys[0] != old_key)
    });

    // Assert — 수정본 규칙으로 key 가 바뀌고, 사용자 수정(제외)은 그대로다
    let after = recorded(&it, "tv");
    let new_key = after[&a].as_ref().unwrap().keys[0].clone();
    eprintln!("[T-pseries-13] alias edit: key {old_key:?} -> {new_key:?}");
    assert_eq!(new_key, "bbremix");
    assert_eq!(
        it.count("SELECT COUNT(*) FROM plugin_struct_overrides WHERE node_id IS NULL"),
        1
    );
    assert_eq!(
        it.count("SELECT COUNT(*) FROM plugin_tasks WHERE status = 'failed'"),
        0
    );
}

#[test]
fn t_pseries_14_the_bundle_folder_is_never_modified_by_install_and_runs() {
    // Arrange
    let it = Integ::new();
    let before = snapshot(&bundle_dir());

    // Act
    install_bundle(&it);
    library(&it);

    // Assert
    assert_eq!(snapshot(&bundle_dir()), before);
}
