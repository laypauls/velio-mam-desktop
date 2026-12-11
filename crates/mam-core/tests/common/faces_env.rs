//! 얼굴 인식 통합 테스트 환경 — 실제 SQLite(V32 포함) + 가짜 분석기(벡터는 축 단위 벡터 + 잡음) + 실제 벡터 파일·얼굴 조각 폴더(임시).
//! 테스트 파일은 `mod common; #[path = "common/ai_env.rs"] mod ai_env; #[path = "common/faces_env.rs"] mod faces_env;` 로 포함한다.
#![allow(dead_code)]

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::ai_env::AiEnv;
use mam_core::faces::*;
use mam_core::jobs::{Job, JobKind, JobOutcome};
use mam_db::Priority;

pub const DIM: usize = 8;

/// `axis` 축 방향 단위 벡터 + 작은 잡음 (같은 축끼리 코사인 ~1, 다른 축끼리 ~0)
pub fn vec_of(axis: usize, wiggle: f32) -> Vec<f32> {
    let mut v = [0.01f32; DIM];
    v[axis % DIM] = 1.0;
    v[(axis + 1) % DIM] += wiggle;
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    v.iter().map(|x| x / n).collect()
}

pub fn face_at(axis: usize, frame_ms: Option<i64>) -> FoundFace {
    FoundFace {
        frame_ms,
        bbox: [0.1, 0.1, 0.3, 0.3],
        det_score: 0.9,
        quality: 0.8,
        embedding: vec_of(axis, 0.02),
        crop_webp: b"webp-crop".to_vec(),
    }
}

/// 요청을 기록하고, 스크립트(있으면)나 `default` 에 지정한 축들로 얼굴을 돌려준다.
pub struct FakeAnalyzer {
    pub ready: AtomicBool,
    pub calls: Mutex<Vec<FaceRequest>>,
    pub script: Mutex<VecDeque<Result<Vec<FoundFace>, FaceFailure>>>,
    pub axes: Mutex<Vec<usize>>,
    /// 분석 도중(원본을 읽는 동안) 실행할 동작 — 끄기·삭제와의 경합을 흉내낸다
    pub hook: Mutex<Option<Box<dyn Fn() + Send>>>,
}

impl FaceAnalyzer for FakeAnalyzer {
    fn model(&self) -> ModelInfo {
        ModelInfo {
            model_id: "sface-test".into(),
            model_version: "t1".into(),
            dimension: DIM,
        }
    }
    fn ready(&self) -> bool {
        self.ready.load(Ordering::SeqCst)
    }
    fn analyze(
        &self,
        req: &FaceRequest,
        _cancel: &dyn Fn() -> bool,
    ) -> Result<Vec<FoundFace>, FaceFailure> {
        self.calls.lock().unwrap().push(req.clone());
        if let Some(h) = self.hook.lock().unwrap().as_ref() {
            h();
        }
        if let Some(r) = self.script.lock().unwrap().pop_front() {
            return r;
        }
        Ok(self
            .axes
            .lock()
            .unwrap()
            .iter()
            .map(|a| face_at(*a, None))
            .collect())
    }
}

pub struct FaceEnv {
    pub ai: AiEnv,
    pub hub: Arc<FaceHub>,
    pub sched: FaceScheduler,
    pub step: Arc<FaceStep>,
    pub analyzer: Arc<FakeAnalyzer>,
}

impl FaceEnv {
    pub fn new() -> Self {
        let ai = AiEnv::new();
        let hub = FaceHub::new(
            Arc::clone(&ai.env.pool),
            ai.env.clock.clone(),
            ai.env.data.clone(),
            ai.cache.clone(),
        );
        let analyzer = Arc::new(FakeAnalyzer {
            ready: AtomicBool::new(true),
            calls: Mutex::default(),
            script: Mutex::default(),
            axes: Mutex::default(),
            hook: Mutex::default(),
        });
        let step = Arc::new(FaceStep::new(Arc::clone(&hub), analyzer.clone()));
        let sched = FaceScheduler::new(Arc::clone(&hub), Arc::clone(&ai.queue));
        Self {
            ai,
            hub,
            sched,
            step,
            analyzer,
        }
    }

    pub fn set_enabled(&self, on: bool) {
        self.ai
            .env
            .pool
            .write(Priority::High, move |c| {
                set_enabled(c, on).map_err(mam_db::DbError::from)
            })
            .unwrap();
    }

