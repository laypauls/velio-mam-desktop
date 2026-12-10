//! Q6 의 남은 구멍 (T-penrich-11b / 11c) — 켜기(`set_enabled`) 말고 **켠 채 설치** 경로도 같은 `(targetShape, source)` 충돌을 거부하고,
//! 복원 등으로 같은 쌍의 보강자가 둘 이상 켜져 있어도 쌍당 활성은 최대 하나(동봉 출처 우선 → 플러그인 id 사전순)로 결정적이다.
//! 실제 `PluginRuntime`·실제 워커·실제 SQLite — 보강자는 `tests/fixtures/jobs/enrich_e`, 구성은 `enrich_sm`.
//!
//! 분류: Business rule(충돌 거부·결정적 선택) / Validation(거부 시 아무것도 설치되지 않는다) / Concurrency(재시작 뒤 같은 선택, 경고는 한 번)

use crate::common_rt::{EN, Rt, copy_dir, worker_exe};
use crate::common_split::LogBuf;

use std::path::{Path, PathBuf};

use mam_plugin_runtime::InstallError;

const SM: &str = "com.example.enrichsm";
const E1: &str = "com.example.enrich1";
const E2: &str = "com.example.enrich2";

fn fixture(rt: &Rt, name: &str, dest: &str) -> PathBuf {
    let from = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("jobs")
        .join(name);
    let dir = rt.src_root.join(dest);
    copy_dir(&from, &dir);
    dir
}

fn install_sm(rt: &Rt) {
    let dir = fixture(rt, "enrich_sm", "sm");
    rt.rt
        .install(&dir, SM, "1.0.0", vec!["asset.read.metadata".into()], EN)
        .unwrap();
}

/// 보강 픽스처의 id 를 바꿔 사용자 설치한다 (`install` 은 항상 켠 채)
fn try_install_e(rt: &Rt, id: &str) -> Result<(), InstallError> {
    let dir = fixture(rt, "enrich_e", id);
    if id != E1 {
        rt.patch(&dir, "plugin.json", |t| t.replace(E1, id));
    }
    rt.rt.install(&dir, id, "1.0.0", vec![], EN).map(|_| ())
}

fn enabled(rt: &Rt, id: &str) -> bool {
    rt.rt
        .list(EN)
        .into_iter()
        .find(|p| p.id == id)
        .unwrap()
        .enabled
}

fn active_enrichers(rt: &Rt) -> Vec<String> {
    rt.rt
        .gateway()
        .enrich_targets()
        .enrichers()
        .into_iter()
        .filter(|e| e.active)
        .map(|e| e.plugin)
        .collect()
}

#[test]
fn t_penrich_11b_installing_a_second_enricher_enabled_is_refused_and_leaves_nothing_behind() {
    // Arrange — E1 이 켜져 있다
    let rt = Rt::with(None, "0.2.0");
    install_sm(&rt);
    try_install_e(&rt, E1).unwrap();
    assert!(enabled(&rt, E1));

    // Act
    let refused = try_install_e(&rt, E2);

    // Assert — 거부, 설치 행·폴더·목록 어디에도 E2 가 없다
    assert!(
        matches!(refused, Err(InstallError::EnrichmentConflict)),
        "{refused:?}"
    );
    assert!(rt.rt.list(EN).iter().all(|p| p.id != E2));
    assert_eq!(rt.setting(&format!("plugin_installed:{E2}")), None);
    assert!(!rt.plugins_dir.join(E2).exists());
    // 같은 id 로 덮어 설치(업그레이드·재설치)는 충돌이 아니다
    try_install_e(&rt, E1).unwrap();
    assert!(enabled(&rt, E1));

    // Act 2 — E1 을 끄면 설치할 수 있다
    rt.rt.set_enabled(E1, false, EN).unwrap();
    try_install_e(&rt, E2).unwrap();

    // Assert 2
    assert!(enabled(&rt, E2) && !enabled(&rt, E1));
    // 구성 플러그인(보강 선언 없음)은 충돌 대상이 아니다
    assert!(enabled(&rt, SM));
}

/// 켜기 검사를 거치지 않은 상태(복원·수동 편집)를 만든다 — 둘 다 설치하고 켬 행을 직접 쓰고 동의 허용 행을 넣은 뒤 다시 시작한다
fn both_enabled(rt: &mut Rt) {
    install_sm(rt);
    try_install_e(rt, E1).unwrap();
    rt.rt.set_enabled(E1, false, EN).unwrap();
    try_install_e(rt, E2).unwrap();
    rt.exec(&format!(
        "UPDATE settings SET value = 'true' WHERE key = 'plugin_enabled:{E1}';
         INSERT INTO settings (key, value) VALUES ('plugin_granted:{E1}', '[\"meta.tmdb\"]')
           ON CONFLICT(key) DO UPDATE SET value = excluded.value;
         INSERT INTO settings (key, value) VALUES ('plugin_granted:{E2}', '[\"meta.tmdb\"]')
           ON CONFLICT(key) DO UPDATE SET value = excluded.value"
    ));
}

#[test]
fn t_penrich_11c_two_enabled_enrichers_with_the_same_shape_and_source_yield_one_active_smallest_id_first_with_one_warning()
 {
    // Arrange — 둘 다 사용자 설치본이고 둘 다 켜져 있는 상태로 다시 시작한다
    let mut rt = Rt::with(Some(worker_exe()), "0.2.0");
    both_enabled(&mut rt);
    let log = LogBuf::default();
    let sub = tracing_subscriber::fmt()
        .with_writer(log.clone())
        .with_max_level(tracing::Level::WARN)
        .finish();

    // Act
    tracing::subscriber::with_default(sub, || rt.reboot(Some(worker_exe()), "0.2.0"));

    // Assert — 사전순으로 작은 E1 만 활성, 밀려난 E2 는 경고 한 번에 이름이 있다 (켬 행은 그대로 — 사용자 상태를 바꾸지 않는다)
    assert!(enabled(&rt, E1) && enabled(&rt, E2));
    assert_eq!(active_enrichers(&rt), vec![E1.to_owned()]);
    let pairs: Vec<_> = rt.rt.gateway().enrich_targets().active_pairs();
    assert_eq!(pairs.len(), 1);
    assert_eq!(
        (pairs[0].0.plugin.as_str(), pairs[0].1.plugin.as_str()),
        (E1, SM)
    );
    let text = String::from_utf8_lossy(&log.bytes()).into_owned();
    assert_eq!(text.matches("several enabled plugins").count(), 1, "{text}");
    assert!(text.contains(E2), "{text}");
}

#[test]
fn t_penrich_11d_a_bundled_enricher_wins_over_a_user_installed_one_regardless_of_id_order() {
    // Arrange — E1(사용자 설치, id 가 더 작다)과 E2(동봉 출처)가 둘 다 켜져 있다
    let mut rt = Rt::with(Some(worker_exe()), "0.2.0");
    both_enabled(&mut rt);
    rt.exec(&format!(
        "UPDATE settings SET value = 'bundled' WHERE key = 'plugin_origin:{E2}'"
    ));

    // Act
    rt.reboot(Some(worker_exe()), "0.2.0");

    // Assert — 동봉 출처 E2 가 활성, E1 은 밀려난다
    assert_eq!(active_enrichers(&rt), vec![E2.to_owned()]);
}
