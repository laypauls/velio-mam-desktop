//! 보강 provider 런타임 통합 (T-penrich-07 실제 런타임 판 / 11 / 12 + 레지스트리 동기화·끝까지 흐름) — 실제 `PluginRuntime`·실제 워커·실제 SQLite.
//! 픽스처: 구성 플러그인 `tests/fixtures/jobs/enrich_sm`(shape `series`, `attrs` 를 낸다) · 보강 플러그인 `tests/fixtures/jobs/enrich_e`(입력 검증 후 `{}`,
//! 제목이 `slow` 로 시작하면 호출 타임아웃).
//!
//! 분류: Business rule(Q6 켜기 충돌·게이트 = 켜짐 ∧ Ok ∧ 동의·레지스트리 동기화) / External(실제 워커의 타임아웃 결함 → 차단기) /
//! Happy(구성 기록 → 같은 트랜잭션 touch → 디스패처 → 노드 입력 검증)

use crate::common_integ::Integ;
use crate::common_rt::{EN, copy_dir};

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use mam_db::Priority;
use mam_db::plugin_registry;
use mam_db::plugin_struct::nodes::{PathStep, ensure_path};
use mam_plugin_runtime::runtime::TestKnobs;
use mam_plugin_runtime::{ChangeReason, InstallError};

const SM: &str = "com.example.enrichsm";
const E1: &str = "com.example.enrich1";
const E2: &str = "com.example.enrich2";

fn fixture(it: &Integ, name: &str, dest: &str) -> PathBuf {
    let from = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("jobs")
        .join(name);
    let dir = it.rt.src_root.join(dest);
    copy_dir(&from, &dir);
    dir
}

fn install_sm(it: &Integ) {
    let dir = fixture(it, "enrich_sm", "sm");
    it.rt
        .rt
        .install(&dir, SM, "1.0.0", vec!["asset.read.metadata".into()], EN)
        .expect("install the structure fixture");
}

/// 보강 플러그인 — `meta.tmdb` 는 동의로만 허용되므로 설치 직후에는 허용되지 않는다
fn install_e(it: &Integ, id: &str) {
    let dir = fixture(it, "enrich_e", id);
    if id != E1 {
        it.rt.patch(&dir, "plugin.json", |t| t.replace(E1, id));
    }
    it.rt
        .rt
        .install(&dir, id, "1.0.0", vec![], EN)
        .expect("install the enrichment fixture");
}

/// 동의가 하는 일 — 허용 행에 `meta.tmdb` 를 더하고 런타임에 반영 (`tmdb_set_consent` 와 같은 결과, 재처리 표지는 쓰지 않는다)
fn consent(it: &Integ, id: &str) {
    it.rt.exec(&format!(
        "INSERT INTO settings (key, value) VALUES ('plugin_granted:{id}', '[\"meta.tmdb\"]')
         ON CONFLICT(key) DO UPDATE SET value = excluded.value"
    ));
    it.rt.rt.reload_granted(id).unwrap();
}

/// SM 의 1단 노드를 DB 에 직접 만든다 (구성 기록을 거치지 않아 touch 없음 — 시드가 채운다)
fn add_node(it: &Integ, key: &str, title: &str) {
    let (key, title) = (key.to_owned(), title.to_owned());
    it.rt
        .pool
        .write(Priority::High, move |c| {
            let tx = c.transaction()?;
            let pr = plugin_registry::ensure(&tx, SM).unwrap();
            let vr = plugin_registry::ensure_provider(&tx, pr, "series")?;
            ensure_path(
                &tx,
                pr,
                vr,
                &[PathStep {
                    key: &key,
                    title: &title,
                    sort_key: None,
                }],
                1,
            )
            .unwrap();
            tx.commit()?;
            Ok(())
        })
        .unwrap();
}

fn pairs(it: &Integ) -> Vec<(String, String)> {
    it.rt
        .rt
        .gateway()
        .enrich_targets()
        .active_pairs()
        .into_iter()
        .map(|(e, t)| (e.plugin, t.plugin))
        .collect()
}

