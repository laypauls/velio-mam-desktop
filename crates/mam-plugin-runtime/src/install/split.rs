//! 구성 플러그인에서 분리된 보강 플러그인으로의 1회 이관 `split_enrichment` (명세 §5.1) — series-mapper 3.x 가 갖고 있던 TMDB 동의·키·캐시·
//! 자동 연결을 `app.velio.tmdb` 로 옮긴다. SQL 마이그레이션이 아니라 호스트 단계다(스키마 변경 없음).
//!
//! 동봉 reconcile → `merge_retired` 다음, 같은 스레드에서 `lifecycle` 락을 쥐고 돈다. 단계 순서(설정 파일 → DB 트랜잭션 1개 → 메모리 갱신)가
//! 계약이다 — 키 복사가 실패했는데 동의만 옮겨져 "키 없음" 상태가 되는 것을 막는다. 표지 행(`plugin_split:<id>`)이 멱등성의 근거이며
//! 플러그인을 제거해도 남는다. 설정 값·API 키는 로그·오류·이벤트 어디에도 싣지 않는다(개수만).

use std::fs;
use std::io::Read;

use mam_core::plugin_files::is_reparse_point;
use mam_db::Priority;
use mam_db::plugin_settings::{META_CONSENT, SETTINGS_APPLIED, get};
use mam_db::tmdb::split::{self, SplitMarker, SplitPlan};
use mam_plugin_manifest::limits::MAX_SETTINGS_BYTES;
use mam_plugin_manifest::parse_jsonc;
use serde_json::{Map, Value};

use super::bundled::LockRetry;
use super::merge::RETIRED_BUNDLED;
use super::store::{put_err, put_row};
use crate::api::{ChangeReason, InstallError, Origin, PluginStatus};
use crate::runtime::{Entry, PluginRuntime};

/// 보강을 분리해 낸 구성 플러그인 → 새 보강 플러그인
pub const SPLIT_ENRICHMENT: &[(&str, &str)] = &[("app.velio.series-mapper", "app.velio.tmdb")];

/// 설정 파일에서 옮기는 키 — `excludeFolders` 는 자산 폴더 신호라 보강 플러그인에 없다 (명세 Q5)
const SETTING_KEYS: [&str; 5] = [
    "tmdbApiKey",
    "language",
    "minConfidence",
    "excludeTitlePatterns",
    "episodeTitles",
];

/// 이관이 끝난 뒤 락 밖에서 할 일
struct Done {
    into: String,
    from: String,
    enabled: bool,
}

impl PluginRuntime {
    /// 동봉 reconcile·`merge_retired` 직후 — 이관 목록마다 한 번. 선행 조건이 안 맞거나 실패하면 로그만 남기고 다음 시작에 다시 시도한다
    pub(crate) fn split_enrichment(&self, retry: LockRetry) {
        for (from, into) in SPLIT_ENRICHMENT {
            let done = {
                let guard = match self.lock_with_retry(retry) {
                    Ok(g) => g,
                    Err(e) => {
                        tracing::warn!(plugin = *from, error = %e, "enrichment split skipped; will retry on next start");
                        continue;
                    }
                };
                let r = self.split_one(from, into);
                drop(guard);
                r
            };
            match done {
                Ok(Some(d)) => self.announce_split(&d),
                Ok(None) => {}
                Err(e) => {
                    tracing::warn!(plugin = *from, error = %e, "enrichment split failed; will retry on next start");
                }
            }
        }
    }

    /// lifecycle 락을 쥐고 부른다. `Ok(None)` = 건너뜀(이미 이관했거나 선행 조건 미충족, 또는 설정 파일 단계 실패)
    fn split_one(&self, from: &str, into: &str) -> Result<Option<Done>, InstallError> {
        let key = from.to_owned();
        if self.db_read(|c| Ok(split::is_split(c, &key)?))? {
            return Ok(None);
        }
        // 선행 조건 — 둘 다 설치돼 있고 읽을 수 있어야 한다 (tmdb 가 아직 없으면 다음 시작에)
        let usable = |e: &Option<std::sync::Arc<Entry>>| {
            e.as_ref()
                .is_some_and(|e| e.status == PluginStatus::Ok && e.pkg.is_some())
        };
        let (src, dst) = (self.entry(from), self.entry(into));
        if !usable(&src) || !usable(&dst) {
            tracing::debug!(
                plugin = from,
                into,
                "enrichment split deferred: plugin not installed"
            );
            return Ok(None);
        }
        let (Some(src), Some(dst)) = (src, dst) else {
            return Ok(None);
        };
        // (1) 설정 파일 — 트랜잭션 밖. 동의가 있는데 키 복사가 실패하면 여기서 중단한다(표지 없음)
        let key = from.to_owned();
        let consented = self.db_read(|c| Ok(get(c, META_CONSENT, &key)?))?.is_some();
        let settings_done = match self.copy_settings(from, into) {
            Ok(done) => done,
            Err(()) if consented => {
                tracing::warn!(
                    plugin = from,
                    into,
                    "enrichment split paused: settings were not copied; will retry on next start"
                );
                return Ok(None);
            }
            Err(()) => false,
        };
        // (2) DB 트랜잭션 1개
        let plan_from = from.to_owned();
        let plan_into = into.to_owned();
        let (now, bundled) = (self.deps.clock.now_ms(), src.origin == Origin::Bundled);
        let may_enable = !self.enrichment_conflict(&dst);
        let marker: Option<SplitMarker> = self.db_write(Priority::High, move |c| {
            let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let plan = SplitPlan {
                from: &plan_from,
                to: &plan_into,
                now,
                settings_done,
                from_is_bundled: bundled,
                may_enable,
            };
            let m = split::split_data(&tx, &plan).map_err(put_err)?;
            tx.commit()?;
            Ok(m)
        })?;
        let Some(m) = marker else {
            return Ok(None);
        };
        tracing::info!(
            plugin = from,
            into,
            consent = m.consent,
            settings = m.settings,
            cache = m.cache,
            adopted = m.adopted,
            enabled = m.enabled,
            "enrichment split done"
        );
        // (3) 메모리 갱신 — 게이트 동의 캐시, 켜짐 상태. 허용 권한·알림은 락 밖(`announce_split`)
        self.gateway.reload_meta_consent();
        if m.enabled {
            self.put_entry(Entry {
                enabled: true,
                ..(*dst).clone()
            });
        }
        Ok(Some(Done {
            into: into.to_owned(),
            from: from.to_owned(),
            enabled: m.enabled,
        }))
    }

