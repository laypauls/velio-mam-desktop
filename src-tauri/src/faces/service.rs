//! `FaceService` — command 가 부르는 동기 메서드. 꺼짐이 기본이고, 켜기 전에 안내 확인(`noticeAccepted`)이 필요하다.

use std::sync::Arc;

use mam_ai::models::ids;
use mam_core::SharedClock;
use mam_core::faces::{
    AssetFace, DeleteReport, FaceAnalyzer, FaceError, FaceHub, FacePage, FaceScheduler, FaceStep,
    PersonCursor, PersonPage, PersonRef, group_threshold, is_enabled, is_notice_accepted,
    normalize_group_threshold, set_enabled, set_group_threshold, set_notice_accepted,
};
use mam_core::jobs::{JobKind, JobQueue};
use mam_db::{DbPool, Priority};

use super::analyzer::LocalFaceAnalyzer;
use super::types::*;
use crate::ai::{EventSink, ModelService};
use crate::error::{CommandError, ErrorCode};

pub struct FaceServiceDeps {
    pub pool: Arc<DbPool>,
    pub clock: SharedClock,
    pub queue: Arc<JobQueue>,
    pub models: Arc<ModelService>,
    pub analyzer: Arc<LocalFaceAnalyzer>,
    pub sink: Arc<dyn EventSink>,
    /// `MAMData` 루트 (벡터 파일 `faces/<model_id>/raw.f16`)
    pub data_root: std::path::PathBuf,
    /// `MAMData/cache` (얼굴 조각 `faces/...`)
    pub cache_root: std::path::PathBuf,
}

pub struct FaceService {
    pub(super) hub: Arc<FaceHub>,
    pub(super) sched: FaceScheduler,
    pub(super) models: Arc<ModelService>,
    pub(super) analyzer: Arc<LocalFaceAnalyzer>,
    pub(super) sink: Arc<dyn EventSink>,
    queue: Arc<JobQueue>,
    pool: Arc<DbPool>,
    /// 켤 때 기존 자산을 대기시키는 스레드 (시험이 끝을 기다릴 수 있게 보관한다)
    enqueue_thread: std::sync::Mutex<Option<std::thread::JoinHandle<()>>>,
}

type Res<T> = Result<T, CommandError>;

impl FaceService {
    pub fn new(d: FaceServiceDeps) -> Arc<Self> {
        let hub = FaceHub::new(Arc::clone(&d.pool), d.clock, d.data_root, d.cache_root);
        Arc::new(Self {
            sched: FaceScheduler::new(Arc::clone(&hub), Arc::clone(&d.queue)),
            hub,
            models: d.models,
            analyzer: d.analyzer,
            sink: d.sink,
            queue: d.queue,
            pool: d.pool,
            enqueue_thread: std::sync::Mutex::new(None),
        })
    }

    /// AI 실행기에 끼울 얼굴 단계 (`FaceJobExecutor`)
    pub fn step(&self) -> Arc<FaceStep> {
        Arc::new(FaceStep::new(
            Arc::clone(&self.hub),
            Arc::clone(&self.analyzer) as Arc<dyn FaceAnalyzer>,
        ))
    }

    pub(super) fn emit<T: serde::Serialize>(&self, event: &str, payload: &T) {
        match serde_json::to_value(payload) {
            Ok(v) => self.sink.emit(event, v),
            Err(e) => tracing::debug!(%e, "cannot serialize a faces event"),
        }
    }

    pub(super) fn changed(&self, reason: &'static str) {
        self.emit(CHANGED_EVENT, &FacesChanged { reason });
    }

    pub fn enabled(&self) -> Res<bool> {
        Ok(self
            .pool
            .read(|c| Ok::<_, mam_db::DbError>(is_enabled(c)?))?)
    }

