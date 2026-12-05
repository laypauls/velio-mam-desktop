//! T-pdata-15: `plugin-data` 루트 자체가 재분석 지점(정션)일 때의 거부 — 정규화 비교(`confine`)는 링크 대상을 루트로 보므로
//! 삭제·정리·생성 경로는 루트 검사를 먼저 한다. 대상(원본 폴더 대역)은 한 바이트도 바뀌면 안 된다.
//!
//! 분류: Business rule(원본 보호) / Validation(루트 검사) / Boundary(루트 없음 = 정상). 정션 시험은 Windows 전용이다.

use std::fs;
use std::path::Path;

use mam_core::plugin_files::{LayoutError, PluginDataLayout};
use tempfile::TempDir;

const ID: &str = "com.example.p";

/// (상대 경로, 내용) 목록 — 폴더는 내용 없음
fn tree(root: &Path) -> Vec<(String, Option<Vec<u8>>)> {
    fn walk(dir: &Path, base: &Path, out: &mut Vec<(String, Option<Vec<u8>>)>) {
        for e in fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            let rel = p.strip_prefix(base).unwrap().to_string_lossy().into_owned();
            if p.is_dir() {
                out.push((rel, None));
                walk(&p, base, out);
            } else {
                out.push((rel, Some(fs::read(&p).unwrap())));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

#[test]
fn t_pdata_15_missing_or_plain_root_is_fine() {
    // Arrange / Act / Assert: 루트가 없어도(지연 생성), 일반 폴더여도 통과
    let tmp = TempDir::new().unwrap();
    let l = PluginDataLayout::new(tmp.path().join("plugin-data"));
    l.check_root().unwrap();
    l.remove_plugin_dir(ID).unwrap();
    l.sweep_trash().unwrap();
    fs::create_dir_all(l.root()).unwrap();
    l.check_root().unwrap();
    // 루트 자리가 파일이면 거부
    let file_root = PluginDataLayout::new(tmp.path().join("not-a-dir"));
    fs::write(file_root.root(), "x").unwrap();
    assert!(matches!(file_root.check_root(), Err(LayoutError::Escapes)));
    assert!(file_root.remove_plugin_dir(ID).is_err());
}

#[cfg(windows)]
mod junction_root {
    use super::*;

    fn junction(link: &Path, target: &Path) {
        let st = std::process::Command::new("cmd")
            .args(["/D", "/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .stdout(std::process::Stdio::null())
            .status()
            .expect("mklink");
        assert!(st.success());
    }

    /// 루트가 정션 → 대상에 플러그인 ID 폴더·단일 세그먼트 폴더·휴지통·잡파일이 있다
    fn junctioned() -> (TempDir, PluginDataLayout, std::path::PathBuf) {
        let tmp = TempDir::new().unwrap();
        let base = fs::canonicalize(tmp.path()).unwrap();
        let out = base.join("outside");
        for name in [ID, "vacation", "2024", ".trash"] {
            fs::create_dir_all(out.join(name).join("images")).unwrap();
            fs::write(out.join(name).join("images").join("a.webp"), name).unwrap();
            fs::write(out.join(name).join("settings.json"), name).unwrap();
        }
        fs::write(out.join("loose.txt"), "loose").unwrap();
        let root = base.join("plugin-data");
        junction(&root, &out);
        (tmp, PluginDataLayout::new(root), out)
    }

    #[test]
    fn t_pdata_15b_junctioned_root_refuses_remove_sweep_and_ensure_and_leaves_the_target_untouched()
    {
        // Arrange
        let (_t, l, out) = junctioned();
        let before = tree(&out);

        // Act / Assert
        assert!(matches!(l.check_root(), Err(LayoutError::ReparsePoint)));
        // 삭제: 실제 플러그인 폴더 이름도, 단일 세그먼트 이름도 지우지 않는다
        for id in [ID, "vacation", "2024"] {
            let e = l.remove_plugin_dir(id);
            // `vacation`·`2024` 는 ID 문법을 통과하는 이름이라 루트 검사가 막아야 한다
            assert_eq!(
                e.unwrap_err().kind(),
                std::io::ErrorKind::PermissionDenied,
                "{id}"
            );
        }
        assert_eq!(
            l.sweep_trash().unwrap_err().kind(),
            std::io::ErrorKind::PermissionDenied
        );
        // 생성·정리 경로도 사슬 검사에서 막힌다
        assert!(matches!(
            l.ensure_plugin_dir(ID),
            Err(LayoutError::ReparsePoint)
        ));
        assert!(matches!(
            l.ensure_images_dir(ID),
            Err(LayoutError::ReparsePoint)
        ));
        assert!(matches!(
            l.check_chain(ID, true),
            Err(LayoutError::ReparsePoint)
        ));
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        let r = mam_core::plugin_files::images::reconcile_plugin_images(&conn, &l, ID);
        assert!(matches!(
            r,
            Err(mam_core::plugin_files::images::ImageError::UnsafePath)
        ));

        // Assert: 대상 트리는 바이트 단위로 같고 정션도 그대로
        assert_eq!(tree(&out), before, "junction target must be unchanged");
        assert!(fs::symlink_metadata(l.root()).is_ok());
    }
}
