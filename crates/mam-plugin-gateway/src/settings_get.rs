//! `settings.get` — 권한 없이 쓸 수 있는 호스트 메서드(활성 플러그인만). 사용자 설정 파일의 유효 값(템플릿 기본값 위에 사용자 값)을 돌려준다.
//! `params.ifRevision` 이 현재 revision 과 같으면 값을 복사·직렬화하지 않고 `{ unchanged: true, revision }` 만 돌려준다.
//! 비밀 키는 병합 단계에서 따로 만든 `public` 객체에 구조적으로 없다 — 이 함수는 비밀 값에 접근하지 않는다.

use mam_plugin_host::CallCx;
use serde_json::{Map, Value};

use crate::errors::GwError;
use crate::gateway::Gateway;

impl Gateway {
    pub(crate) fn settings_get(&self, cx: &CallCx<'_>, params: Value) -> Result<Value, GwError> {
        let if_revision = parse_params(&params)?;
        let id = cx.plugin.as_str();
        if !self.grants.grant_of(id).is_some_and(|g| g.enabled) {
            return Err(GwError::Inactive);
        }
        let mut out = Map::new();
        // 선언하지 않은 플러그인 = 값 없음, revision "" (같은 "" 를 넘기면 변경 없음)
        let (values, revision) = match self.settings.public(id) {
            None => (None, String::new()),
            Some(p) => (Some(p.values), p.revision),
        };
        if if_revision == Some(revision.as_str()) {
            out.insert("unchanged".into(), Value::Bool(true));
        } else {
            let values = values.map_or_else(|| Value::Object(Map::new()), |v| (*v).clone());
            out.insert("values".into(), values);
        }
        out.insert("revision".into(), Value::String(revision));
        Ok(Value::Object(out))
    }
}

/// `ifRevision` 상한(바이트) — revision 은 16자 hex 라 넉넉하다
const MAX_IF_REVISION_BYTES: usize = 64;

/// params 는 `null` · `{}` · `{ ifRevision: <문자열 ≤ 64바이트> }` 만 허용한다
fn parse_params(params: &Value) -> Result<Option<&str>, GwError> {
    const BAD: GwError = GwError::BadRequest("invalid params");
    match params {
        Value::Null => Ok(None),
        Value::Object(m) if m.is_empty() => Ok(None),
        Value::Object(m) if m.len() == 1 => match m.get("ifRevision") {
            Some(Value::String(s)) if s.len() <= MAX_IF_REVISION_BYTES => Ok(Some(s.as_str())),
            _ => Err(BAD),
        },
        _ => Err(BAD),
    }
}
