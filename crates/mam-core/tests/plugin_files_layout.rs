//! T-pdata-10 ~ 12: 플러그인 데이터 레이아웃 — ID 검사, 재분석 지점(정션) 거부, 한정 삭제·휴지통 정리.
//!
//! 분류: Validation / Business rule(원본·밖 경로 보호) / Boundary(없는 경로). 정션 시험은 Windows 전용이다.

use std::fs;
use std::path::Path;

use mam_core::plugin_files::images::ImageId;
use mam_core::plugin_files::{
    IMAGES_DIR, LayoutError, PluginDataLayout, SETTINGS_FILE, TRASH_DIR, is_valid_plugin_id,
};
use tempfile::TempDir;

const ID: &str = "com.example.p";

fn layout() -> (TempDir, PluginDataLayout) {
    let tmp = TempDir::new().unwrap();
    let root = fs::canonicalize(tmp.path()).unwrap().join("plugin-data");
    fs::create_dir_all(&root).unwrap();
    (tmp, PluginDataLayout::new(root))
}

#[cfg(windows)]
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

/// 정션 대상(MAMData 밖 — 원본 폴더 대역)
fn outside(tmp: &TempDir) -> std::path::PathBuf {
    let dir = tmp.path().join("outside");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("keep.txt"), "keep").unwrap();
    dir
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn t_pdata_10_invalid_ids_are_rejected_everywhere() {
    // Arrange
    let (_t, l) = layout();
    let id129 = "a".repeat(129);
    let bad = [
        "",
        "..",
        "a/b",
        "a\\b",
        "C:",
        "CON.x",
        "con",
        "nul.txt",
        "com1",
        "lpt9.a",
        "Com.Example",
        "a..b",
        ".hidden",
        "trail.",
        "한글",
        "a b",
        "a:b",
        &id129,
    ];

    for id in bad {
        // Act / Assert
        assert!(!is_valid_plugin_id(id), "{id:?}");
        assert!(
            matches!(l.plugin_dir(id), Err(LayoutError::InvalidPluginId)),
            "{id:?}"
        );
        assert!(matches!(
            l.settings_file(id),
            Err(LayoutError::InvalidPluginId)
        ));
        assert!(matches!(
            l.images_dir(id),
            Err(LayoutError::InvalidPluginId)
        ));
        assert!(matches!(
            l.ensure_plugin_dir(id),
            Err(LayoutError::InvalidPluginId)
        ));
        assert!(matches!(
            l.ensure_images_dir(id),
            Err(LayoutError::InvalidPluginId)
        ));
        assert!(matches!(
            l.check_chain(id, true),
            Err(LayoutError::InvalidPluginId)
        ));
        assert!(l.remove_plugin_dir(id).is_err());
    }
    assert!(
        names(l.root()).is_empty(),
        "nothing may be created for invalid ids"
    );
}

#[test]
fn t_pdata_10b_valid_ids_map_to_fixed_paths() {
    let (_t, l) = layout();
    for id in ["a", "com.example.p", "x-y.z9", "x.con", &"a".repeat(128)] {
        assert!(is_valid_plugin_id(id), "{id}");
    }
    let image = ImageId::parse(&"ab".repeat(16)).unwrap();
    assert_eq!(
        l.settings_file(ID).unwrap(),
        l.root().join(ID).join(SETTINGS_FILE)
    );
    assert_eq!(
        l.image_file(ID, &image).unwrap(),
        l.root()
            .join(ID)
            .join(IMAGES_DIR)
            .join(format!("{image}.webp"))
    );
    assert!(ImageId::parse(&"AB".repeat(16)).is_none());
    assert!(ImageId::parse(&"ab".repeat(15)).is_none());
}

#[test]
fn t_pdata_10c_ensure_creates_lazily_and_is_idempotent() {
    let (_t, l) = layout();
    assert!(
        l.check_chain(ID, true).is_ok(),
        "missing chain is fine for reads"
    );
    assert!(!l.root().join(ID).exists());

    let images = l.ensure_images_dir(ID).unwrap();
    l.ensure_images_dir(ID).unwrap();
    l.ensure_plugin_dir(ID).unwrap();

    assert!(images.is_dir());
    assert!(l.check_chain(ID, true).is_ok());
}