    /// 락 밖 — 두 플러그인의 허용 권한을 DB 기준으로 다시 반영하고(알림 포함) 켠 경우 훅·알림
    fn announce_split(&self, d: &Done) {
        for id in [&d.from, &d.into] {
            if let Err(e) = self.reload_granted(id) {
                tracing::warn!(plugin = id.as_str(), error = %e, "granted permissions not reloaded after the split");
            }
        }
        if d.enabled
            && let Some(pid) = self.entry(&d.into).and_then(|e| e.plugin_id())
        {
            self.current_hooks().enabled(&pid);
            self.emit(&d.into, ChangeReason::Enabled);
        }
    }

    /// 설정 파일 단계 — 원본(series-mapper) 사용자 파일의 5개 키를, 없는 키는 은퇴한 tmdb-mapper 파일에서 보충해 도착 플러그인 파일에 반영한다.
    /// `Ok(true)` = 옮길 값이 있었고 반영(또는 이미 있음)을 마쳤다, `Ok(false)` = 옮길 값이 없다, `Err(())` = 파일을 쓰지 못했다
    fn copy_settings(&self, from: &str, into: &str) -> Result<bool, ()> {
        let mut picked = self.read_settings_keys(from).unwrap_or_default();
        for (retired, _) in RETIRED_BUNDLED {
            if let Some(fallback) = self.read_settings_keys(retired) {
                for (k, v) in fallback {
                    picked.entry(k).or_insert(v);
                }
            }
        }
        if picked.is_empty() {
            return Ok(false);
        }
        let store = self.gateway.settings();
        let key = into.to_owned();
        // 반영 전 "깨끗했는가" — 적용 해시(없으면 기본값 해시)와 현재 유효 설정 해시가 같았는가 (잘못된 "설정 변경" 안내 방지)
        let clean = store.report(into).map(|r| {
            let applied = self
                .db_read(|c| Ok(get(c, SETTINGS_APPLIED, &key)?))
                .ok()
                .flatten();
            applied.as_deref().unwrap_or(&r.defaults_hash) == r.public_hash
        });
        match store.merge_missing(into, &picked) {
            Ok(0) => Ok(true),
            Ok(_) => {
                if clean == Some(true)
                    && let Some(hash) = store.public_hash(into)
                {
                    let key = into.to_owned();
                    let rewrite = self.db_write(Priority::High, move |c| {
                        put_row(c, SETTINGS_APPLIED, &key, &hash)
                    });
                    if let Err(e) = rewrite {
                        tracing::warn!(plugin = into, error = %e, "settings baseline not refreshed after the split");
                    }
                }
                Ok(true)
            }
            Err(e) => {
                // 오류에 값·키 이름이 없다 — 종류만 남긴다
                tracing::warn!(plugin = into, error = %e, "enrichment split settings not copied");
                Err(())
            }
        }
    }

    /// 플러그인 설정 파일에서 [`SETTING_KEYS`] 만 고른다. 파일이 없거나 안전하지 않거나 JSONC 객체가 아니면 `None`.
    /// 비밀 키는 비어 있지 않은 문자열일 때만 고른다 (빈 키가 다른 원천의 실제 키를 가리지 않게)
    fn read_settings_keys(&self, id: &str) -> Option<Map<String, Value>> {
        let layout = self.gateway.settings().layout();
        let path = layout.settings_file(id).ok()?;
        layout.check_chain(id, false).ok()?;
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
                plugin = id,
                "settings file is not valid; not copied by the split"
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
}
