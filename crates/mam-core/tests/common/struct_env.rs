//! 플러그인 구성 시험 공용 — 실제 SQLite(마이그레이션 적용) + `StructService` + SQL 로 심는 자산·폴더·소속.
#![allow(dead_code)]

use std::sync::Arc;

use mam_core::SharedClock;
use mam_core::library_groups::LibraryGroups;
use mam_core::plugin_struct::{ExcludeRef, StructParams, StructService};
use mam_db::plugin_registry::{ensure, ensure_provider};
use mam_db::plugin_struct::edits::move_assets;
use mam_db::plugin_struct::members::{MemberRecord, record_member};
use mam_db::plugin_struct::nodes::{PathStep, ensure_path};
use mam_db::{DbPool, Priority, migrate, open, path_key};
use tempfile::TempDir;

use crate::common::env::AtomicClock;

pub const PLUGIN: &str = "com.example.series";
pub const PROVIDER: &str = "tree";

pub struct SEnv {
    pub dir: TempDir,
    pub pool: Arc<DbPool>,
    pub svc: StructService,
    /// 라이브러리 그룹 서비스 (같은 풀)
    pub groups: LibraryGroups,
    pub vol: i64,
    pub pr: i64,
    pub vr: i64,
}

impl SEnv {
    pub fn new() -> Self {
        let dir = TempDir::new().unwrap();
        let db_path = dir.path().join("mam.sqlite");
        let clock: SharedClock = Arc::new(AtomicClock::new());
        let (vol, pr, vr) = {
            let mut conn = open(&db_path).unwrap();
            migrate(&mut conn, &dir.path().join("backups"), &*clock).unwrap();
            conn.execute(
                "INSERT INTO volumes (kind, volume_key, last_seen_at) VALUES ('fixed', 'vol-a', 1)",
                [],
            )
            .unwrap();
            let vol = conn.last_insert_rowid();
            let pr = ensure(&conn, PLUGIN).unwrap();
            let vr = ensure_provider(&conn, pr, PROVIDER).unwrap();
            (vol, pr, vr)
        };
        let pool = Arc::new(DbPool::open(&db_path, 2).unwrap());
        let groups = LibraryGroups::new(Arc::clone(&pool), Arc::clone(&clock));
        let svc = StructService::new(Arc::clone(&pool), clock);
        Self {
            dir,
            pool,
            svc,
            groups,
            vol,
            pr,
            vr,
        }
    }

    pub fn exec(&self, sql: &str) {
        let sql = sql.to_owned();
        self.pool
            .write(Priority::High, move |c| Ok(c.execute_batch(&sql)))
            .unwrap()
            .unwrap();
    }

    pub fn count(&self, sql: &str) -> i64 {
        let sql = sql.to_owned();
        self.pool
            .read(|c| Ok(c.query_row(&sql, [], |r| r.get(0))))
            .unwrap()
            .unwrap()
    }

    /// 관리 폴더 (`rel_root` 는 볼륨 기준, 숨김·사용 여부 지정). 폴더 id
    pub fn folder(&self, rel_root: &str, hidden: bool, enabled: bool) -> i64 {
        let (vol, key, rel, hidden, enabled) = (
            self.vol,
            path_key(rel_root).unwrap_or_default(),
            rel_root.to_owned(),
            i64::from(hidden),
            i64::from(enabled),
        );
        self.pool
            .write(Priority::High, move |c| {
                c.execute(
                    "INSERT INTO managed_folders (volume_id, rel_root, path_key, display_path, created_at, hidden, enabled)
                     VALUES (?1, ?2, ?3, ?2, 1, ?4, ?5)",
                    rusqlite::params![vol, rel, key, hidden, enabled],
                )?;
                Ok(c.last_insert_rowid())
            })
            .unwrap()
    }

    /// 그룹 만들기 (연결 폴더 id) -> group_id
    pub fn grp(&self, name: &str, folders: &[i64]) -> i64 {
        self.groups.create(name, folders).unwrap().group_id
    }

    /// 자산 변경 흉내 — 실제 코드는 위치·상태 변경마다 outbox 이벤트를 남긴다 (캐시 지문·폴더 건수 도장이 이 값을 본다)
    pub fn bump_outbox(&self) {
        self.exec(
            "INSERT INTO search_outbox (asset_id, revision, event_type, created_at) VALUES (1, 1, 'upsert', 1)",
        );
    }

    pub fn set_hidden(&self, folder_id: i64, hidden: bool) {
        self.exec(&format!(
            "UPDATE managed_folders SET hidden = {} WHERE folder_id = {folder_id}",
            i64::from(hidden)
        ));
    }

    /// 활성 이미지 자산 + 활성 위치 (`rel_path` 는 볼륨 기준)
    pub fn asset(&self, rel_path: &str) -> i64 {
        self.asset_of(rel_path, "image")
    }