#[cfg(windows)]
#[test]
fn t_pdata_11_junctions_are_refused_and_their_targets_untouched() {
    // Arrange: <id> 가 정션
    let (t, l) = layout();
    let out = outside(&t);
    junction(&l.root().join(ID), &out);

    // Act / Assert
    assert!(matches!(
        l.ensure_plugin_dir(ID),
        Err(LayoutError::ReparsePoint)
    ));
    assert!(matches!(
        l.ensure_images_dir(ID),
        Err(LayoutError::ReparsePoint)
    ));
    assert!(matches!(
        l.check_chain(ID, false),
        Err(LayoutError::ReparsePoint)
    ));
    assert!(matches!(
        l.check_chain(ID, true),
        Err(LayoutError::ReparsePoint)
    ));
    assert_eq!(names(&out), vec!["keep.txt"]);

    // Arrange: <id> 는 진짜 폴더, images 가 정션
    let id2 = "com.example.q";
    fs::create_dir_all(l.root().join(id2)).unwrap();
    junction(&l.root().join(id2).join(IMAGES_DIR), &out);

    // Act / Assert
    assert!(l.check_chain(id2, false).is_ok());
    assert!(matches!(
        l.check_chain(id2, true),
        Err(LayoutError::ReparsePoint)
    ));
    assert!(matches!(
        l.ensure_images_dir(id2),
        Err(LayoutError::ReparsePoint)
    ));
    let image = ImageId::parse(&"cd".repeat(16)).unwrap();
    assert!(l.remove_image_file(id2, &image).is_err());
    assert_eq!(
        names(&out),
        vec!["keep.txt"],
        "target folder must be unchanged"
    );
}

#[test]
fn t_pdata_12_remove_deletes_only_inside_and_missing_is_ok() {
    // Arrange
    let (t, l) = layout();
    let out = outside(&t);
    l.ensure_images_dir(ID).unwrap();
    fs::write(l.settings_file(ID).unwrap(), "{}").unwrap();
    fs::write(l.images_dir(ID).unwrap().join("x.webp"), "x").unwrap();
    let other = "com.example.q";
    l.ensure_plugin_dir(other).unwrap();
    fs::write(l.settings_file(other).unwrap(), "{}").unwrap();

    // Act
    l.remove_plugin_dir(ID).unwrap();
    l.remove_plugin_dir(ID).unwrap(); // 없는 경로 Ok
    l.remove_plugin_dir("com.example.never").unwrap();

    // Assert
    assert!(!l.root().join(ID).exists());
    assert!(
        l.settings_file(other).unwrap().exists(),
        "other plugin untouched"
    );
    assert!(
        !l.root().join(TRASH_DIR).exists() || names(&l.root().join(TRASH_DIR)).is_empty(),
        "trash must be emptied"
    );
    assert_eq!(names(&out), vec!["keep.txt"]);
    // 루트·밖을 가리키는 이름은 ID 문법이 거부한다
    for evil in ["..", ".", "", "../outside"] {
        assert!(l.remove_plugin_dir(evil).is_err());
    }
    assert_eq!(names(&out), vec!["keep.txt"]);
    assert!(l.root().exists());
}

#[cfg(windows)]
#[test]
fn t_pdata_12b_junction_removal_deletes_the_link_only_even_when_nested() {
    // Arrange: <id> 자체가 정션
    let (t, l) = layout();
    let out = outside(&t);
    junction(&l.root().join(ID), &out);

    // Act
    l.remove_plugin_dir(ID).unwrap();

    // Assert
    assert!(!l.root().join(ID).exists());
    assert_eq!(names(&out), vec!["keep.txt"]);

    // Arrange: <id>/images 가 정션 (폴더를 통째로 지울 때 따라가면 안 된다)
    let id2 = "com.example.q";
    fs::create_dir_all(l.root().join(id2)).unwrap();
    junction(&l.root().join(id2).join(IMAGES_DIR), &out);

    // Act
    l.remove_plugin_dir(id2).unwrap();

    // Assert
    assert!(!l.root().join(id2).exists());
    assert_eq!(names(&out), vec!["keep.txt"]);
    assert_eq!(fs::read_to_string(out.join("keep.txt")).unwrap(), "keep");
}

#[test]
fn t_pdata_12c_sweep_trash_clears_leftovers_and_tolerates_missing_trash() {
    // Arrange
    let (t, l) = layout();
    l.sweep_trash().unwrap(); // 없음 Ok
    let out = outside(&t);
    let trash = l.root().join(TRASH_DIR);
    fs::create_dir_all(trash.join("x-1-1").join("images")).unwrap();
    fs::write(trash.join("x-1-1").join("images").join("a.webp"), "a").unwrap();
    fs::write(trash.join("stray.txt"), "s").unwrap();
    #[cfg(windows)]
    junction(&trash.join("x-1-1").join("link"), &out);
    l.ensure_plugin_dir(ID).unwrap();

    // Act
    l.sweep_trash().unwrap();

    // Assert
    assert!(!trash.exists());
    assert!(
        l.root().join(ID).exists(),
        "live plugin folders are never swept"
    );
    assert_eq!(names(&out), vec!["keep.txt"]);
}
