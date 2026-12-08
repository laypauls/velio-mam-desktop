//! tmdb-mapper → series-mapper 통합 (ADR-2) — 시작 시 1회 이관 + 은퇴 (T-tmerge-01..12). 실제 SQLite·실제 설치 흐름·임시 동봉 루트.
//!
//! 분류: Happy (연결·설정 복사) / Business rule (사용자 고정 우선·원본 유지·동의 이관 안 함·동봉 출처만 끄기) / Boundary (원본 없음·설정 파일 있음/없음) /
//! Validation (깨진 원본 설정) / Concurrency (재실행 멱등) / External (설정 병합 실패는 DB 결과를 지우지 않는다) / Security (키는 로그에 없다).
//! 이전 앱의 상태(이관 단계 없음)는 `world()` 가 만든다: 켜진 동봉 tmdb-mapper + 표지 없음 + 동봉 목록에는 series-mapper 만.

use crate::common_rt::{EN, Rt, copy_dir, snapshot};
use crate::sample_series::ID as INTO;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use mam_plugin_manifest::parse_jsonc;
use mam_plugin_runtime::{ChangeReason, InstallError, Origin, SecretState};
use serde_json::{Value, json};

const FROM: &str = "app.velio.tmdb-mapper";
const MARKER: &str = "plugin_merged:app.velio.tmdb-mapper";
const SECRET: &str = "SECRET-KEY-0123456789abcdef";

/// 3.0.0 시대의 series-mapper(매니페스트·설정 템플릿·l10n 을 git 에서 얼린 시험 고정본). 동봉본은 4.0.0 에서 구성 전용이 되어 TMDB 키가 없으므로,
/// 이관(`merge.rs`, 3.x 시대의 은퇴 단계)은 이 고정본을 도착 쪽으로 삼아 계속 시험한다
fn sm3_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("series-mapper-3.0.0")
}

struct World {
    rt: Rt,
    root: PathBuf,
}

/// series-mapper(3.0.0 고정본 — `sm3_dir`) + tmdb-mapper 대역(픽스처의 id 만 바꾼 동봉 플러그인)을 동봉 루트에 두고 reconcile 한다.
/// 그 뒤 이전 앱의 상태를 만든다 — 표지 삭제·tmdb-mapper 를 켜고 허용 권한 부여·동봉 목록에서 tmdb-mapper 제거(은퇴)
fn world() -> World {
    let rt = Rt::with(None, "0.2.0");
    let root = rt.src_root.join("bundled");
    let sm = root.join("series-mapper");
    copy_dir(&sm3_dir().join("l10n"), &sm.join("l10n"));
    for f in ["plugin.json", "main.js", "settings.json"] {
        fs::copy(sm3_dir().join(f), sm.join(f)).unwrap();
    }
    let t = rt.fixture("other", "bundled/tmdb-mapper");
    rt.patch(&t, "plugin.json", |s| s.replace("com.example.other", FROM));
    rt.rt.reconcile_bundled(&root);
    rt.exec(&format!("DELETE FROM settings WHERE key = '{MARKER}'"));
    rt.rt
        .grant_permissions(FROM, vec!["kv.read".into()], EN)
        .unwrap();
    rt.rt.set_enabled(FROM, true, EN).unwrap();
    fs::remove_dir_all(root.join("tmdb-mapper")).unwrap();
    rt.events.lock().unwrap().clear();
    World { rt, root }
}

fn seed_link(rt: &Rt, plugin: &str, key: &str, origin: &str, state: &str, tmdb: Option<i64>) {
    let (mt, id) = match tmdb {
        Some(i) => ("'tv'".to_owned(), i.to_string()),
        None => ("NULL".to_owned(), "NULL".to_owned()),
    };
    rt.exec(&format!(
        "INSERT OR IGNORE INTO plugins (plugin_id) VALUES ('{plugin}');
         INSERT OR IGNORE INTO plugin_providers (plugin_ref, name)
           SELECT plugin_ref, 'series' FROM plugins WHERE plugin_id = '{plugin}';
         INSERT INTO tmdb_links (plugin_ref, provider_ref, key_path, origin, state, media_type, tmdb_id, updated_at)
           SELECT p.plugin_ref, v.provider_ref, '{key}', '{origin}', '{state}', {mt}, {id}, 1
             FROM plugins p JOIN plugin_providers v ON v.plugin_ref = p.plugin_ref AND v.name = 'series'
            WHERE p.plugin_id = '{plugin}'"
    ));
}

