//! 통합 테스트 등록 가드 — 각 크레이트의 `tests/it.rs` 가 `#[path = "../../test_registration.rs"]` 로 가져온다.
//!
//! `autotests = false` 라서 `tests/it.rs` 에 `mod` 로 등록하지 않았거나 `Cargo.toml` 에 `[[test]]` 예외로 올리지 않은
//! `tests/*.rs` 는 조용히 실행되지 않는다. 여기서 그런 파일을 찾아 실패시킨다.
//! 분류: Validation

use std::fs;
use std::path::Path;

/// 읽자마자 `\r\n` → `\n` 정규화 — 새로 만든 파일은 커밋 전까지 CRLF 일 수 있다
fn read(path: &Path) -> String {
    fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
        .replace("\r\n", "\n")
}

/// T-testreg-01: tests/ 직속 `*.rs` 는 모두 it.rs 의 `mod` 선언이거나 Cargo.toml 의 `[[test]]` path 여야 한다
#[test]
fn t_testreg_01_every_tests_file_is_registered() {
    // Arrange
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let it = read(&root.join("tests/it.rs"));
    let manifest = read(&root.join("Cargo.toml"));
    let declared: Vec<&str> = it
        .lines()
        .filter_map(|l| l.trim().strip_prefix("mod "))
        .filter_map(|r| r.split(';').next())
        .collect();

    // Act: 하위 디렉터리(common/, fixtures/ 등 헬퍼)는 테스트 파일이 아니므로 건너뛴다
    let mut unregistered = Vec::new();
    for entry in fs::read_dir(root.join("tests")).expect("read tests dir") {
        let path = entry.expect("dir entry").path();
        if !path.is_file() || path.extension().is_none_or(|e| e != "rs") {
            continue;
        }
        let file = path.file_name().unwrap().to_string_lossy().into_owned();
        let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
        if file == "it.rs" {
            continue;
        }
        let is_mod = declared.contains(&stem.as_str());
        let is_exception = manifest.contains(&format!("path = \"tests/{file}\""));
        if !is_mod && !is_exception {
            unregistered.push(file);
        }
    }

    // Assert
    assert!(
        unregistered.is_empty(),
        "tests/ 에 등록되지 않은 파일(실행되지 않음): {unregistered:?} — tests/it.rs 에 `mod <이름>;` 을 추가하거나 \
         Cargo.toml 에 [[test]] 예외로 등록하세요"
    );
}