    fn model_status(&self, id: &str) -> FaceModelStatus {
        match self.models.get(id) {
            Some(m) => FaceModelStatus {
                model_id: m.model_id,
                name: m.name,
                size_bytes: m.size_bytes,
                state: serde_json::to_value(m.state)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_else(|| "missing".into()),
                progress: m.progress,
                error_code: m.error_code,
            },
            None => FaceModelStatus {
                model_id: id.into(),
                name: id.into(),
                size_bytes: 0,
                state: "missing".into(),
                progress: None,
                error_code: None,
            },
        }
    }

    /// 켤 때 시작한 기존 자산 등록이 끝나길 기다린다 (시험 전용)
    #[cfg(test)]
    pub fn join_enqueue(&self) {
        let h = self
            .enqueue_thread
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(h) = h {
            let _ = h.join();
        }
    }

    pub fn paused(&self) -> bool {
        self.queue.is_paused(JobKind::Ai)
    }

    pub fn status(&self) -> Res<FacesStatus> {
        let (enabled, notice_accepted, threshold) = self.pool.read(|c| {
            Ok::<_, mam_db::DbError>((is_enabled(c)?, is_notice_accepted(c)?, group_threshold(c)?))
        })?;
        Ok(FacesStatus {
            enabled,
            notice_accepted,
            group_threshold: threshold,
            detector: self.model_status(ids::FACE_DETECT),
            embedder: self.model_status(ids::FACE_EMBED),
            counts: self.hub.counts()?,
            paused: self.paused(),
        })
    }

    /// 0.40~0.70 밖이거나 숫자가 아니면 `invalid_input`. 0.01 단위로 반올림해 저장한다 (이미 묶인 얼굴은 다시 판정하지 않는다).
    pub fn set_group_threshold(&self, value: f64) -> Res<FacesStatus> {
        let v = normalize_group_threshold(value).ok_or(FaceError::Invalid("groupThreshold"))?;
        self.pool.write(Priority::High, move |c| {
            set_group_threshold(c, v).map_err(mam_db::DbError::from)
        })?;
        self.status()
    }

    pub fn set_notice_accepted(&self, accepted: bool) -> Res<FacesStatus> {
        self.pool.write(Priority::High, move |c| {
            set_notice_accepted(c, accepted).map_err(mam_db::DbError::from)
        })?;
        self.status()
    }

    /// 모델 두 개의 다운로드를 시작한다 (이미 있거나 받는 중이면 아무것도 하지 않는다). **켜진 뒤에만** 부른다.
    pub(super) fn start_model_downloads(&self) {
        for id in [ids::FACE_DETECT, ids::FACE_EMBED] {
            if self.models.start_download(id).is_err() {
                tracing::warn!("cannot start a face model download");
            }
        }
    }

    /// 켜기: 안내 확인이 필요하다. 모델을 받기 시작하고 기존 자산 전체를 대기시킨다(백그라운드 스레드 — 큰 라이브러리도 바로 돌려준다).
    /// 끄기: 대기 작업을 정리하고 모델을 내려놓는다. `delete_data` 면 인물 데이터도 모두 지운다.
    pub fn set_enabled(self: &Arc<Self>, args: SetEnabledArgs) -> Res<FacesStatus> {
        if args.enabled {
            if !self.status()?.notice_accepted {
                return Err(CommandError::new(
                    ErrorCode::InvalidInput,
                    "invalid input: notice not accepted",
                ));
            }
            self.pool.write(Priority::High, |c| {
                set_enabled(c, true).map_err(mam_db::DbError::from)
            })?;
            self.start_model_downloads();
            let me = Arc::clone(self);
            let spawned = std::thread::Builder::new()
                .name("mam-faces-enqueue".into())
                .spawn(move || {
                    match me.sched.enqueue_existing() {
                        Ok(n) => {
                            tracing::info!(assets = n, "face recognition queued existing assets")
                        }
                        Err(_) => {
                            tracing::warn!("cannot queue existing assets for face recognition")
                        }
                    }
                    me.changed("settings");
                });
            match spawned {
                Ok(h) => {
                    *self
                        .enqueue_thread
                        .lock()
                        .unwrap_or_else(|e| e.into_inner()) = Some(h)
                }
                Err(_) => tracing::warn!(
                    "cannot start the face enqueue thread; the scheduler tick resumes it"
                ),
            }
        } else if args.delete_data {
            self.delete_all()?;
        } else {
            self.pool.write(Priority::High, |c| {
                set_enabled(c, false).map_err(mam_db::DbError::from)
            })?;
            self.sched.cancel_pending()?;
            self.analyzer.unload();
        }
        self.changed("settings");
        self.status()
    }

