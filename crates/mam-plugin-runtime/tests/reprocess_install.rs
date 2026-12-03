//! 플러그인 패키지 변경 뒤 재처리 — 설치 경로 (T-preproc-01 ~ 05).
//!
//! 분류: Happy(업그레이드 -> 새 코드로 다시 계산) / Business rule(같은 내용 재설치는 재처리 없음 · 사용자 설치가 동봉을 덮거나 동봉을 다시
//! 설치하면 내용이 다를 때만 재처리 · 꺼진 동봉 플러그인은 켤 때까지 실행 안 함 · `keep_data` 재설치) / Boundary(해시 도입 전 설치).
//! 실제 `PluginRuntime::install`·실제 SQLite·실제 워커·실제 러너. 큐 상태는 이미 도는 러너와 경합하므로 최종 상태만 본다
//! (대기 수·우선순위·배치·범위 같은 큐 계약은 `reprocess.rs` 의 T-preproc-10 이후).

use crate::common_integ;
use crate::common_rt;

use std::fs;
use std::path::{Path, PathBuf};

use common_integ::{ID, Integ};

/// `plugin.json` + `main.js` 만 있는 시험 플러그인 — provider 가 `kv.tag` 에 `constant` 를 쓴다 (버전·상수만 바뀌는 패키지)
fn write_plugin(it: &Integ, dir_name: &str, version: &str, constant: &str) -> PathBuf {
    let dir = it.rt.src_root.join(dir_name);
    fs::create_dir_all(&dir).unwrap();
    let manifest = format!(
        r#"{{
  "apiVersion": 1,
  "id": "{ID}",
  "version": "{version}",
  "engines": {{ "mam": ">=0.1.0" }},
  "main": "main.js",
  "displayName": "reproc.name",
  "permissions": ["kv.write"],
  "contributes": {{ "providers": {{ "metadata": [{{ "id": "meta.extract", "title": "reproc.prov", "assetKinds": ["image"] }}] }} }}
}}"#
    );
    fs::write(dir.join("plugin.json"), manifest).unwrap();
    fs::write(
        dir.join("main.js"),
        format!(
            "const TAG = '{constant}';\nmam.providers.register('meta.extract', () => ({{ kv: {{ tag: TAG }} }}));\n"
        ),
    )
    .unwrap();
    dir
}

fn install(it: &Integ, dir: &Path, version: &str) {
    it.rt
        .rt
        .install(dir, ID, version, vec!["kv.write".to_owned()], "en")
        .expect("install the reprocess fixture");
}

fn id_marker(it: &Integ) -> Option<String> {
    it.rt.setting(&format!("plugin_reprocess:{ID}"))
}

fn id_hash(it: &Integ) -> Option<String> {
    it.rt.setting(&format!("plugin_pkg_hash:{ID}"))
}

/// 자산 `n` 개를 만들어 사용자 편집 -> 피드 -> 실제 러너·워커로 `done` 까지 처리한다
fn integ_processed(it: &Integ, n: usize) -> Vec<i64> {
    let assets: Vec<i64> = (0..n)
        .map(|i| it.rt.add_asset(&format!("p{i}.jpg")))
        .collect();
    assets.iter().for_each(|a| it.edit(*a, "t0"));
    it.jobs.feed_tick();
    it.run(n);
    assets
}

fn integ_pending(it: &Integ) -> i64 {
    it.count("SELECT COUNT(*) FROM plugin_tasks WHERE status = 'pending'")
}

fn integ_jobs(it: &Integ) -> i64 {
    it.count("SELECT COUNT(*) FROM jobs WHERE kind = 'plugin'")
}

