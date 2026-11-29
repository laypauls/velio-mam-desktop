//! 플러그인 적용 범위 관리 (T-pscope-30 ~ 33) — `set_scope`·`list` 의 `scope`·제거 시 정리·`keep_data` 재설치.
//!
//! 분류: Happy / Validation (빈 목록·없는 폴더·등록 해제 중 폴더·미설치) / Business rule (제거 정리, keepData 유지, 폴더 삭제 CASCADE 가
//! 목록에 반영). 실제 SQLite·실제 설치 흐름.

use crate::common_rt;

use common_rt::{EN, Rt};
use mam_plugin_runtime::{InstallError, PluginScope};

const ID: &str = "com.example.basic";

/// 관리 폴더 하나를 만든다 (`add_asset` 이 볼륨을 만든다)
fn folder(rt: &Rt, key: &str) -> i64 {
    rt.add_asset(&format!("{key}/seed.jpg"));
    rt.exec(&format!(
        "INSERT INTO managed_folders (volume_id, rel_root, path_key, display_path, created_at)
         SELECT volume_id, '{key}', '{key}', '{key}', 1 FROM volumes LIMIT 1"
    ));
    rt.count(&format!(
        "SELECT folder_id FROM managed_folders WHERE path_key = '{key}'"
    ))
}

fn installed() -> (Rt, std::path::PathBuf) {
    let rt = Rt::new();
    let basic = rt.fixture("basic", "basic");
    rt.install_basic(&basic);
    (rt, basic)
}

fn folders(ids: Vec<i64>) -> PluginScope {
    PluginScope::Folders { folder_ids: ids }
}

#[test]
fn t_pscope_30_installed_plugin_defaults_to_all_and_set_scope_returns_the_new_scope() {
    // Arrange
    let (rt, _b) = installed();
    let (f1, f2) = (folder(&rt, "p1"), folder(&rt, "p2"));
    assert_eq!(rt.rt.list(EN)[0].scope, PluginScope::All);
    assert_eq!(
        rt.count("SELECT COUNT(*) FROM plugin_scopes"),
        0,
        "읽기는 행을 만들지 않는다"
    );

    // Act
    let info = rt.rt.set_scope(ID, folders(vec![f2, f1]), EN).unwrap();
    let back = rt.rt.set_scope(ID, PluginScope::All, EN).unwrap();

    // Assert
    assert_eq!(info.scope, folders(vec![f1, f2]));
    assert_eq!(back.scope, PluginScope::All);
}

#[test]
fn t_pscope_31_set_scope_rejects_invalid_input_and_unknown_plugins_without_changing_state() {
    // Arrange: 폴더 하나는 등록 해제 중
    let (rt, _b) = installed();
    let (ok, removing) = (folder(&rt, "p1"), folder(&rt, "p2"));
    rt.exec(&format!(
        "UPDATE managed_folders SET enabled = 0 WHERE folder_id = {removing}"
    ));

    // Act / Assert
    assert!(matches!(
        rt.rt.set_scope(ID, folders(vec![]), EN),
        Err(InstallError::InvalidScope)
    ));
    assert!(matches!(
        rt.rt.set_scope(ID, folders(vec![ok, 9_999]), EN),
        Err(InstallError::InvalidScope)
    ));
    assert!(matches!(
        rt.rt.set_scope(ID, folders(vec![ok, removing]), EN),
        Err(InstallError::InvalidScope)
    ));
    assert!(matches!(
        rt.rt.set_scope("com.example.ghost", folders(vec![ok]), EN),
        Err(InstallError::NotInstalled)
    ));
    assert!(matches!(
        rt.rt.set_scope("a:b", PluginScope::All, EN),
        Err(InstallError::NotInstalled)
    ));
    assert_eq!(rt.count("SELECT COUNT(*) FROM plugin_scopes"), 0);
    assert_eq!(rt.rt.list(EN)[0].scope, PluginScope::All);
}

#[test]
fn t_pscope_32_deleting_the_selected_folder_shows_an_empty_selection_in_the_list() {
    // Arrange
    let (rt, _b) = installed();
    let f = folder(&rt, "p1");
    rt.rt.set_scope(ID, folders(vec![f]), EN).unwrap();

    // Act: 관리 폴더 등록 해제 (CASCADE)
    rt.exec(&format!(
        "DELETE FROM managed_folders WHERE folder_id = {f}"
    ));

    // Assert: 전체로 되돌아가지 않는다
    assert_eq!(rt.rt.list(EN)[0].scope, folders(vec![]));
}

#[test]
fn t_pscope_33_uninstall_removes_scope_rows_unless_keep_data_and_reinstall_keeps_the_scope() {
    // Arrange
    let (rt, basic) = installed();
    let f = folder(&rt, "p1");
    rt.rt.set_scope(ID, folders(vec![f]), EN).unwrap();

    // Act 1: keepData 제거 -> 범위 유지, 재설치 후에도 같다
    rt.rt.uninstall(ID, true).unwrap();
    let kept = rt.count("SELECT COUNT(*) FROM plugin_scopes")
        + rt.count("SELECT COUNT(*) FROM plugin_scope_folders");
    rt.install_basic(&basic);

    // Assert 1
    assert_eq!(kept, 2);
    assert_eq!(rt.rt.list(EN)[0].scope, folders(vec![f]));

    // Act 2: 데이터까지 제거
    rt.rt.uninstall(ID, false).unwrap();

    // Assert 2: 범위 행이 모두 지워지고 관리 폴더는 그대로
    assert_eq!(rt.count("SELECT COUNT(*) FROM plugin_scopes"), 0);
    assert_eq!(rt.count("SELECT COUNT(*) FROM plugin_scope_folders"), 0);
    assert_eq!(rt.count("SELECT COUNT(*) FROM managed_folders"), 1);
}