    /// 대기열에서 AI 작업 1건을 꺼내 얼굴 단계만 실행하고 결과를 큐에 반영한다.
    pub fn run_next(&self) -> Option<(i64, StepOutcome)> {
        let job: Job = self.ai.queue.claim_next(&[JobKind::Ai]).unwrap()?;
        let out = self.step.run(&job, &|| false).unwrap();
        let res = match out {
            StepOutcome::Retry(c) => Err(mam_core::jobs::JobError::retryable(c)),
            StepOutcome::Yield => Ok(JobOutcome::Yielded),
            _ => Ok(JobOutcome::Done),
        };
        self.ai.queue.finish(&job, res).unwrap();
        Some((job.asset_id.unwrap(), out))
    }

    pub fn run_all(&self) -> Vec<(i64, StepOutcome)> {
        std::iter::from_fn(|| self.run_next()).collect()
    }

    /// 상태 행이 없는 자산 하나를 활성 자산 + 영상이면 메타 `done` 으로 만든다.
    pub fn add(&self, media: &str) -> i64 {
        let id = self.ai.add_asset(media);
        self.sync_stat(id);
        if media == "video" {
            self.ai.w(move |c, _| {
                c.execute(
                    "INSERT OR REPLACE INTO asset_derivatives (asset_id, kind, state, updated_at)
                     VALUES (?1, 'meta', 'done', 1)",
                    [id],
                )
                .unwrap();
            });
        }
        id
    }

    /// DB 의 크기·수정 시각을 디스크의 실제 파일에 맞춘다 (스캔이 끝난 상태)
    pub fn sync_stat(&self, id: i64) {
        let path = self.source_path(id);
        let meta = std::fs::metadata(path).unwrap();
        let (size, ms) = (
            meta.len() as i64,
            mam_core::identity::modified_ms(meta.modified().unwrap()),
        );
        self.ai.w(move |c, _| {
            c.execute(
                "UPDATE media_assets SET file_size = ?2, modified_at = ?3 WHERE asset_id = ?1",
                rusqlite::params![id, size, ms],
            )
            .unwrap();
        });
    }

    pub fn source_path(&self, id: i64) -> std::path::PathBuf {
        let rel: String = self.ai.env.read(|c| {
            c.query_row(
                "SELECT rel_path FROM file_locations WHERE asset_id = ?1",
                [id],
                |r| r.get(0),
            )
            .unwrap()
        });
        self.ai.env.vol.join(rel)
    }

    pub fn count(&self, sql: &str) -> i64 {
        self.ai.env.count(sql)
    }

    pub fn state(&self, asset: i64) -> Option<(String, Option<String>)> {
        self.ai.env.read(|c| {
            c.query_row(
                "SELECT state, error_code FROM face_task_state WHERE asset_id = ?1",
                [asset],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok()
        })
    }

    pub fn person_of(&self, face: i64) -> Option<i64> {
        self.ai.env.read(|c| {
            c.query_row(
                "SELECT person_id FROM faces WHERE face_id = ?1",
                [face],
                |r| r.get(0),
            )
            .unwrap()
        })
    }

    /// 자산의 얼굴 id (생성 순)
    pub fn faces_of(&self, asset: i64) -> Vec<i64> {
        self.ai.env.read(|c| {
            let mut s = c
                .prepare("SELECT face_id FROM faces WHERE asset_id = ?1 ORDER BY face_id")
                .unwrap();
            s.query_map([asset], |r| r.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        })
    }

    /// 자산 하나를 켠 상태로 등록·처리해 얼굴을 만든다 (`axes` 마다 얼굴 하나).
    pub fn process(&self, media: &str, axes: &[usize]) -> i64 {
        *self.analyzer.axes.lock().unwrap() = axes.to_vec();
        let id = self.add(media);
        self.sched.enqueue_new_asset(id).unwrap();
        self.run_all();
        id
    }

    pub fn revision(&self, asset: i64) -> i64 {
        self.ai.env.read(|c| {
            c.query_row(
                "SELECT revision FROM media_assets WHERE asset_id = ?1",
                [asset],
                |r| r.get(0),
            )
            .unwrap()
        })
    }

    pub fn outbox(&self, asset: i64) -> Vec<i64> {
        self.ai.env.read(|c| {
            let mut s = c
                .prepare("SELECT priority FROM search_outbox WHERE asset_id = ?1 ORDER BY event_id")
                .unwrap();
            s.query_map([asset], |r| r.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        })
    }
}
