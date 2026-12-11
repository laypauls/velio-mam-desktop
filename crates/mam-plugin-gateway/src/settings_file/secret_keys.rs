//! 비밀 키 기록 — 플러그인이 **한 번이라도** 비밀로 선언한 키 이름의 append-only 집합. 호스트 소유 파일
//! `plugin-data/<id>/.secret-keys.json` 에 둔다(임시 파일 + rename 으로 원자 기록, 읽을 때 검증).
//!
//! 이유: 같은 id 의 이후 패키지(업그레이드, `keep_data` 제거 뒤 재설치)가 템플릿에는 키를 남기고 `secrets` 선언에서만 뺀다면,
//! 사용자가 넣은 값이 `settings.get` 으로 스크립트에 넘어간다. 현재 manifest 만 보지 않고 이 기록과의 **합집합**을 비밀로 본다.
//!
//! 기록이 없거나 깨졌으면 빈 집합으로 읽는다(메모리의 집합은 줄이지 않는다 — 호출자가 합집합을 취한다).
//! 로그에는 플러그인 id 와 오류 종류만 남기고 키 이름·경로는 남기지 않는다.

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read, Write};

use mam_core::plugin_files::{PluginDataLayout, is_reparse_point};
use mam_plugin_manifest::SettingKey;
use serde_json::{Value, json};

/// 기록 파일 크기 상한과 키 개수 상한 (정상 기록은 수백 바이트)
const MAX_BYTES: u64 = 16 * 1024;
const MAX_KEYS: usize = 256;
const TMP_NAME: &str = ".secret-keys.json.tmp";

/// 디스크의 기록을 읽는다. 없음·크기 초과·형식 오류·안전하지 않은 경로 → 빈 집합
pub(crate) fn read(layout: &PluginDataLayout, id: &str) -> BTreeSet<String> {
    let Ok(path) = layout.secret_keys_file(id) else {
        return BTreeSet::new();
    };
    if layout.check_chain(id, false).is_err() {
        return BTreeSet::new();
    }
    let bytes = match fs::symlink_metadata(&path) {
        Ok(m) if m.is_file() && !is_reparse_point(&m) && m.len() <= MAX_BYTES => {
            let mut buf = Vec::new();
            match fs::File::open(&path).and_then(|f| f.take(MAX_BYTES + 1).read_to_end(&mut buf)) {
                Ok(_) if buf.len() as u64 <= MAX_BYTES => buf,
                _ => return BTreeSet::new(),
            }
        }
        Ok(_) => {
            tracing::warn!(
                target: "mam::plugin",
                plugin_id = id,
                "plugin secret key record is not a usable file; treated as empty"
            );
            return BTreeSet::new();
        }
        Err(_) => return BTreeSet::new(),
    };
    parse(&bytes).unwrap_or_else(|| {
        tracing::warn!(
            target: "mam::plugin",
            plugin_id = id,
            "plugin secret key record is invalid; treated as empty"
        );
        BTreeSet::new()
    })
}

/// `{"v":1,"keys":["a",...]}` — 키가 하나라도 문법에 안 맞거나 개수 초과이면 전체가 무효
fn parse(bytes: &[u8]) -> Option<BTreeSet<String>> {
    let Value::Object(obj) = serde_json::from_slice::<Value>(bytes).ok()? else {
        return None;
    };
    if obj.len() != 2 || obj.get("v") != Some(&json!(1)) {
        return None;
    }
    let Value::Array(items) = obj.get("keys")? else {
        return None;
    };
    if items.len() > MAX_KEYS {
        return None;
    }
    items
        .iter()
        .map(|v| {
            let k = v.as_str()?;
            SettingKey::parse(k, "secrets").ok()?;
            Some(k.to_owned())
        })
        .collect()
}

/// 원자 기록 — 임시 파일에 쓰고 `sync_data` 한 뒤 rename. 목적지가 링크·폴더면 거부한다
pub(crate) fn write(
    layout: &PluginDataLayout,
    id: &str,
    keys: &BTreeSet<String>,
) -> Result<(), io::Error> {
    let dir = layout.ensure_plugin_dir(id).map_err(|e| match e {
        mam_core::plugin_files::LayoutError::Io(e) => e,
        other => io::Error::new(io::ErrorKind::InvalidInput, other.to_string()),
    })?;
    let dest = dir.join(mam_core::plugin_files::layout::SECRET_KEYS_FILE);
    match fs::symlink_metadata(&dest) {
        Ok(m) if is_reparse_point(&m) || !m.is_file() => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "secret key record is not a plain file",
            ));
        }
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let tmp = dir.join(TMP_NAME);
    let body = json!({ "v": 1, "keys": keys }).to_string();
    let written = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&tmp)
        .and_then(|mut f| {
            f.write_all(body.as_bytes())?;
            f.sync_data()
        });
    if let Err(e) = written {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    fs::rename(&tmp, &dest).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // 분류: Happy / Validation(형식 오류·크기) / Boundary(개수 상한)

    fn keys(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn t_psecret_01_roundtrip_and_invalid_records_read_as_empty() {
        // Arrange
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = PluginDataLayout::new(tmp.path().join("plugin-data"));
        let id = "com.example.rec";

        // Act / Assert: 없음 → 빈 집합, 기록 후 왕복
        assert!(read(&layout, id).is_empty());
        write(&layout, id, &keys(&["apiKey", "token"])).unwrap();
        assert_eq!(read(&layout, id), keys(&["apiKey", "token"]));

        // 깨진 기록은 모두 빈 집합
        let path = layout.secret_keys_file(id).unwrap();
        let too_many: Vec<String> = (0..=MAX_KEYS).map(|i| format!("k{i}")).collect();
        let cases = [
            "not json".to_owned(),
            "[]".to_owned(),
            r#"{"v":2,"keys":["a"]}"#.to_owned(),
            r#"{"v":1,"keys":"a"}"#.to_owned(),
            r#"{"v":1,"keys":["a b"]}"#.to_owned(),
            r#"{"v":1,"keys":[1]}"#.to_owned(),
            r#"{"v":1,"keys":["a"],"x":1}"#.to_owned(),
            json!({"v": 1, "keys": too_many}).to_string(),
            " ".repeat(MAX_BYTES as usize + 1),
        ];
        for bad in cases {
            fs::write(&path, bad).unwrap();
            assert!(read(&layout, id).is_empty());
        }
    }
}
