//! 은퇴한 동봉 플러그인의 통합 (ADR-2) — 시작 시 1회 이관 + 끄기. SQL 마이그레이션이 아니라 호스트 단계다(스키마 변경 없음).
//!
//! 동봉 reconcile 직후 같은 스레드에서 `lifecycle` 락을 쥐고 돈다. 표지 행(`plugin_merged:<은퇴 id>`)이 멱등성의 근거이며 플러그인을
//! 제거해도 남는다. 이 단계는 원본 데이터(연결 행·설치 폴더·설정 파일)를 지우지 않고 끄기만 한다 — 은퇴 플러그인은 릴리스에 실린 적이 없어
//! 롤백으로 돌아갈 배포본이 없으므로, 분리 이관(`split.rs`)까지 끝나면 다음 단계 `retired.rs` 가 같은 시작에서 제거한다.
//!
//! 이관 대상: `tmdb_links` (사용자 고정 우선) + 설정 파일의 TMDB 키 6개(도착 쪽에 없는 것만). 동의는 이관하지 않는다(재동의).
//! API 키 등 설정 값은 로그·오류·이벤트 어디에도 싣지 않는다.

use std::fs;
use std::io::Read;

use mam_core::plugin_files::is_reparse_point;
use mam_db::Priority;
use mam_db::plugin_settings::{
    ENABLED, INSTALLED, MERGE_NOTICE_DISMISSED, ORIGIN, SETTINGS_APPLIED, get, parse_enabled,
};
use mam_db::tmdb::merge;
use mam_plugin_manifest::limits::MAX_SETTINGS_BYTES;
use mam_plugin_manifest::parse_jsonc;
use serde_json::{Map, Value};

use super::bundled::LockRetry;
use super::store::{put_err, put_row};
use crate::api::{ChangeReason, InstallError, MergeNotice, Origin, PluginInfo};
use crate::runtime::{Entry, PluginRuntime};

/// 은퇴한 동봉 플러그인 → 통합된 플러그인. 동봉 출처 설치본만 끈다(사용자가 직접 설치한 같은 id 는 건드리지 않는다)
pub const RETIRED_BUNDLED: &[(&str, &str)] =
    &[("app.velio.tmdb-mapper", "app.velio.series-mapper")];

/// 연결을 옮기는 구성 provider 이름 (두 플러그인이 같다)
const LINK_PROVIDER: &str = "series";

/// 설정 파일에서 옮기는 키 (비밀 `tmdbApiKey` 포함)
const SETTING_KEYS: [&str; 6] = [
    "tmdbApiKey",
    "language",
    "minConfidence",
    "excludeTitlePatterns",
    "excludeFolders",
    "episodeTitles",
];

impl PluginRuntime {
    /// 동봉 reconcile 직후 — 은퇴 목록마다 (1) 이관 (2) 끄기. 실패는 로그만 남기고 다음 시작에 다시 시도한다(둘 다 멱등).
    /// 락이 잡혀 있으면 재시도한 뒤 건너뛴다
    pub(crate) fn merge_retired(&self, retry: LockRetry) {
        for (from, into) in RETIRED_BUNDLED {
            let retired = {
                let guard = match self.lock_with_retry(retry) {
                    Ok(g) => g,
                    Err(e) => {
                        tracing::warn!(plugin = *from, error = %e, "retired plugin merge skipped; will retry on next start");
                        continue;
                    }
                };
                let merged = self.merge_one(from, into);
                if let Err(e) = &merged {
                    tracing::warn!(plugin = *from, error = %e, "retired plugin merge failed; will retry on next start");
                }
                let retired = if merged.is_ok() {
                    self.retire_one(from)
                } else {
                    Ok(None)
                };
                drop(guard);
                retired
            };
            match retired {
                Ok(Some(entry)) => {
                    if let Some(host) = entry.host.as_ref() {
                        host.shutdown();
                    }
                    self.emit(from, ChangeReason::Disabled);
                }
                Ok(None) => {}
                Err(e) => {
                    tracing::warn!(plugin = *from, error = %e, "retired plugin could not be disabled; will retry on next start");
                }
            }
        }
    }