    pub fn asset_of(&self, rel_path: &str, media_type: &str) -> i64 {
        let (vol, rel, key, kind) = (
            self.vol,
            rel_path.to_owned(),
            path_key(rel_path).unwrap(),
            media_type.to_owned(),
        );
        self.pool
            .write(Priority::High, move |c| {
                c.execute(
                    "INSERT INTO media_assets (media_type, file_size, modified_at, created_at, updated_at)
                     VALUES (?1, 1234, 1, 1, 1)",
                    [&kind],
                )?;
                let id = c.last_insert_rowid();
                c.execute(
                    "INSERT INTO file_locations (asset_id, volume_id, rel_path, path_key, last_seen_at)
                     VALUES (?1, ?2, ?3, ?4, 1)",
                    rusqlite::params![id, vol, rel, key],
                )?;
                Ok(id)
            })
            .unwrap()
    }

    /// 키 = 제목인 경로의 잎 노드 (ensure)
    pub fn node(&self, keys: &[&str]) -> i64 {
        self.node_sorted(keys, None)
    }

    /// 잎 노드에 정렬 키를 준다
    pub fn node_sorted(&self, keys: &[&str], sort: Option<&str>) -> i64 {
        self.node_sorted_in(self.vr, keys, sort)
    }

    /// 다른 구성(`vr`)의 키 = 제목인 경로 잎 노드
    pub fn node_in(&self, vr: i64, keys: &[&str]) -> i64 {
        self.node_sorted_in(vr, keys, None)
    }

    pub fn node_sorted_in(&self, vr: i64, keys: &[&str], sort: Option<&str>) -> i64 {
        let keys: Vec<String> = keys.iter().map(|k| (*k).to_owned()).collect();
        let sort = sort.map(str::to_owned);
        let pr = self.pr;
        self.pool
            .write(Priority::High, move |c| {
                let tx = c.transaction()?;
                let steps: Vec<PathStep<'_>> = keys
                    .iter()
                    .enumerate()
                    .map(|(i, k)| PathStep {
                        key: k,
                        title: k,
                        sort_key: if i + 1 == keys.len() {
                            sort.as_deref()
                        } else {
                            None
                        },
                    })
                    .collect();
                let id = ensure_path(&tx, pr, vr, &steps, 1).unwrap();
                tx.commit()?;
                Ok(id)
            })
            .unwrap()
    }

    /// 소속 기록 (`record_member` — 세대가 오른다)
    pub fn member(&self, asset: i64, node: Option<i64>, sort: &str, confidence: f64) {
        self.member_in(self.vr, asset, node, sort, confidence);
    }

    /// 다른 구성(`vr`)의 소속 기록
    pub fn member_in(&self, vr: i64, asset: i64, node: Option<i64>, sort: &str, confidence: f64) {
        let (pr, sort) = (self.pr, sort.to_owned());
        self.pool
            .write(Priority::High, move |c| {
                let tx = c.transaction()?;
                record_member(
                    &tx,
                    pr,
                    vr,
                    asset,
                    &MemberRecord {
                        node_id: node,
                        sort_key: &sort,
                        label: None,
                        confidence,
                        seen: None,
                    },
                    1,
                )
                .unwrap();
                tx.commit()?;
                Ok(())
            })
            .unwrap();
    }

    /// 같은 플러그인의 다른 구성 provider (레지스트리 ensure)
    pub fn provider(&self, name: &str) -> i64 {
        let (pr, name) = (self.pr, name.to_owned());
        self.pool
            .write(Priority::High, move |c| Ok(ensure_provider(c, pr, &name)))
            .unwrap()
            .unwrap()
    }

    /// 다른 구성(`vr`)의 수정 (`node = None` = 구성에서 제외) — 세대가 오른다
    pub fn override_in(&self, vr: i64, asset: i64, node: Option<i64>) {
        let pr = self.pr;
        self.pool
            .write(Priority::High, move |c| {
                let tx = c.transaction()?;
                move_assets(&tx, pr, vr, &[asset], node, 1).unwrap();
                tx.commit()?;
                Ok(())
            })
            .unwrap();
    }

    pub fn params(&self, min_members: u32, min_confidence: f64) -> StructParams {
        self.params_ex(min_members, min_confidence, vec![])
    }

    /// 다른 구성 제외 선언을 포함한 manifest 값
    pub fn params_ex(
        &self,
        min_members: u32,
        min_confidence: f64,
        exclude: Vec<ExcludeRef>,
    ) -> StructParams {
        StructParams {
            asset_kinds: vec![],
            min_members,
            min_confidence,
            exclude_by: exclude,
        }
    }

    pub fn census(&self, params: &StructParams) -> std::sync::Arc<mam_core::plugin_struct::Census> {
        self.svc.census(PLUGIN, PROVIDER, params).unwrap()
    }
}
