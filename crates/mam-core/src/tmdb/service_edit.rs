//! `TmdbService` 의 편집 계열 — 동의 저장·철회, 캐시 비우기, 사용자 고정 연결, 그룹 변경 알림.
//! 철회·비우기는 배치 트랜잭션으로 지운 뒤 커밋 뒤에 이미지 파일을 confined 삭제한다.

use mam_db::plugin_reprocess::start_raw;
use mam_db::plugin_settings::{
    self, GRANTED, INSTALLED, META_CONSENT, REPROCESS, granted_to_raw, parse_granted,
};
use mam_db::tmdb::links::{link_reset_user, link_set_user};
use mam_db::tmdb::requests::ReqState;
use mam_db::tmdb::{BATCH, MediaType, clear_cache_batch, revoke_batch};
use mam_db::{Priority, plugin_registry};
use rusqlite::{Connection, OptionalExtension, params};

use super::gate::consent_json;
use super::scope::{NODE_MEMBER_PROBE_SQL, wake_scope_deferred};
use super::service::{ServiceError, TmdbService};
use super::{language, reqspec, store};
use crate::plugin_files::images::ImageId;

/// `Permission::MetaTmdb.as_str()` — mam-core 는 manifest crate 를 의존하지 않아 문자열로 둔다 (같은 값임은 게이트웨이 시험이 지킨다)
pub const META_TMDB: &str = "meta.tmdb";