    /// 실패한 얼굴 작업을 다시 대기시킨다 (모델이 없으면 다시 받기 시작한다).
    pub fn retry_failed(&self) -> Res<usize> {
        if self.enabled()? {
            self.start_model_downloads();
        }
        Ok(self.sched.retry_failed()?)
    }

    /// 인물 데이터 모두 삭제 + 끄기 (원본·이전 백업은 건드리지 않는다)
    pub fn delete_all(&self) -> Res<DeleteReport> {
        let report = self.hub.delete_all(&self.sched)?;
        self.analyzer.unload();
        self.changed("delete");
        Ok(report)
    }

    // ── 조회 ─────────────────────────────────────────────────────────────

    pub fn persons(
        &self,
        query: Option<String>,
        cursor: Option<PersonCursor>,
        limit: usize,
    ) -> Res<PersonPage> {
        Ok(self.hub.list_persons(query.as_deref(), cursor, limit)?)
    }

    pub fn persons_get(&self, ids: &[i64]) -> Res<Vec<PersonRef>> {
        Ok(self.hub.persons_get(ids)?)
    }

    pub fn person_faces(
        &self,
        person_id: Option<i64>,
        after_face_id: Option<i64>,
        limit: usize,
    ) -> Res<FacePage> {
        Ok(self.hub.person_faces(person_id, after_face_id, limit)?)
    }

    pub fn asset_faces(&self, asset_id: i64) -> Res<Vec<AssetFace>> {
        Ok(self.hub.asset_faces(asset_id)?)
    }

    // ── 편집 (성공하면 `faces://changed`) ────────────────────────────────

    pub fn rename(&self, person_id: i64, name: Option<String>) -> Res<()> {
        self.hub.rename(person_id, name.as_deref())?;
        self.changed("edit");
        Ok(())
    }

    pub fn merge(&self, target: i64, sources: &[i64]) -> Res<EditResult> {
        let out = self.hub.merge(target, sources)?;
        self.changed("edit");
        Ok(EditResult {
            person_id: out.person_id,
            faces: out.faces,
        })
    }

    pub fn delete_person(&self, person_id: i64) -> Res<PersonDeleteResult> {
        let out = self.hub.delete_person(person_id)?;
        self.changed("edit");
        Ok(PersonDeleteResult {
            released_faces: out.faces,
            changed_assets: out.assets,
        })
    }

    pub fn split(&self, face_ids: &[i64]) -> Res<EditResult> {
        let out = self.hub.split(face_ids)?;
        self.changed("edit");
        Ok(EditResult {
            person_id: out.person_id,
            faces: out.faces,
        })
    }

    pub fn move_faces(&self, face_ids: &[i64], person_id: i64) -> Res<EditResult> {
        let out = self.hub.move_faces(face_ids, person_id)?;
        self.changed("edit");
        Ok(EditResult {
            person_id: out.person_id,
            faces: out.faces,
        })
    }

    pub fn reject(&self, face_ids: &[i64], person_id: i64) -> Res<EditResult> {
        let out = self.hub.reject(face_ids, person_id)?;
        self.changed("edit");
        Ok(EditResult {
            person_id: out.person_id,
            faces: out.faces,
        })
    }
}
