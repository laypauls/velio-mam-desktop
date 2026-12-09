//! 은퇴한 동봉 플러그인의 시작 시 자동 제거 — `merge_retired`(이관 + 끄기)·`split_enrichment` 다음 단계다. 스키마 변경 없음(호스트 단계).
//!
//! 은퇴 플러그인(`app.velio.tmdb-mapper`)은 릴리스에 실린 적이 없어 롤백으로 돌아갈 배포본이 없다 — 이관이 끝났으면 설치 폴더·데이터 폴더·
//! 설정 행·소유 데이터 행을 지운다(`uninstall_locked(keep_data = false)`). 조건이 안 맞으면 아무것도 하지 않고 다음 시작에 다시 본다.
//! 표지 행(`plugin_merged`·`plugin_merge_notice_dismissed`·`plugin_split`)과 레지스트리 행은 남는다(둘 다 `ALL_PREFIXES` 밖·삭제 금지).
//! 설정 값·API 키는 로그에 싣지 않는다(id 만).

use mam_db::plugin_settings::{INSTALLED, ORIGIN, get};
use mam_db::tmdb::{merge, split};

use super::bundled::LockRetry;
use super::merge::RETIRED_BUNDLED;
use super::split::SPLIT_ENRICHMENT;
use crate::api::{ChangeReason, InstallError, Origin};
use crate::runtime::PluginRuntime;

impl PluginRuntime {
    /// 동봉 reconcile·`merge_retired`·`split_enrichment` 직후 — 은퇴 목록마다 조건이 맞으면 제거한다. 실패는 로그만 남기고 시작을 막지 않는다.
    /// 락은 `lock_with_retry` — 잡혀 있으면 재시도한 뒤 건너뛴다. 알림은 락 밖에서 보낸다
    pub(crate) fn remove_retired(&self, retry: LockRetry) {
        for (from, into) in RETIRED_BUNDLED {
            let removed = {
                let guard = match self.lock_with_retry(retry) {
                    Ok(g) => g,
                    Err(e) => {
                        tracing::warn!(plugin = *from, error = %e, "retired plugin removal skipped; will retry on next start");
                        continue;
                    }
                };
                let r = self.remove_retired_one(from, into);
                drop(guard);
                r
            };
            match removed {
                Ok(true) => {
                    tracing::info!(
                        plugin = *from,
                        into = *into,
                        "retired bundled plugin removed"
                    );
                    self.emit(from, ChangeReason::Uninstalled);
                }
                Ok(false) => {}
                Err(e) => {
                    tracing::warn!(plugin = *from, error = %e, "retired plugin removal failed; will retry on next start");
                }
            }
        }
    }

    /// 조건(동봉 출처로 설치 + 이관 표지 + (`into` 가 분리 원본이면) 분리 표지)이 맞을 때만 제거 — `Ok(true)` = 제거함. lifecycle 락을 쥐고 부른다
    fn remove_retired_one(&self, from: &str, into: &str) -> Result<bool, InstallError> {
        let needs_split = SPLIT_ENRICHMENT.iter().any(|(src, _)| *src == into);
        let (key, dst) = (from.to_owned(), into.to_owned());
        let ready = self.db_read(move |c| {
            let installed = get(c, INSTALLED, &key)?.is_some();
            let origin = get(c, ORIGIN, &key)?;
            Ok(installed
                && Origin::parse(origin.as_deref()) == Origin::Bundled
                && merge::is_merged(c, &key)?
                // 분리 이관이 `copy_settings` 로 이 플러그인의 설정 파일(API 키 보충 원천)을 읽는다 — 끝나기 전에는 지우지 않는다
                && (!needs_split || split::is_split(c, &dst)?))
        })?;
        if !ready {
            return Ok(false);
        }
        self.uninstall_locked(from, false)?;
        Ok(true)
    }
}
