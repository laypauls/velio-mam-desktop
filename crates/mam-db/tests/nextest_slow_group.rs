//! nextest 느린 그룹 가드 — `.config/nextest.toml` 의 `test(=<모듈>::<함수>)` 이름이 실제 테스트 함수인지 검사한다.
//!
//! 이름이 틀리면 default 프로파일에서 조용히 0건이 제외돼 느린 테스트가 다시 일상 실행에 섞인다.
//! 소스 정적 검사 — 이름 변경·삭제를 잡는다. 이 파일의 테스트는 느린 그룹에 넣지 않는다.
//! 분류: Validation / Business rule

use std::fs;
use std::path::{Path, PathBuf};

/// 읽자마자 `\r\n` → `\n` 정규화 — 새로 만든 파일은 커밋 전까지 CRLF 일 수 있다
fn read(path: &Path) -> String {
    fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
        .replace("\r\n", "\n")
}

/// 주석(`#`)이 아닌 줄의 `test(=<이름>)` 에서 이름을 모은다
fn slow_names(toml: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in toml.lines().filter(|l| !l.trim_start().starts_with('#')) {
        let mut rest = line;
        while let Some(i) = rest.find("test(=") {
            let tail = &rest[i + "test(=".len()..];
            let end = tail.find(')').unwrap_or(tail.len());
            out.push(tail[..end].trim().to_string());
            rest = &tail[end..];
        }
    }
    out
}

fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            let n = p.file_name().unwrap().to_string_lossy();
            if n != "target" && n != "node_modules" {
                collect_rs(&p, out);
            }
        } else if p.extension().is_some_and(|e| e == "rs") {
            out.push(p);
        }
    }
}

/// 이름의 마지막 경로 조각이 `fn <이름>(` 으로 소스에 없는 항목
fn missing_names<'a>(names: &'a [String], sources: &[String]) -> Vec<&'a str> {
    names
        .iter()
        .map(String::as_str)
        .filter(|n| {
            let func = n.rsplit("::").next().unwrap_or(n);
            let needle = format!("fn {func}(");
            !sources.iter().any(|s| s.contains(&needle))
        })
        .collect()
}

/// T-nextest-01: 느린 그룹의 모든 이름이 워크스페이스 소스의 실제 테스트 함수다
#[test]
fn t_nextest_01_every_slow_group_name_exists_in_sources() {
    // Arrange
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let names = slow_names(&read(&root.join(".config/nextest.toml")));
    let mut files = Vec::new();
    collect_rs(&root.join("crates"), &mut files);
    collect_rs(&root.join("src-tauri/src"), &mut files);
    let sources: Vec<String> = files.iter().map(|p| read(p)).collect();

    // Act
    let missing = missing_names(&names, &sources);

    // Assert: 파싱이 조용히 0건이 되면 가드가 무의미하다
    assert!(
        !names.is_empty(),
        "nextest.toml 에서 느린 그룹 이름을 하나도 읽지 못했다"
    );
    assert!(
        missing.is_empty(),
        "nextest.toml 의 느린 그룹에 소스에 없는 테스트 이름이 있다(이름 변경·오타?): {missing:?}"
    );
}

/// T-nextest-02: 실패 경로 — 없는 이름은 missing 으로 보고하고, 있는 이름은 통과시킨다
#[test]
fn t_nextest_02_unknown_name_is_reported_missing() {
    // Arrange
    let sources = vec!["#[test]\nfn t_real_01_exists() {}\n".to_string()];
    let names = vec![
        "mod_a::t_real_01_exists".to_string(),
        "mod_a::t_gone_99_renamed".to_string(),
    ];

    // Act
    let missing = missing_names(&names, &sources);

    // Assert
    assert_eq!(missing, vec!["mod_a::t_gone_99_renamed"]);
    assert_eq!(
        slow_names("a = 'x'\n# test(=skipped::comment)\n| test(=m::t_a) | test(=t_b)\n"),
        vec!["m::t_a", "t_b"]
    );
}