    /// 연결 복사(한 트랜잭션, 표지 포함) → 커밋 뒤 설정 파일 병합. 이미 이관했으면 아무것도 하지 않는다. lifecycle 락을 쥐고 부른다
    fn merge_one(&self, from: &str, into: &str) -> Result<(), InstallError> {
        let key = from.to_owned();
        if self.db_read(|c| Ok(merge::is_merged(c, &key)?))? {
            return Ok(());
        }
        let (f, t, now) = (from.to_owned(), into.to_owned(), self.deps.clock.now_ms());
        let done = self.db_write(Priority::High, move |c| {
            let tx = c.transaction()?;
            if merge::is_merged(&tx, &f)? {
                return Ok(None);
            }
            let m = merge::merge_links(&tx, &f, &t, LINK_PROVIDER, now).map_err(put_err)?;
            tx.commit()?;
            Ok(Some(m))
        })?;
        let Some(done) = done else {
            return Ok(());
        };
        tracing::info!(
            plugin = from,
            into,
            source_present = done.source_present,
            copied = done.copied,
            links = done.marker.links,
            "retired plugin links merged"
        );
        // 설정 파일 — 실패해도 DB 이관 결과는 유지한다(표지의 settings 는 false 로 남는다)
        if self.merge_settings_file(from, into) {
            let f = from.to_owned();
            self.db_write(Priority::High, move |c| {
                merge::mark_settings(c, &f, true).map_err(put_err)
            })?;
        }
        Ok(())
    }

    /// 은퇴한 플러그인의 설정 파일에서 TMDB 키를 도착 플러그인 사용자 파일로 복사한다 (도착 쪽에 없는 키만). 하나라도 반영하면 `true`.
    /// 원본 파일은 읽기만 한다. "마지막 실행 이후 설정 변경" 판정이 깨끗했다면 새 파일 기준으로 다시 맞춘다(잘못된 안내 배너 방지)
    fn merge_settings_file(&self, from: &str, into: &str) -> bool {
        let Some(picked) = self.read_retired_settings(from) else {
            return false;
        };
        let store = self.gateway.settings();
        let key = into.to_owned();
        // 반영 전 "깨끗했는가" — 적용 해시(없으면 기본값 해시)와 현재 유효 설정 해시가 같았는가
        let clean = store.report(into).map(|r| {
            let applied = self
                .db_read(|c| Ok(get(c, SETTINGS_APPLIED, &key)?))
                .ok()
                .flatten();
            applied.as_deref().unwrap_or(&r.defaults_hash) == r.public_hash
        });
        match store.merge_missing(into, &picked) {
            Ok(0) => false,
            Ok(_) => {
                if clean == Some(true)
                    && let Some(hash) = store.public_hash(into)
                {
                    let key = into.to_owned();
                    let rewrite = self.db_write(Priority::High, move |c| {
                        put_row(c, SETTINGS_APPLIED, &key, &hash)
                    });
                    if let Err(e) = rewrite {
                        tracing::warn!(plugin = into, error = %e, "settings baseline not refreshed after merge");
                    }
                }
                true
            }
            Err(e) => {
                // 오류에 값·키가 없다 — 종류만 남긴다
                tracing::warn!(plugin = into, error = %e, "retired plugin settings not merged");
                false
            }
        }
    }

    /// 은퇴한 플러그인의 설정 파일에서 TMDB 키만 고른다. 파일이 없거나 안전하지 않거나 JSONC 객체가 아니면 `None`.
    /// 비밀 키는 비어 있지 않은 문자열일 때만 옮긴다
    fn read_retired_settings(&self, from: &str) -> Option<Map<String, Value>> {
        let layout = self.gateway.settings().layout();
        let path = layout.settings_file(from).ok()?;
        layout.check_chain(from, false).ok()?;
        let meta = fs::symlink_metadata(&path).ok()?;
        let max = MAX_SETTINGS_BYTES as u64;
        if !meta.is_file() || is_reparse_point(&meta) || meta.len() > max {
            return None;
        }
        let mut bytes = Vec::new();
        fs::File::open(&path)
            .and_then(|f| f.take(max + 1).read_to_end(&mut bytes))
            .ok()?;
        let text = String::from_utf8(bytes).ok()?;
        let Ok(Value::Object(obj)) = parse_jsonc(&text) else {
            tracing::warn!(
                plugin = from,
                "retired plugin settings file is not valid; not merged"
            );
            return None;
        };
        let picked: Map<String, Value> = SETTING_KEYS
            .iter()
            .filter_map(|k| obj.get(*k).map(|v| (*k, v)))
            .filter(|(k, v)| *k != "tmdbApiKey" || v.as_str().is_some_and(|s| !s.trim().is_empty()))
            .map(|(k, v)| (k.to_owned(), v.clone()))
            .collect();
        (!picked.is_empty()).then_some(picked)
    }