type LinkRow = (String, String, String, Option<i64>);

fn links(rt: &Rt, plugin: &str) -> Vec<LinkRow> {
    let plugin = plugin.to_owned();
    rt.pool
        .read(move |c| {
            let mut s = c.prepare(
                "SELECT l.key_path, l.origin, l.state, l.tmdb_id FROM tmdb_links l
                   JOIN plugins p ON p.plugin_ref = l.plugin_ref WHERE p.plugin_id = ?1 ORDER BY l.key_path",
            )?;
            let rows = s
                .query_map([plugin], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .unwrap()
}

fn marker(rt: &Rt) -> Value {
    serde_json::from_str(&rt.setting(MARKER).expect("marker row")).unwrap()
}

fn settings_path(rt: &Rt, id: &str) -> PathBuf {
    rt.data_root
        .join("plugin-data")
        .join(id)
        .join("settings.json")
}

fn write_settings(rt: &Rt, id: &str, text: &str) {
    let p = settings_path(rt, id);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn read_settings(rt: &Rt, id: &str) -> (String, Value) {
    let text = fs::read_to_string(settings_path(rt, id)).unwrap();
    let v = parse_jsonc(&text).unwrap();
    (text, v)
}

const SRC_SETTINGS: &str = "// tmdb-mapper settings (edited by the user)
{
  // key
  \"tmdbApiKey\": \"SECRET-KEY-0123456789abcdef\",
  \"language\": \"ko-KR\",
  \"minConfidence\": 0.8,
  \"excludeTitlePatterns\": [\"^fc2\"],
  \"excludeFolders\": [\"Personal\"],
  \"episodeTitles\": false, // off
}
";

fn info(rt: &Rt, id: &str) -> mam_plugin_runtime::PluginInfo {
    rt.rt.list(EN).into_iter().find(|p| p.id == id).unwrap()
}

fn changed(rt: &Rt) -> bool {
    rt.rt.settings_status(INTO).unwrap().changed_since_last_run
}

#[derive(Clone, Default)]
struct LogBuf(Arc<Mutex<Vec<u8>>>);

impl Write for LogBuf {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for LogBuf {
    type Writer = LogBuf;
    fn make_writer(&'a self) -> LogBuf {
        self.clone()
    }
}

/// reconcile(= 이관 단계 포함)을 실행하고 그 동안 호출 스레드가 남긴 모든 tracing 출력을 돌려준다
fn reconcile_logged(w: &World) -> String {
    let log = LogBuf::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(log.clone())
        .with_max_level(tracing::Level::TRACE)
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        w.rt.rt.reconcile_bundled(&w.root);
    });
    let bytes = log.0.lock().unwrap().clone();
    String::from_utf8_lossy(&bytes).into_owned()
}

#[test]
fn t_tmerge_01_copies_links_keeps_user_pins_and_the_source_rows_and_skips_consent() {
    // Arrange — 개발 DB 같은 구성: 사용자 고정 32 + 자동 linked 5 + review 3 + unlinked 4
    let w = world();
    for i in 0..32 {
        seed_link(
            &w.rt,
            FROM,
            &format!("u{i:02}"),
            "user",
            "linked",
            Some(1000 + i),
        );
    }
    for i in 0..5 {
        seed_link(
            &w.rt,
            FROM,
            &format!("a{i:02}"),
            "auto",
            "linked",
            Some(2000 + i),
        );
    }
    for i in 0..3 {
        seed_link(
            &w.rt,
            FROM,
            &format!("r{i:02}"),
            "auto",
            "review",
            Some(3000 + i),
        );
    }
    for i in 0..4 {
        seed_link(&w.rt, FROM, &format!("n{i:02}"), "auto", "unlinked", None);
    }
    w.rt.exec(&format!(
        "INSERT INTO settings (key, value) VALUES ('plugin_meta_consent:{FROM}', '{{\"v\":1,\"source\":\"tmdb\",\"at\":1}}')"
    ));
    let src_before = links(&w.rt, FROM);

    // Act
    w.rt.rt.reconcile_bundled(&w.root);

    // Assert — 전부 복사, 원본 유지, 사용자 고정 32건 보존
    let dst = links(&w.rt, INTO);
    assert_eq!(dst, src_before);
    assert_eq!(links(&w.rt, FROM), src_before, "원본 행은 지우지 않는다");
    assert_eq!(dst.iter().filter(|l| l.1 == "user").count(), 32);
    let m = marker(&w.rt);
    assert_eq!(
        (m["into"].as_str(), m["links"].as_i64()),
        (Some(INTO), Some(37))
    );
    assert_eq!(
        m.as_object().unwrap().keys().cloned().collect::<Vec<_>>(),
        vec!["at", "into", "links", "settings"],
        "표지에 정수 키(ref)가 없다"
    );
    // 동의는 이관하지 않는다 (재동의) — 도착 쪽에 동의 행·meta.tmdb 허용이 없다
    assert_eq!(w.rt.setting(&format!("plugin_meta_consent:{INTO}")), None);
    assert!(
        !info(&w.rt, INTO)
            .granted
            .iter()
            .any(|p| p.is_consent_granted())
    );
}

#[test]
fn t_tmerge_02_conflicts_user_beats_auto_and_auto_never_beats_user() {
    // Arrange — 도착 쪽에 같은 key 가 이미 있다
    let w = world();
    seed_link(&w.rt, FROM, "su-da", "user", "linked", Some(101));
    seed_link(&w.rt, INTO, "su-da", "auto", "linked", Some(201));
    seed_link(&w.rt, FROM, "sa-du", "auto", "linked", Some(102));
    seed_link(&w.rt, INTO, "sa-du", "user", "linked", Some(202));
    seed_link(&w.rt, FROM, "sa-da", "auto", "linked", Some(103));
    seed_link(&w.rt, INTO, "sa-da", "auto", "linked", Some(203));

    // Act
    w.rt.rt.reconcile_bundled(&w.root);

    // Assert
    let dst: std::collections::BTreeMap<String, (String, Option<i64>)> = links(&w.rt, INTO)
        .into_iter()
        .map(|(k, o, _, id)| (k, (o, id)))
        .collect();
    assert_eq!(dst["su-da"], ("user".into(), Some(101)));
    assert_eq!(dst["sa-du"], ("user".into(), Some(202)));
    assert_eq!(dst["sa-da"], ("auto".into(), Some(203)));
}

#[test]
fn t_tmerge_03_second_run_is_skipped_by_the_marker() {
    // Arrange — 한 번 이관한 뒤 사용자가 도착 쪽 연결 하나를 지웠다
    let w = world();
    seed_link(&w.rt, FROM, "a", "auto", "linked", Some(1));
    seed_link(&w.rt, FROM, "b", "auto", "linked", Some(2));
    w.rt.rt.reconcile_bundled(&w.root);
    let first_marker = w.rt.setting(MARKER);
    w.rt.exec(
        "DELETE FROM tmdb_links WHERE key_path = 'a' AND plugin_ref = (SELECT plugin_ref FROM plugins WHERE plugin_id = 'app.velio.series-mapper')",
    );
    let after_delete = links(&w.rt, INTO);

    // Act — 앱을 다시 시작한 것과 같다
    w.rt.rt.reconcile_bundled(&w.root);

    // Assert — 지운 행이 되살아나지 않고 표지도 그대로
    assert_eq!(links(&w.rt, INTO), after_delete);
    assert_eq!(w.rt.setting(MARKER), first_marker);
}

#[test]
fn t_tmerge_04_missing_source_writes_the_marker_only() {
    // Arrange — tmdb-mapper 를 쓴 적 없는 사용자: 레지스트리에 없다
    let rt = Rt::with(None, "0.2.0");
    let root = rt.src_root.join("bundled");
    let sm = root.join("series-mapper");
    copy_dir(&sm3_dir().join("l10n"), &sm.join("l10n"));
    for f in ["plugin.json", "main.js", "settings.json"] {
        fs::copy(sm3_dir().join(f), sm.join(f)).unwrap();
    }
    let plugins_before = rt.count("SELECT COUNT(*) FROM plugins");

    // Act
    rt.rt.reconcile_bundled(&root);

    // Assert — 표지만 (links 0, settings false), 레지스트리에 tmdb-mapper 를 만들지 않고 안내도 없다
    let m = marker(&rt);
    assert_eq!(
        (m["links"].as_i64(), m["settings"].as_bool()),
        (Some(0), Some(false))
    );
    assert_eq!(rt.count("SELECT COUNT(*) FROM plugins"), plugins_before);
    assert_eq!(rt.count("SELECT COUNT(*) FROM tmdb_links"), 0);
    assert!(info(&rt, INTO).merge_notice.is_none());
    assert!(
        !settings_path(&rt, INTO).exists(),
        "원본 설정이 없으면 도착 파일도 만들지 않는다"
    );
}

#[test]
fn t_tmerge_05_settings_are_copied_into_a_new_destination_file_from_the_template() {
    // Arrange — 도착 파일 없음, 원본 설정 있음(주석·끝 쉼표)
    let w = world();
    write_settings(&w.rt, FROM, SRC_SETTINGS);
    let src_snapshot = snapshot(settings_path(&w.rt, FROM).parent().unwrap());

    // Act
    let log = reconcile_logged(&w);

    // Assert — 템플릿 원문(주석 포함)에 6개 값이 들어가고, 비밀은 설정 상태에서 "set" 으로만 보인다
    let (text, v) = read_settings(&w.rt, INTO);
    assert_eq!(v["tmdbApiKey"], SECRET);
    assert_eq!(v["language"], "ko-KR");
    assert_eq!(v["minConfidence"], 0.8);
    assert_eq!(v["excludeTitlePatterns"], json!(["^fc2"]));
    assert_eq!(v["excludeFolders"], json!(["Personal"]));
    assert_eq!(v["episodeTitles"], false);
    assert_eq!(v["aliases"], json!({}), "템플릿의 다른 기본값은 그대로");
    assert!(
        text.contains("series-mapper 설정 파일"),
        "템플릿 주석이 남아 있다"
    );
    assert_eq!(marker(&w.rt)["settings"], true);
    assert_eq!(
        w.rt.rt.settings_status(INTO).unwrap().secrets["tmdbApiKey"],
        SecretState::Set
    );
    assert!(!changed(&w.rt), "이관만으로 '설정 변경' 배너가 뜨지 않는다");
    assert_eq!(
        snapshot(settings_path(&w.rt, FROM).parent().unwrap()),
        src_snapshot,
        "원본 파일은 유지"
    );
    assert!(!log.contains(SECRET), "키가 로그에 없다");
}

#[test]
fn t_tmerge_06_existing_destination_keeps_its_keys_and_only_gets_the_missing_ones() {
    // Arrange — 2.x 때 만든 사용자 파일: 일부 키만 있고 주석·끝 쉼표가 있다(language 는 사용자가 이미 정했다)
    let w = world();
    let dst = "// mine\n{\n  \"extraNoise\": [\"yts\"], // noise\n  \"language\": \"ja-JP\",\n}\n";
    write_settings(&w.rt, INTO, dst);
    write_settings(&w.rt, FROM, SRC_SETTINGS);

    // Act
    w.rt.rt.reconcile_bundled(&w.root);

    // Assert
    let (text, v) = read_settings(&w.rt, INTO);
    assert_eq!(v["language"], "ja-JP", "도착에 있는 키는 덮지 않는다");
    assert_eq!(v["extraNoise"], json!(["yts"]));
    assert_eq!(v["tmdbApiKey"], SECRET);
    assert_eq!(v["minConfidence"], 0.8);
    assert_eq!(v["episodeTitles"], false);
    assert!(
        text.starts_with("// mine\n") && text.contains("// noise"),
        "사용자 주석이 보존된다"
    );
    assert_eq!(marker(&w.rt)["settings"], true);
}

#[test]
fn t_tmerge_07_clean_destination_gets_a_refreshed_baseline_but_a_user_edit_stays_flagged() {
    // Arrange — (a) 설정이 기본값과 같은 파일 (b) 사용자가 별칭을 바꾼 파일
    let clean = world();
    write_settings(&clean.rt, INTO, "{ \"extraNoise\": [] }");
    write_settings(&clean.rt, FROM, SRC_SETTINGS);
    let edited = world();
    write_settings(&edited.rt, INTO, "{ \"aliases\": { \"x\": \"Y\" } }");
    write_settings(&edited.rt, FROM, SRC_SETTINGS);
    assert!(!changed(&clean.rt));
    assert!(changed(&edited.rt), "사전 조건: 사용자 편집은 이미 '변경'");

    // Act
    clean.rt.rt.reconcile_bundled(&clean.root);
    edited.rt.rt.reconcile_bundled(&edited.root);

    // Assert
    assert!(
        !changed(&clean.rt),
        "깨끗했던 파일은 병합 뒤에도 변경으로 보이지 않는다"
    );
    assert!(changed(&edited.rt), "원래 있던 사용자 변경은 가리지 않는다");
    assert_eq!(
        read_settings(&edited.rt, INTO).1["aliases"],
        json!({ "x": "Y" })
    );
    assert_eq!(read_settings(&edited.rt, INTO).1["language"], "ko-KR");
}

#[test]
fn t_tmerge_08_empty_source_key_and_unsettable_values_are_not_copied() {
    // Arrange — 키가 비었고, 다른 키는 형이 맞지 않는다(문자열이어야 할 language 에 숫자)
    let w = world();
    write_settings(
        &w.rt,
        FROM,
        "{ \"tmdbApiKey\": \"  \", \"language\": 7, \"minConfidence\": 0.5 }",
    );

    // Act
    w.rt.rt.reconcile_bundled(&w.root);

    // Assert — 형이 맞는 minConfidence 만 들어가고 빈 키·잘못된 형은 기본값으로 남는다
    let (_, v) = read_settings(&w.rt, INTO);
    assert_eq!(v["minConfidence"], 0.5);
    assert_eq!(v["tmdbApiKey"], "");
    assert_eq!(v["language"], "");
    assert_eq!(
        w.rt.rt.settings_status(INTO).unwrap().secrets["tmdbApiKey"],
        SecretState::Empty
    );
}

#[test]
fn t_tmerge_09_malformed_source_settings_keep_the_db_result_and_never_log_the_key() {
    // Arrange — 문법이 깨진 원본 설정(키 값이 들어 있다) + 연결 1건
    let w = world();
    seed_link(&w.rt, FROM, "k", "user", "linked", Some(7));
    let secret = "SECRET-LEAK-777";
    write_settings(
        &w.rt,
        FROM,
        &format!("{{ \"tmdbApiKey\": \"{secret}\" \"language\": }}"),
    );

    // Act
    let log = reconcile_logged(&w);

    // Assert — DB 이관은 유지, settings:false, 도착 파일 없음, 로그에 키 없음
    assert_eq!(links(&w.rt, INTO).len(), 1);
    let m = marker(&w.rt);
    assert_eq!(
        (m["links"].as_i64(), m["settings"].as_bool()),
        (Some(1), Some(false))
    );
    assert!(!settings_path(&w.rt, INTO).exists());
    assert!(!log.contains(secret), "키가 로그에 없다");
    assert!(!log.contains(SECRET));
}

#[test]
fn t_tmerge_10_retirement_disables_only_the_bundled_origin_install_and_keeps_data() {
    // Arrange — (a) 동봉 출처 + 켜짐 (b) 사용자가 직접 설치한 같은 id + 켜짐
    let bundled = world();
    seed_link(&bundled.rt, FROM, "k", "auto", "linked", Some(1));
    let user = Rt::with(None, "0.2.0");
    let root = user.src_root.join("bundled");
    let sm = root.join("series-mapper");
    copy_dir(&sm3_dir().join("l10n"), &sm.join("l10n"));
    for f in ["plugin.json", "main.js", "settings.json"] {
        fs::copy(sm3_dir().join(f), sm.join(f)).unwrap();
    }
    let dir = user.fixture("other", "mine/tmdb-mapper");
    user.patch(&dir, "plugin.json", |s| {
        s.replace("com.example.other", FROM)
    });
    user.rt
        .install(&dir, FROM, "0.5.0", vec!["kv.read".into()], EN)
        .unwrap();
    assert_eq!(info(&user, FROM).origin, Origin::User);
    user.events.lock().unwrap().clear();
    let installed_before = bundled.rt.setting(&format!("plugin_installed:{FROM}"));
    assert!(info(&bundled.rt, FROM).enabled);

    // Act
    bundled.rt.rt.reconcile_bundled(&bundled.root);
    user.rt.reconcile_bundled(&root);
    let events_after_first = bundled.rt.events();
    bundled.rt.rt.reconcile_bundled(&bundled.root);

    // Assert — (a) 꺼지고 Disabled 알림 1회, 설치 행·폴더·연결 유지, 재실행은 알림 없음
    let b = info(&bundled.rt, FROM);
    assert!(!b.enabled);
    assert_eq!(b.origin, Origin::Bundled);
    assert_eq!(
        bundled
            .rt
            .setting(&format!("plugin_enabled:{FROM}"))
            .as_deref(),
        Some("false")
    );
    assert_eq!(
        bundled.rt.setting(&format!("plugin_installed:{FROM}")),
        installed_before
    );
    assert!(
        bundled
            .rt
            .plugins_dir
            .join(FROM)
            .join("0.5.0")
            .join("plugin.json")
            .is_file()
    );
    assert_eq!(links(&bundled.rt, FROM).len(), 1);
    let disabled = |ev: &[(String, ChangeReason)]| {
        ev.iter()
            .filter(|(id, r)| id == FROM && *r == ChangeReason::Disabled)
            .count()
    };
    assert_eq!(disabled(&events_after_first), 1);
    assert_eq!(
        disabled(&bundled.rt.events()),
        1,
        "두 번째 실행은 다시 끄지 않는다"
    );
    // Assert — (b) 사용자 설치본은 건드리지 않는다
    assert!(info(&user, FROM).enabled);
    assert_eq!(disabled(&user.events()), 0);
}

#[test]
fn t_tmerge_11_retired_into_marks_the_bundled_install_only() {
    // Arrange / Act
    let w = world();
    w.rt.rt.reconcile_bundled(&w.root);

    // Assert
    assert_eq!(info(&w.rt, FROM).retired_into.as_deref(), Some(INTO));
    assert_eq!(info(&w.rt, INTO).retired_into, None);
    assert!(
        mam_plugin_runtime::install::RETIRED_BUNDLED
            .iter()
            .any(|(f, t)| *f == FROM && *t == INTO)
    );
    // 사용자 설치본은 은퇴 표시가 없다
    let user = Rt::with(None, "0.2.0");
    let dir = user.fixture("other", "mine/tmdb-mapper");
    user.patch(&dir, "plugin.json", |s| {
        s.replace("com.example.other", FROM)
    });
    user.rt
        .install(&dir, FROM, "0.5.0", vec!["kv.read".into()], EN)
        .unwrap();
    assert_eq!(info(&user, FROM).retired_into, None);
}

#[test]
fn t_tmerge_12_merge_notice_shows_the_linked_count_until_dismissed_and_stays_dismissed() {
    // Arrange — linked 2건 + review 1건 → 안내 건수는 linked 만
    let mut w = world();
    seed_link(&w.rt, FROM, "a", "auto", "linked", Some(1));
    seed_link(&w.rt, FROM, "b", "user", "linked", Some(2));
    seed_link(&w.rt, FROM, "c", "auto", "review", Some(3));
    w.rt.rt.reconcile_bundled(&w.root);
    let before = info(&w.rt, INTO).merge_notice;

    // Act
    let dismissed = w.rt.rt.dismiss_merge_notice(INTO, EN).unwrap();
    let again = w.rt.rt.dismiss_merge_notice(INTO, EN).unwrap();
    w.rt.reboot(None, "0.2.0");
    w.rt.rt.reconcile_bundled(&w.root);
    let after_restart = info(&w.rt, INTO).merge_notice;

    // Assert
    assert_eq!(before.map(|n| n.links), Some(2));
    assert!(dismissed.merge_notice.is_none() && again.merge_notice.is_none());
    assert!(after_restart.is_none(), "닫은 안내는 다시 뜨지 않는다");
    assert_eq!(
        w.rt.setting(&format!("plugin_merge_notice_dismissed:{FROM}"))
            .as_deref(),
        Some("true")
    );
    // 통합 대상이 아닌 id·미설치 id 는 거부한다
    assert!(matches!(
        w.rt.rt.dismiss_merge_notice(FROM, EN),
        Err(InstallError::NotInstalled)
    ));
    assert!(matches!(
        w.rt.rt.dismiss_merge_notice("com.example.nope", EN),
        Err(InstallError::NotInstalled)
    ));
}
