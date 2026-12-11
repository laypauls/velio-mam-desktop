//! 동봉 처음 설치 규칙 Q2 (T-pbundled-22 ~ 22f) — series-mapper 는 새 설치에서 **켜진 채·로컬 권한 허용**으로 설치되고,
//! 기존 설치·다시 설치·tmdb 는 이전 규칙(보존·꺼짐·권한 0)을 따른다. 실제 SQLite·실제 설치 흐름·저장소의 실제 동봉 폴더.
//!
//! 분류: Business rule(새 설치 기본값·기존 사용자 보존·데이터 초기화·다시 설치) / Boundary(동의 전용 권한 선언 → 기존 B1) / Happy

use crate::common_rt::{EN, Rt, snapshot};
use crate::common_split::*;

use mam_plugin_runtime::install::bundled::ENABLED_ON_FIRST_INSTALL;
use mam_plugin_runtime::{ChangeReason, Origin, Permission};

fn fresh() -> (Rt, std::path::PathBuf) {
    let rt = Rt::with(None, "0.2.0");
    (
        rt,
        repo_plugin("series-mapper").parent().unwrap().to_path_buf(),
    )
}

#[test]
fn t_pbundled_22_a_fresh_db_installs_series_mapper_enabled_with_its_local_grants() {
    // Arrange
    let (rt, root) = fresh();
    let before = snapshot(&repo_plugin("series-mapper"));

    // Act
    rt.rt.reconcile_bundled(&root);

    // Assert — 켜짐 + 선언한 로컬 권한 2개 허용 + 출처 동봉, 동의 행 없음
    let p = rt.rt.list(EN).into_iter().find(|p| p.id == SM).unwrap();
    assert_eq!((p.enabled, p.origin), (true, Origin::Bundled));
    assert_eq!(
        p.granted,
        vec![Permission::AssetReadMetadata, Permission::AssetReadLocation]
    );
    assert_eq!(
        rt.setting(&format!("plugin_enabled:{SM}")).as_deref(),
        Some("true")
    );
    assert_eq!(
        rt.setting(&format!("plugin_granted:{SM}")).as_deref(),
        Some("[\"asset.read.location\",\"asset.read.metadata\"]")
    );
    assert_eq!(
        rt.setting(&format!("plugin_origin:{SM}")).as_deref(),
        Some("bundled")
    );
    assert_eq!(rt.setting(&format!("plugin_meta_consent:{SM}")), None);
    assert!(
        rt.events()
            .contains(&(SM.to_owned(), ChangeReason::Installed))
    );
    assert!(
        rt.hooks
            .installed
            .lock()
            .unwrap()
            .contains(&(SM.to_owned(), true))
    );
    assert_eq!(ENABLED_ON_FIRST_INSTALL, [SM]);
    assert_eq!(
        snapshot(&repo_plugin("series-mapper")),
        before,
        "the bundled source is only read"
    );
}

#[test]
fn t_pbundled_22b_existing_install_rows_keep_their_on_off_state_and_grants() {
    // Arrange (i) — 같은 4.0.0 설치를 사용자가 끄고 허용을 모두 뺐다
    let (rt, root) = fresh();
    rt.rt.reconcile_bundled(&root);
    rt.rt.set_enabled(SM, false, EN).unwrap();
    rt.rt.grant_permissions(SM, vec![], EN).unwrap();
    rt.events.lock().unwrap().clear();

    // Act (i) — 앱 재시작
    let changed = rt.rt.reconcile_bundled(&root);

    // Assert (i) — 설치 행이 있으므로 B1 이 아니다: 꺼진 채·허용 0 그대로, 알림 없음
    let p = rt.rt.list(EN).into_iter().find(|p| p.id == SM).unwrap();
    assert!(!p.enabled && p.granted.is_empty());
    assert_eq!(
        rt.setting(&format!("plugin_enabled:{SM}")).as_deref(),
        Some("false")
    );
    assert!(
        rt.events().iter().all(|(id, _)| id != SM),
        "{:?}",
        rt.events()
    );
    assert!(
        changed <= 1,
        "only tmdb may change on this start (if at all)"
    );

    // Arrange (ii) — 3.0.0 시절 설치(꺼짐)를 가진 기존 사용자가 4.0.0 으로 올라온다
    let w = old_app(Old {
        consent: false,
        enabled: false,
    });
    w.upgrade(true);

    // Act (ii)
    w.reconcile();

    // Assert (ii) — 업그레이드는 켬/끔을 바꾸지 않는다 (꺼져 있었으면 꺼진 채)
    assert_eq!(w.info(SM).version, "4.0.0");
    assert!(!w.info(SM).enabled);
    assert_eq!(w.row("plugin_enabled", SM).as_deref(), Some("false"));
}

