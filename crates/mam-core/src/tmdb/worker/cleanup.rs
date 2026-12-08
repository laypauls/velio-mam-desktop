//! ⑥ 정리 (명세 §7.3) — 시작 + 6시간마다, 배치 500.
//! ① 만료 캐시 행 삭제 → 포스터 참조가 0 이 된 이미지 삭제 ② 180일 지난 TMDB 이미지 삭제 + 그 이미지를 참조하던 캐시의 `poster_image_id`
//! NULL(보수 패스가 다시 받는다). 설치되지 않은(keep_data 제거) 플러그인 행도 대상이다 — 만료는 플러그인 상태와 무관하다(약관).

use std::collections::HashMap;
use std::time::Duration;

use mam_db::tmdb::cache::{cache_delete, cache_expired, poster_refcount};
use mam_db::tmdb::node_waiters::node_waiters_delete_older;
use rusqlite::params;

use super::WorkerCore;
use crate::plugin_files::images::ImageId;
use crate::tmdb::store::RETAIN_MS;

const WRITE_WAIT: Duration = Duration::from_secs(10);

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CleanupReport {
    /// 지운 만료 캐시 행
    pub cache_rows: usize,
    /// 지운 이미지(행) 수
    pub images: usize,
    /// 지운 오래된 대기 노드 작업 수
    pub node_waiters: usize,
}

impl WorkerCore {
    pub fn cleanup(&self) -> CleanupReport {
        let now = self.now();
        let batch = self.t.cleanup_batch;
        let names = self.plugin_names();
        let mut report = CleanupReport::default();
        let mut remove: HashMap<i64, Vec<ImageId>> = HashMap::new();

        // ① 만료 캐시
        let res = self.write_low(WRITE_WAIT, move |conn| {
            let tx = conn.transaction()?;
            let mut rows = 0;
            let mut orphaned: Vec<(i64, String)> = Vec::new();
            for e in cache_expired(&tx, now, batch)? {
                rows += cache_delete(&tx, e.plugin_ref, &e.cache_key)?;
                if let Some(img) = e.poster_image_id
                    && poster_refcount(&tx, e.plugin_ref, &img)? == 0
                {
                    orphaned.push((e.plugin_ref, img));
                }
            }
            tx.commit()?;
            Ok((rows, orphaned))
        });
        if let Ok((rows, orphaned)) = res {
            report.cache_rows = rows;
            for (pr, img) in orphaned {
                if let Some(id) = ImageId::parse(&img) {
                    remove.entry(pr).or_default().push(id);
                }
            }
        }

        // ② 180일 지난 TMDB 이미지 — 참조를 끊고 지운다
        let cutoff = now - RETAIN_MS;
        for pr in names.keys().copied() {
            let old = self
                .s
                .pool
                .read(|c| {
                    let mut stmt = c.prepare_cached(
                        "SELECT image_id FROM plugin_images
                           WHERE plugin_ref = ?1 AND source = 'tmdb' AND fetched_at <= ?2 LIMIT ?3",
                    )?;
                    let ids = stmt
                        .query_map(params![pr, cutoff, batch as i64], |r| r.get::<_, String>(0))?
                        .collect::<rusqlite::Result<Vec<_>>>()?;
                    Ok(ids)
                })
                .unwrap_or_default();
            if old.is_empty() {
                continue;
            }
            let ids = old.clone();
            let _ = self.write_low(WRITE_WAIT, move |conn| {
                let tx = conn.transaction()?;
                for id in &ids {
                    tx.prepare_cached(
                        "UPDATE tmdb_cache SET poster_image_id = NULL WHERE plugin_ref = ?1 AND poster_image_id = ?2",
                    )?
                    .execute(params![pr, id])?;
                }
                tx.commit()?;
                Ok(())
            });
            remove
                .entry(pr)
                .or_default()
                .extend(old.iter().filter_map(|i| ImageId::parse(i)));
        }

        // ③ 오래 남은 대기 노드 작업 — 요청이 끝나지 못한 채 deferred 상한(30일)을 넘긴 것 (대기 자산은 요청 만료 때 함께 지운다)
        let before = now - self.t.deferred_max_age_ms;
        if let Ok(n) = self.write_low(WRITE_WAIT, move |conn| {
            Ok(node_waiters_delete_older(conn, before, batch)?)
        }) {
            report.node_waiters = n;
        }

        for (pr, ids) in remove {
            let Some(plugin_id) = names.get(&pr) else {
                continue;
            };
            match self.s.images.remove_images(plugin_id, &ids) {
                Ok(_) => report.images += ids.len(),
                Err(e) => {
                    tracing::warn!(plugin_id = %plugin_id, error = %e, "tmdb image cleanup failed")
                }
            }
        }
        report
    }
}