/// `(key_path, status, attempts, last_error)` — E 의 보강 작업
fn tasks(it: &Integ) -> Vec<(String, String, i64, Option<String>)> {
    it.rt
        .pool
        .read(|c| {
            let mut st = c.prepare(
                "SELECT key_path, status, attempts, last_error FROM plugin_enrich_tasks ORDER BY key_path",
            )?;
            let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .unwrap()
}

fn enabled(it: &Integ, id: &str) -> bool {
    it.rt
        .rt
        .list(EN)
        .into_iter()
        .find(|p| p.id == id)
        .unwrap()
        .enabled
}

#[test]
fn t_penrich_reg_10_registry_follows_consent_enable_and_uninstall_of_the_real_runtime() {
    // Arrange — 구성 SM + 보강 E1 (동의 전)
    let it = Integ::new();
    install_sm(&it);
    install_e(&it, E1);
    let targets = it.rt.rt.gateway().enrich_targets();

    // Act + Assert — 선언은 있지만(대상 목록·상태 집계용) 동의 전이라 디스패치 쌍은 없다
    assert_eq!(targets.enrichers().len(), 1);
    assert!(!targets.enrichers()[0].active);
    assert!(pairs(&it).is_empty());
    // 동의 → 켜진 쌍
    consent(&it, E1);
    assert_eq!(pairs(&it), vec![(E1.to_owned(), SM.to_owned())]);
    // 보강자를 끄면 사라지고, 켜면 돌아온다
    it.rt.rt.set_enabled(E1, false, EN).unwrap();
    assert!(pairs(&it).is_empty());
    it.rt.rt.set_enabled(E1, true, EN).unwrap();
    assert_eq!(pairs(&it).len(), 1);
    // 대상 구성을 끄면 쌍이 없다 (선언은 남아 상태 집계가 계속 대상 트리를 안다)
    it.rt.rt.set_enabled(SM, false, EN).unwrap();
    assert!(pairs(&it).is_empty());
    it.rt.rt.set_enabled(SM, true, EN).unwrap();
    assert_eq!(pairs(&it).len(), 1);
    // 동의 철회(허용 해제) → 쌍이 사라진다
    it.rt.exec(&format!(
        "UPDATE settings SET value = '[]' WHERE key = 'plugin_granted:{E1}'"
    ));
    it.rt.rt.reload_granted(E1).unwrap();
    assert!(pairs(&it).is_empty());
    // 제거하면 선언도 사라진다
    it.rt.rt.uninstall(E1, false).unwrap();
    assert!(targets.enrichers().is_empty());
}

#[test]
fn t_penrich_11_enabling_a_second_enricher_with_the_same_shape_and_source_is_refused_until_the_first_is_disabled()
 {
    // Arrange — 같은 `(targetShape, source)` 보강자 둘 (둘 다 설치 직후라 켜져 있다)
    let it = Integ::new();
    install_sm(&it);
    install_e(&it, E1);
    // 켠 채 설치는 같은 쌍의 켜진 보강자가 있으면 거부된다(T-penrich-11b) — E1 을 잠시 끄고 E2 를 설치한 뒤 되돌린다
    it.rt.rt.set_enabled(E1, false, EN).unwrap();
    install_e(&it, E2);
    it.rt.rt.set_enabled(E2, false, EN).unwrap();
    it.rt.rt.set_enabled(E1, true, EN).unwrap();
    assert!(enabled(&it, E1) && !enabled(&it, E2));

    // Act — E1 이 켜져 있는 동안 E2 를 켠다
    let refused = it.rt.rt.set_enabled(E2, true, EN);

    // Assert — 거부, 켜지지 않았고 저장도 바뀌지 않았다
    assert!(
        matches!(refused, Err(InstallError::EnrichmentConflict)),
        "{refused:?}"
    );
    assert!(!enabled(&it, E2));
    assert_eq!(
        it.rt.setting(&format!("plugin_enabled:{E2}")).as_deref(),
        Some("false")
    );
    // 끄는 것·다른 종류 플러그인(구성)을 켜는 것은 충돌이 아니다
    it.rt.rt.set_enabled(SM, false, EN).unwrap();
    it.rt.rt.set_enabled(SM, true, EN).unwrap();
    it.rt.rt.set_enabled(E1, true, EN).unwrap();

    // Act 2 — E1 을 끈 뒤 E2 를 켠다
    it.rt.rt.set_enabled(E1, false, EN).unwrap();
    it.rt.rt.set_enabled(E2, true, EN).unwrap();

    // Assert 2 — 허용, 이제 E1 이 거부된다 (원천당 켜진 보강자는 1개)
    assert!(enabled(&it, E2) && !enabled(&it, E1));
    assert!(matches!(
        it.rt.rt.set_enabled(E1, true, EN),
        Err(InstallError::EnrichmentConflict)
    ));
}

#[test]
fn t_penrich_07_real_runtime_gate_off_has_no_tasks_no_invocations_and_gate_on_runs_the_provider_with_node_input()
 {
    // Arrange — 노드가 이미 있다. E 는 설치됐지만 동의 전
    let it = Integ::new();
    install_sm(&it);
    install_e(&it, E1);
    add_node(&it, "forest", "Forest");

    // Act 1 — 게이트 OFF: 디스패처를 돌려도
    it.jobs.enrich_tick();
    it.jobs.enrich_tick();

    // Assert 1 — 작업도 TMDB 요청도 없다
    assert!(tasks(&it).is_empty());
    assert_eq!(it.count("SELECT COUNT(*) FROM tmdb_requests"), 0);

    // Act 2 — 동의 → 시드가 기존 노드의 작업을 만들고 실제 워커가 보강 provider 를 부른다
    consent(&it, E1);
    it.jobs.enrich_tick();

    // Assert 2 — 픽스처 JS 가 입력(kind·shape·revision·노드·자산 없음)을 검증하고 `{}` 를 돌려줬다 → 작업 완료, 연결 없음
    assert_eq!(tasks(&it), vec![("forest".into(), "done".into(), 0, None)]);
    assert_eq!(it.count("SELECT COUNT(*) FROM tmdb_links"), 0);
    let _ = it
        .rt
        .rt
        .host_for_test(E1)
        .expect("the worker was started for E");
}

#[test]
fn t_penrich_01_end_to_end_structure_record_touches_in_the_same_transaction_and_the_dispatcher_runs()
 {
    // Arrange — 동의가 이미 있다 (E 켜짐 ∧ 허용). 자산 1개
    let it = Integ::new();
    install_sm(&it);
    install_e(&it, E1);
    consent(&it, E1);
    let asset = it.rt.add_asset("Shows/forest_01.jpg");
    it.edit(asset, "t0");
    it.jobs.feed_tick();

    // Act 1 — 구성 작업 실행 (실제 워커 · `attrs` 가 shape 선언 덕에 기록된다)
    let done = it.run(1);

    // Assert 1 — 시즌·회차 번호 기록 (권한 없이), 노드 생성이 같은 트랜잭션에서 보강 작업을 touch
    assert!(
        matches!(done[0], Ok(mam_core::jobs::JobOutcome::Done)),
        "{done:?}"
    );
    assert_eq!(it.count("SELECT COUNT(*) FROM tmdb_season_refs"), 1);
    assert_eq!(it.count("SELECT COUNT(*) FROM tmdb_episode_refs"), 1);
    assert_eq!(
        tasks(&it),
        vec![("forest".into(), "pending".into(), 0, None)]
    );

    // Act 2 — 디스패처
    it.jobs.enrich_tick();

    // Assert 2
    assert_eq!(tasks(&it), vec![("forest".into(), "done".into(), 0, None)]);
}

#[test]
fn t_penrich_12_three_faults_auto_disable_only_the_enricher_and_the_structure_plugin_stays_enabled()
{
    // Arrange — 호출 타임아웃을 줄인다. 제목이 `slow` 인 노드 3개 → 호출마다 타임아웃 결함
    let it = Integ::new();
    it.rt.rt.set_test_knobs(TestKnobs {
        host_tweak: Some(Arc::new(|c| c.call_timeout = Duration::from_millis(400))),
        ..TestKnobs::default()
    });
    install_sm(&it);
    install_e(&it, E1);
    consent(&it, E1);
    for n in 1..=3 {
        add_node(&it, &format!("slow{n}"), &format!("slow {n}"));
    }
    let events_before = it.rt.events().len();

    // Act — 한 틱에 3건이 모두 시간 초과
    it.jobs.enrich_tick();

    // Assert — 보강자 E 만 자동 비활성(저장·허용 닫힘·알림 1회), 구성 SM 은 켜진 채. 작업은 대기로 남았다(시도 1)
    assert_eq!(
        it.rt.setting(&format!("plugin_enabled:{E1}")).as_deref(),
        Some("false")
    );
    assert_eq!(
        it.rt.setting(&format!("plugin_enabled:{SM}")).as_deref(),
        Some("true")
    );
    assert!(!enabled(&it, E1) && enabled(&it, SM));
    let auto: Vec<_> = it.rt.events()[events_before..]
        .iter()
        .filter(|e| e.1 == ChangeReason::AutoDisabled)
        .cloned()
        .collect();
    assert_eq!(auto, vec![(E1.to_owned(), ChangeReason::AutoDisabled)]);
    assert!(
        pairs(&it).is_empty(),
        "the registry dropped the disabled enricher"
    );
    let rows = tasks(&it);
    assert_eq!(rows.len(), 3);
    assert!(
        rows.iter()
            .all(|r| r.1 == "pending" && r.2 <= 1 && r.3.is_none()),
        "{rows:?}"
    );

    // 꺼진 뒤의 틱은 아무것도 부르지 않는다
    it.jobs.enrich_tick();
    assert!(rows.iter().zip(tasks(&it)).all(|(a, b)| *a == b));
}