fn db_err(e: plugin_settings::PutError) -> rusqlite::Error {
    rusqlite::Error::InvalidParameterName(e.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConsentChange {
    Granted,
    /// 철회 — 지운 행 수와 지운 이미지 파일 수
    Revoked {
        rows: usize,
        files: usize,
    },
}

/// 캐시 비우기 결과
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ClearReport {
    /// 지운 행 합계 (응답 캐시 + 이미지 행)
    pub rows: usize,
    pub files: usize,
    /// 지운 응답 캐시 행 수
    pub entries: usize,
    /// 지운 이미지 행 수
    pub images: usize,
}

impl TmdbService {
    /// 동의 저장·철회 (§6.3). 철회 — 게이트를 먼저 닫고, 한 트랜잭션에서 동의 행 + 첫 배치를 지운 뒤 나머지 배치를 반복하고,
    /// 커밋 뒤 이미지 파일을 confined 삭제한다. `plugin_id` 는 메타 소유자(E) — E 의 캐시·요청·대기(자산·노드)와 **작성자가 E 인** 자동 연결(`REVOKE_WRITER_LINKS_SQL`, 어느 구성 플러그인의 노드든)만 지우고
    /// 사용자 고정 연결·다른 구성 플러그인의 레거시(작성자 없는) 연결·시즌/회차 번호는 유지한다
    /// (E 자신이 구성 플러그인인 레거시는 예전대로 자기 노드의 자동 연결도 지운다). 키 비움은 삭제가 아니라 게이트 닫기다(Q4)
    pub fn set_consent(&self, plugin_id: &str, given: bool) -> Result<ConsentChange, ServiceError> {
        let id = plugin_id.to_owned();
        if given {
            let at = self.s.clock.now_ms();
            self.s.pool.write(Priority::High, move |conn| {
                let tx = conn.transaction()?;
                plugin_settings::put(&tx, META_CONSENT, &id, &consent_json(at)).map_err(db_err)?;
                // `meta.tmdb` 는 동의로만 허용된다 — 같은 트랜잭션에서 허용 집합에 더하고, 새로 더해졌으면 전체 재처리 표지를 쓴다
                // (설치되지 않은 플러그인 id 는 허용 행을 만들지 않는다)
                let known = plugin_settings::get(&tx, INSTALLED, &id)?.is_some();
                let raw = plugin_settings::get(&tx, GRANTED, &id)?;
                if known || raw.is_some() {
                    let mut granted = raw.as_deref().map(parse_granted).unwrap_or_default();
                    if granted.insert(META_TMDB.to_owned()) {
                        plugin_settings::put(&tx, GRANTED, &id, &granted_to_raw(&granted))
                            .map_err(db_err)?;
                        plugin_settings::put(&tx, REPROCESS, &id, &start_raw(at))
                            .map_err(db_err)?;
                    }
                }
                tx.commit()?;
                Ok(())
            })?;
            self.s.gate.set_consent(plugin_id, Some(at));
            self.wake();
            return Ok(ConsentChange::Granted);
        }
        self.s.gate.set_consent(plugin_id, None);
        self.s.miss.forget_plugin(plugin_id);
        let mut rows = 0;
        let mut image_ids: Vec<ImageId> = Vec::new();
        let mut first = true;
        loop {
            let (pid, delete_consent) = (id.clone(), first);
            let batch = self.s.pool.write(Priority::High, move |conn| {
                let tx = conn.transaction()?;
                if delete_consent {
                    plugin_settings::delete(&tx, META_CONSENT, &pid).map_err(db_err)?;
                    // 동의 철회 = `meta.tmdb` 허용 해제 (같은 트랜잭션)
                    if let Some(raw) = plugin_settings::get(&tx, GRANTED, &pid)? {
                        let mut granted = parse_granted(&raw);
                        if granted.remove(META_TMDB) {
                            plugin_settings::put(&tx, GRANTED, &pid, &granted_to_raw(&granted))
                                .map_err(db_err)?;
                        }
                    }
                }
                let b = match plugin_registry::lookup(&tx, &pid)? {
                    Some(pr) => revoke_batch(&tx, pr, BATCH)?,
                    None => Default::default(),
                };
                tx.commit()?;
                Ok(b)
            })?;
            first = false;
            rows += batch.rows;
            image_ids.extend(batch.image_ids.iter().filter_map(|i| ImageId::parse(i)));
            if batch.rows == 0 {
                break;
            }
        }
        let files = self.remove_files(plugin_id, &image_ids);
        Ok(ConsentChange::Revoked { rows, files })
    }

    fn remove_files(&self, plugin_id: &str, ids: &[ImageId]) -> usize {
        match self.s.images.remove_images(plugin_id, ids) {
            Ok(n) => n,
            Err(e) => {
                tracing::warn!(plugin_id, error = %e, "tmdb image files not removed");
                0
            }
        }
    }

    /// 캐시 비우기 — 응답 캐시와 TMDB 이미지(행·파일). 연결·번호·요청·대기는 유지하고 보수 패스가 다시 받는다
    pub fn clear_cache(&self, plugin_id: &str) -> Result<ClearReport, ServiceError> {
        let mut report = ClearReport::default();
        let mut image_ids: Vec<ImageId> = Vec::new();
        loop {
            let pid = plugin_id.to_owned();
            let batch = self.s.pool.write(Priority::High, move |conn| {
                let tx = conn.transaction()?;
                let b = match plugin_registry::lookup(&tx, &pid)? {
                    Some(pr) => clear_cache_batch(&tx, pr, BATCH)?,
                    None => Default::default(),
                };
                tx.commit()?;
                Ok(b)
            })?;
            report.rows += batch.rows;
            report.images += batch.image_ids.len();
            report.entries += batch.rows.saturating_sub(batch.image_ids.len());
            image_ids.extend(batch.image_ids.iter().filter_map(|i| ImageId::parse(i)));
            if batch.rows == 0 {
                break;
            }
        }
        report.files = self.remove_files(plugin_id, &image_ids);
        Ok(report)
    }

    /// 사용자 고정 연결 — `target = None` 은 "연결 없음" 고정. 대상이 있으면 상세 요청을 priority 0 으로 바로 대기시킨다(판정 없음).
    /// 연결은 노드 소유자 `(plugin_id, provider_id)` 에, 상세 요청·캐시 확인은 메타 소유자 `meta_plugin`(보강 플러그인 E, 레거시는 `plugin_id` 와 같다)에 둔다
    pub fn set_link(
        &self,
        plugin_id: &str,
        provider_id: &str,
        meta_plugin: &str,
        node_id: i64,
        target: Option<(MediaType, i64)>,
    ) -> Result<(), ServiceError> {
        if let Some((_, id)) = target
            && !(1..=i64::from(i32::MAX)).contains(&id)
        {
            return Err(ServiceError::InvalidInput);
        }
        let lang = language::from_app(&(self.s.app_language)());
        let (pid, prov) = (plugin_id.to_owned(), provider_id.to_owned());
        let meta = meta_plugin.to_owned();
        let now = self.s.clock.now_ms();
        let ok = self.s.pool.write(Priority::High, move |conn| {
            let tx = conn.transaction()?;
            let Some((pr, vr, key)) = depth1_node(&tx, &pid, &prov, node_id)? else {
                return Ok(false);
            };
            link_set_user(&tx, pr, vr, &key, target, now)?;
            if let Some((media, id)) = target {
                // 요청·캐시는 메타 소유자의 것 — 쓰기 경로라 레지스트리에 없으면 만든다 (같은 플러그인이면 이미 있다)
                let mr = if meta == pid {
                    pr
                } else {
                    plugin_registry::ensure(&tx, &meta).map_err(db_err)?
                };
                let fresh = store::read(&tx, mr, &super::query::detail_key(media, id, lang), now)?
                    .is_some_and(|h| !h.stale);
                let node = reqspec::NodeRef::of_owner(&prov, &key, &pid, &meta);
                if !fresh && let Some(spec) = reqspec::detail(media, id, lang, Some(&node), true) {
                    spec.insert(&tx, mr, ReqState::Queued, now, now)?;
                }
            }
            tx.commit()?;
            Ok(true)
        })?;
        if !ok {
            return Err(ServiceError::InvalidInput);
        }
        self.wake();
        Ok(())
    }

    /// 사용자 고정 해제 — 다음 재처리가 자동 연결을 다시 만든다. 재처리할 소속 자산 id (최대 10만)
    pub fn reset_link(
        &self,
        plugin_id: &str,
        provider_id: &str,
        node_id: i64,
    ) -> Result<Vec<i64>, ServiceError> {
        let (pid, prov) = (plugin_id.to_owned(), provider_id.to_owned());
        let res = self.s.pool.write(Priority::High, move |conn| {
            let tx = conn.transaction()?;
            let Some((pr, vr, key)) = depth1_node(&tx, &pid, &prov, node_id)? else {
                return Ok(None);
            };
            link_reset_user(&tx, pr, vr, &key)?;
            let assets: Vec<i64> = tx
                .prepare_cached(NODE_MEMBER_PROBE_SQL)?
                .query_map(params![node_id, 100_000_i64], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            tx.commit()?;
            Ok(Some(assets))
        })?;
        res.ok_or(ServiceError::InvalidInput)
    }

    /// 실패한 요청(모든 종류)을 다시 대기시키고 워커를 깨운다. 되돌린 요청 수 (게이트·그룹 판정은 조회 직전에 다시 한다)
    pub fn retry_failed(&self, plugin_id: &str) -> Result<usize, ServiceError> {
        let (id, now) = (plugin_id.to_owned(), self.s.clock.now_ms());
        let n = self.s.pool.write(Priority::Low, move |conn| {
            Ok(match plugin_registry::lookup(conn, &id)? {
                Some(pr) => mam_db::tmdb::requests::requests_retry_failed(conn, pr, now)?,
                None => 0,
            })
        })?;
        if n > 0 {
            self.wake();
        }
        Ok(n)
    }

    /// 그룹·폴더 변경 알림 — `scope` 로 미뤄 둔 요청을 바로 다시 판정하게 하고 워커를 깨운다. 깨운 행 수
    pub fn scope_changed(&self) -> Result<usize, ServiceError> {
        let now = self.s.clock.now_ms();
        let n = self.s.pool.write(Priority::Low, move |conn| {
            Ok(wake_scope_deferred(conn, now)?)
        })?;
        self.wake();
        Ok(n)
    }
}

/// 1단 노드 → `(plugin_ref, provider_ref, key_path)` (노드가 이 플러그인·구성의 것이 아니거나 1단이 아니면 `None`)
fn depth1_node(
    conn: &Connection,
    plugin_id: &str,
    provider_id: &str,
    node_id: i64,
) -> rusqlite::Result<Option<(i64, i64, String)>> {
    let Some(pr) = plugin_registry::lookup(conn, plugin_id)? else {
        return Ok(None);
    };
    let Some(vr) = plugin_registry::lookup_provider(conn, pr, provider_id)? else {
        return Ok(None);
    };
    Ok(conn
        .prepare_cached(
            "SELECT key_path FROM plugin_struct_nodes
               WHERE node_id = ?1 AND plugin_ref = ?2 AND provider_ref = ?3 AND depth = 1",
        )?
        .query_row(params![node_id, pr, vr], |r| r.get::<_, String>(0))
        .optional()?
        .map(|k| (pr, vr, k)))
}