    /// 동봉 출처로 설치돼 켜져 있으면 끈다 — 폴더·DB 행은 그대로(제거는 `retired.rs` 가 조건이 맞을 때 따로 한다). 껐으면 항목(호스트 종료·알림은 락 밖에서)을 돌려준다.
    /// lifecycle 락을 쥐고 부른다
    fn retire_one(&self, id: &str) -> Result<Option<std::sync::Arc<Entry>>, InstallError> {
        let key = id.to_owned();
        let (installed, origin, enabled) = self.db_read(|c| {
            Ok((
                get(c, INSTALLED, &key)?,
                get(c, ORIGIN, &key)?,
                get(c, ENABLED, &key)?,
            ))
        })?;
        let on = enabled.as_deref().is_some_and(parse_enabled);
        if installed.is_none() || Origin::parse(origin.as_deref()) != Origin::Bundled || !on {
            return Ok(None);
        }
        let key = id.to_owned();
        self.db_write(Priority::High, move |c| put_row(c, ENABLED, &key, "false"))?;
        let Some(entry) = self.entry(id) else {
            return Ok(None);
        };
        self.put_entry(Entry {
            enabled: false,
            ..(*entry).clone()
        });
        if let Some(pid) = entry.plugin_id() {
            self.refresh_grants(&pid);
        }
        tracing::info!(plugin = id, "retired bundled plugin disabled");
        Ok(Some(entry))
    }

    /// 목록 항목에 싣는 이관 정보 `(retired_into, merge_notice)` — 은퇴 목록과 DB 표지만 읽는다. 읽기 실패는 "없음" 으로 본다
    pub(crate) fn merge_view(
        &self,
        id: &str,
        origin: Origin,
    ) -> (Option<String>, Option<MergeNotice>) {
        let retired_into = RETIRED_BUNDLED
            .iter()
            .find(|(from, _)| *from == id && origin == Origin::Bundled)
            .map(|(_, into)| (*into).to_owned());
        let sources: Vec<&str> = RETIRED_BUNDLED
            .iter()
            .filter(|(_, into)| *into == id)
            .map(|(from, _)| *from)
            .collect();
        if sources.is_empty() {
            return (retired_into, None);
        }
        let notice = self
            .db_read(|c| {
                for from in &sources {
                    let dismissed = get(c, MERGE_NOTICE_DISMISSED, from)?.is_some();
                    if let Some(m) = merge::marker(c, from)?
                        && m.into == id
                        && m.links > 0
                        && !dismissed
                    {
                        return Ok(Some(MergeNotice { links: m.links }));
                    }
                }
                Ok(None)
            })
            .unwrap_or_else(|e| {
                tracing::warn!(plugin = id, error = %e, "cannot read merge notice");
                None
            });
        (retired_into, notice)
    }

    /// 이관 안내를 닫는다 — 닫은 사실은 설정 행에 남는다(다시 뜨지 않는다). 멱등. 은퇴 플러그인의 통합 대상이 아닌 id 는 `NotInstalled`
    pub fn dismiss_merge_notice(&self, id: &str, locale: &str) -> Result<PluginInfo, InstallError> {
        let entry = self.entry(id).ok_or(InstallError::NotInstalled)?;
        let froms: Vec<String> = RETIRED_BUNDLED
            .iter()
            .filter(|(_, into)| *into == id)
            .map(|(from, _)| (*from).to_owned())
            .collect();
        if froms.is_empty() {
            return Err(InstallError::NotInstalled);
        }
        self.db_write(Priority::High, move |c| {
            for from in &froms {
                put_row(c, MERGE_NOTICE_DISMISSED, from, "true")?;
            }
            Ok(())
        })?;
        Ok(self.info_of(&entry, locale))
    }
}