#[test]
fn t_preproc_01_upgrade_with_new_content_requeues_done_tasks_and_the_new_code_recomputes() {
    // Arrange: 1.0.0(상수 A)로 4건 처리
    let it = Integ::new();
    let v1 = write_plugin(&it, "v1", "1.0.0", "A");
    install(&it, &v1, "1.0.0");
    assert_eq!(
        id_marker(&it),
        None,
        "a fresh install has nothing to reprocess"
    );
    assert!(id_hash(&it).is_some());
    let assets = integ_processed(&it, 4);
    assert_eq!(it.kv(assets[0], "tag").as_deref(), Some("\"A\""));

    // Act 1: 1.0.1(상수 B)로 업그레이드
    let v2 = write_plugin(&it, "v2", "1.0.1", "B");
    install(&it, &v2, "1.0.1");

    // Assert 1: 표지가 같은 트랜잭션에 기록됐고, 결과는 아직 옛 것
    assert!(id_marker(&it).is_some());
    assert_eq!(it.kv(assets[0], "tag").as_deref(), Some("\"A\""));
    assert_eq!(integ_pending(&it), 0);

    // Act 2: 피드 한 번 -> 대기 -> (이미 도는 러너가) 실행. 큐 상태는 러너와 경합하므로 최종 상태만 본다 (우선순위·대기 수는 T-preproc-10)
    it.jobs.feed_tick();
    it.run(4);

    // Assert 2: 새 코드 결과로 다시 계산됐다
    assert_eq!(id_marker(&it), None);
    assert!(
        assets
            .iter()
            .all(|a| it.kv(*a, "tag").as_deref() == Some("\"B\""))
    );
    assert_eq!(integ_pending(&it), 0);
}

#[test]
fn t_preproc_02_same_content_reinstall_does_not_requeue_but_edited_same_version_does() {
    // Arrange
    let it = Integ::new();
    let v1 = write_plugin(&it, "v1", "1.0.0", "A");
    install(&it, &v1, "1.0.0");
    let assets = integ_processed(&it, 3);
    let hash = id_hash(&it);

    // Act 1: 같은 내용(다른 폴더에서)을 같은 버전으로 다시 설치
    let same = write_plugin(&it, "same", "1.0.0", "A");
    install(&it, &same, "1.0.0");
    it.jobs.feed_tick();

    // Assert 1: 해시 같음 -> 표지·대기 작업 없음
    assert_eq!(id_hash(&it), hash);
    assert_eq!(
        (id_marker(&it), integ_pending(&it), integ_jobs(&it)),
        (None, 0, 0)
    );

    // Act 2: 버전은 그대로, 내용만 수정한 설치
    let edited = write_plugin(&it, "edited", "1.0.0", "C");
    install(&it, &edited, "1.0.0");

    // Assert 2: 해시가 바뀌고 표지가 생긴다 -> 재처리 -> 새 결과
    assert_ne!(id_hash(&it), hash);
    assert!(id_marker(&it).is_some());
    it.jobs.feed_tick();
    it.run(3);
    assert_eq!(it.kv(assets[1], "tag").as_deref(), Some("\"C\""));
}