#[test]
fn t_pbundled_22c_after_a_data_reset_the_empty_db_counts_as_a_new_install() {
    // Arrange — 설치 → 사용자가 제거(제거 기억) → 다음 시작은 다시 설치하지 않는다
    let (mut rt, root) = fresh();
    rt.rt.reconcile_bundled(&root);
    rt.rt.uninstall(SM, false).unwrap();
    rt.rt.reconcile_bundled(&root);
    assert!(
        rt.rt.list(EN).iter().all(|p| p.id != SM),
        "precondition: B3 skips a removed bundled plugin"
    );

    // Act — 데이터 초기화(설정 행 비움 = 제거 기억도 사라짐) 뒤 시작
    rt.exec("DELETE FROM settings");
    rt.reboot(None, "0.2.0");
    rt.rt.reconcile_bundled(&root);

    // Assert — 다시 켜진 채 설치된다
    let p = rt.rt.list(EN).into_iter().find(|p| p.id == SM).unwrap();
    assert!(p.enabled);
    assert_eq!(p.granted.len(), 2);
}

#[test]
fn t_pbundled_22d_tmdb_is_installed_disabled_with_zero_grants() {
    // Arrange / Act
    let (rt, root) = fresh();
    rt.rt.reconcile_bundled(&root);

    // Assert — 동의 전용 권한(meta.tmdb)을 선언한 보강 플러그인은 기존 B1(꺼짐·권한 0)
    let p = rt.rt.list(EN).into_iter().find(|p| p.id == E).unwrap();
    assert_eq!((p.enabled, p.origin), (false, Origin::Bundled));
    assert!(p.granted.is_empty());
    assert_eq!(p.permissions, vec![Permission::MetaTmdb]);
    assert_eq!(
        rt.setting(&format!("plugin_enabled:{E}")).as_deref(),
        Some("false")
    );
    assert_eq!(
        rt.setting(&format!("plugin_granted:{E}")).as_deref(),
        Some("[]")
    );
}

#[test]
fn t_pbundled_22e_a_manifest_that_declares_a_consent_only_permission_falls_back_to_disabled_without_grants()
 {
    // Arrange — 같은 id(series-mapper)지만 3.0.0 고정본은 `meta.tmdb` 를 선언한다
    let rt = Rt::with(None, "0.2.0");
    let root = rt.src_root.join("bundled");
    copy_plugin(&sm3_dir(), &root.join("series-mapper"));

    // Act
    rt.rt.reconcile_bundled(&root);

    // Assert — 예외 목록에 있어도 동의 전용 권한이 있으면 기존 B1
    let p = rt.rt.list(EN).into_iter().find(|p| p.id == SM).unwrap();
    assert!(p.permissions.contains(&Permission::MetaTmdb));
    assert!(!p.enabled && p.granted.is_empty());
}

#[test]
fn t_pbundled_22f_reinstall_bundled_still_installs_disabled() {
    // Arrange — 새 설치로 켜져 있다
    let (rt, root) = fresh();
    rt.rt.reconcile_bundled(&root);
    assert!(
        rt.rt
            .list(EN)
            .into_iter()
            .find(|p| p.id == SM)
            .unwrap()
            .enabled
    );

    // Act — 사용자의 "기본값으로 다시 설치"
    let info = rt.rt.reinstall_bundled(SM, EN).unwrap();

    // Assert — 명시적 동작이라 꺼진 채 (허용은 기존 ∩ 선언)
    assert!(!info.enabled);
    assert_eq!(info.granted.len(), 2);
}
