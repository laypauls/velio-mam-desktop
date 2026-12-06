//! 제품 스레드 2개 — `Condvar` 대기, `stop` 이 정리하고 합류한다. 스레드 0 은 유지 작업(`maintenance`)도 맡는다.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use super::{TmdbWorkerDeps, WorkerCore};

pub struct TmdbWorker {
    core: Arc<WorkerCore>,
    threads: Mutex<Vec<JoinHandle<()>>>,
}

impl TmdbWorker {
    pub fn start(deps: TmdbWorkerDeps) -> std::io::Result<Self> {
        let core = WorkerCore::new(deps);
        let mut threads = Vec::new();
        for i in 0..2 {
            let c = Arc::clone(&core);
            threads.push(
                std::thread::Builder::new()
                    .name(format!("mam-tmdb-{i}"))
                    .spawn(move || c.run(i))?,
            );
        }
        Ok(Self {
            core,
            threads: Mutex::new(threads),
        })
    }

    pub fn core(&self) -> &Arc<WorkerCore> {
        &self.core
    }

    pub fn wake(&self) {
        self.core.wake();
    }

    /// 정지 신호만 보낸다 (기다리지 않는다) — 종료 때 다른 서비스의 정지 신호와 함께 먼저 보낸다
    pub fn request_stop(&self) {
        self.core.stop.store(true, Ordering::SeqCst);
        self.core.wake();
    }

    /// 정지 신호 뒤 `grace` 안에서만 기다린다. 조회 중인 스레드(HTTP 대기)는 기한을 넘기면 떼어 둔다. 떼어 낸 수
    pub fn stop_within(&self, grace: std::time::Duration) -> usize {
        self.request_stop();
        let handles: Vec<_> = self
            .threads
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .drain(..)
            .collect();
        crate::join::join_within(handles, grace)
    }

    pub fn stop(&self) {
        self.core.stop.store(true, Ordering::SeqCst);
        self.core.wake();
        let handles: Vec<_> = self
            .threads
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .drain(..)
            .collect();
        for h in handles {
            let _ = h.join();
        }
    }
}

impl Drop for TmdbWorker {
    fn drop(&mut self) {
        self.stop();
    }
}