#[test]
fn t_preproc_03_user_install_over_bundled_and_reinstall_bundled_requeue_only_when_content_differs()
{
    // Arrange: 동봉(상수 A)을 reconcile 로 설치(꺼진 채) — 완료된 작업 3건을 직접 심는다
    let it = Integ::new();
    let root = it.rt.src_root.join("bundled");
    fs::create_dir_all(&root).unwrap();
    let bundled = write_plugin(&it, "bundled/reproc", "1.0.0", "A");
    assert_eq!(it.rt.rt.reconcile_bundled(&root), 1);
    let assets: Vec<i64> = (0..3)
        .map(|i| it.rt.add_asset(&format!("b{i}.jpg")))
        .collect();
    it.rt.seed_data(ID, 0, &assets);
    it.rt
        .exec("UPDATE plugin_tasks SET status = 'done', done_revision = 1");
    let bundled_hash = id_hash(&it);
    assert!(bundled_hash.is_some() && id_marker(&it).is_none());

    // Act 1: 사용자가 수정본(상수 B)을 같은 id 로 설치 (출처 user)
    let user = write_plugin(&it, "user", "1.0.0", "B");
    install(&it, &user, "1.0.0");

    // Assert 1
    assert!(
        id_marker(&it).is_some(),
        "user install over bundled with different content"
    );
    assert_ne!(id_hash(&it), bundled_hash);

    // Act 2: 동봉본 다시 설치 — 내용이 사용자 수정본과 다르므로 표지를 새로 쓴다
    it.rt.exec(&format!(
        "DELETE FROM settings WHERE key = 'plugin_reprocess:{ID}'"
    ));
    it.rt
        .rt
        .reinstall_bundled(ID, "en")
        .expect("reinstall bundled");

    // Assert 2
    assert!(id_marker(&it).is_some());
    assert_eq!(id_hash(&it), bundled_hash, "back to the bundled content");

    // Act 3: 같은 동봉본을 또 다시 설치 — 내용 같음 -> 표지 없음
    it.rt.exec(&format!(
        "DELETE FROM settings WHERE key = 'plugin_reprocess:{ID}'"
    ));
    it.rt
        .rt
        .reinstall_bundled(ID, "en")
        .expect("reinstall bundled again");

    // Assert 3
    assert_eq!(id_marker(&it), None);

    // Act 4: 앱 업그레이드로 동봉본이 새 버전(상수 C) — reconcile 이 업그레이드
    fs::remove_dir_all(&bundled).unwrap();
    write_plugin(&it, "bundled/reproc", "1.0.1", "C");
    assert_eq!(it.rt.rt.reconcile_bundled(&root), 1);

    // Assert 4: 표지 -> 꺼진 플러그인이라 피드가 진행하지 않는다 (작업은 그대로 done)
    assert!(id_marker(&it).is_some());
    it.jobs.feed_tick();
    assert_eq!(
        (
            integ_pending(&it),
            integ_jobs(&it),
            id_marker(&it).is_some()
        ),
        (0, 0, true),
        "disabled bundled plugin: nothing is run or queued until it is enabled"
    );
}

#[test]
fn t_preproc_04_legacy_install_without_a_hash_is_backfilled_at_boot_without_requeue() {
    // Arrange: 해시 도입 전 설치처럼 해시 행을 지운다
    let mut it = Integ::new();
    let v1 = write_plugin(&it, "v1", "1.0.0", "A");
    install(&it, &v1, "1.0.0");
    let hash = id_hash(&it).unwrap();
    it.rt.exec(&format!(
        "DELETE FROM settings WHERE key = 'plugin_pkg_hash:{ID}'"
    ));

    // Act: 앱 재시작
    it.rt.reboot(Some(common_rt::worker_exe()), "0.2.0");

    // Assert: 디스크 내용으로 채워졌고(같은 값), 표지는 만들지 않는다
    assert_eq!(id_hash(&it), Some(hash));
    assert_eq!(id_marker(&it), None);

    // 같은 내용을 다시 설치해도 재처리는 없다
    install(&it, &v1, "1.0.0");
    assert_eq!(id_marker(&it), None);
}

#[test]
fn t_preproc_05_uninstall_drops_hash_and_marker_and_a_keep_data_reinstall_reprocesses() {
    // Arrange: 처리 완료 3건 + 변경 표지가 남은 상태
    let it = Integ::new();
    let v1 = write_plugin(&it, "v1", "1.0.0", "A");
    install(&it, &v1, "1.0.0");
    let assets = integ_processed(&it, 3);
    let v2 = write_plugin(&it, "v2", "1.0.1", "B");
    install(&it, &v2, "1.0.1");
    assert!(id_marker(&it).is_some());

    // Act 1: 데이터를 남기고 제거
    it.rt.rt.uninstall(ID, true).expect("uninstall keep data");

    // Assert 1: 설정 행(해시·표지)은 사라지고 작업 행은 남는다
    assert_eq!((id_hash(&it), id_marker(&it)), (None, None));
    assert_eq!(
        it.count("SELECT COUNT(*) FROM plugin_tasks WHERE status = 'done'"),
        3
    );

    // Act 2: 다시 설치 — 새 설치지만 레지스트리 행(남은 데이터)이 있어 표지를 쓴다
    install(&it, &v2, "1.0.1");

    // Assert 2
    assert!(id_marker(&it).is_some());
    it.jobs.feed_tick();
    it.run(3);
    assert!(
        assets
            .iter()
            .all(|a| it.kv(*a, "tag").as_deref() == Some("\"B\""))
    );
}
