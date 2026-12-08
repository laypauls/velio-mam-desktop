//! `tmdb://changed` 스로틀 (명세 §8.1) — 플러그인별 **최대 1회/간격**, 마지막 변경은 반드시 1회 보낸다.
//!
//! 규칙(구성 알림 `StructNotifier` 와 같다): 마지막 방출이 간격보다 오래됐으면 즉시, 간격 안이면 "뒤따르는 방출" 하나만 예약한다
//! (이미 예약돼 있으면 합친다). 예약은 짧은 수명의 스레드 1개(플러그인당 최대 1개)가 맡는다. 방출 함수는 락 밖에서 부른다.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mam_core::tmdb::MetaTargets;
use serde::Serialize;

use crate::ai::EventSink;

pub const TMDB_CHANGED_EVENT: &str = "tmdb://changed";
/// 제품 간격 — 플러그인당 1초에 1회
pub const NOTIFY_GAP: Duration = Duration::from_secs(1);

/// `tmdb://changed` 페이로드
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TmdbChanged {
    pub plugin_id: String,
}

type Emit = Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Default)]
struct Slot {
    last: Option<Instant>,
    /// 뒤따르는 방출이 예약돼 있다
    trailing: bool,
}

pub struct TmdbNotifier {
    emit: Emit,
    gap: Duration,
    slots: Arc<Mutex<HashMap<String, Slot>>>,
    /// 메타 소유자(E) → 대상 구성 플러그인 — 있으면 E 알림을 대상 플러그인에도 보낸다 (화면 무효화는 노드 소유자 id 로 건다)
    targets: Option<Arc<dyn MetaTargets>>,
}

impl TmdbNotifier {
    /// 이벤트 싱크로 보낸다 — 제품 간격은 [`NOTIFY_GAP`], 시험은 0(모든 변경이 즉시 나간다)
    pub fn for_sink_with_gap(sink: Arc<dyn EventSink>, gap: Duration) -> Self {
        Self::new(
            Arc::new(move |plugin: &str| {
                let payload = TmdbChanged {
                    plugin_id: plugin.to_owned(),
                };
                match serde_json::to_value(payload) {
                    Ok(v) => sink.emit(TMDB_CHANGED_EVENT, v),
                    Err(e) => tracing::debug!(%e, "cannot serialize tmdb event"),
                }
            }),
            gap,
        )
    }

    pub fn new(emit: Emit, gap: Duration) -> Self {
        Self {
            emit,
            gap,
            slots: Arc::new(Mutex::new(HashMap::new())),
            targets: None,
        }
    }

    /// E 의 변경을 E 의 대상 구성 플러그인에도 알리게 한다 (제품 배선 — 스로틀은 플러그인별로 따로 적용된다)
    pub fn with_targets(mut self, targets: Arc<dyn MetaTargets>) -> Self {
        self.targets = Some(targets);
        self
    }

    /// 캐시·포스터·연결이 바뀌었다 — 즉시 또는 간격 뒤에 알린다. 대상 구성 플러그인이 있으면 그 각각에도 같은 페이로드 모양으로 알린다
    pub fn notify(&self, plugin: &str) {
        self.notify_one(plugin);
        let Some(targets) = &self.targets else {
            return;
        };
        let mut seen: Vec<String> = vec![plugin.to_owned()];
        for tree in targets.targets_of(plugin) {
            if !seen.contains(&tree.plugin_id) {
                self.notify_one(&tree.plugin_id);
                seen.push(tree.plugin_id);
            }
        }
    }

    fn notify_one(&self, plugin: &str) {
        let now = Instant::now();
        let wait = {
            let mut slots = self.slots.lock().unwrap_or_else(|p| p.into_inner());
            let slot = slots.entry(plugin.to_owned()).or_default();
            if slot.trailing {
                return; // 예약된 방출이 이 변경까지 담는다
            }
            match slot.last.filter(|l| now.duration_since(*l) < self.gap) {
                None => {
                    slot.last = Some(now);
                    None
                }
                Some(last) => {
                    slot.trailing = true;
                    Some(self.gap.saturating_sub(now.duration_since(last)))
                }
            }
        };
        match wait {
            None => (self.emit)(plugin),
            Some(wait) => self.schedule(plugin.to_owned(), wait),
        }
    }

    fn schedule(&self, plugin: String, wait: Duration) {
        let (slots, emit) = (Arc::clone(&self.slots), Arc::clone(&self.emit));
        let spawned = std::thread::Builder::new()
            .name("mam-tmdb-notify".into())
            .spawn({
                let plugin = plugin.clone();
                move || {
                    std::thread::sleep(wait);
                    {
                        let mut slots = slots.lock().unwrap_or_else(|p| p.into_inner());
                        if let Some(s) = slots.get_mut(&plugin) {
                            s.trailing = false;
                            s.last = Some(Instant::now());
                        }
                    }
                    emit(&plugin);
                }
            });
        if let Err(e) = spawned {
            // 스레드를 만들지 못하면 예약을 풀고 지금 보낸다 (알림 누락보다 한 번 더 보내는 편이 안전하다)
            tracing::warn!(error = %e, "cannot schedule tmdb-changed notification");
            if let Some(s) = self
                .slots
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get_mut(&plugin)
            {
                s.trailing = false;
                s.last = Some(Instant::now());
            }
            (self.emit)(&plugin);
        }
    }
}

#[cfg(test)]
mod tests {
    //! 분류: Boundary(간격 안/밖) / Concurrency(합치기) / Time(뒤따르는 방출 보장) / Happy(이벤트 페이로드). 대기는 채널 수신 타임아웃뿐이다.
    use std::sync::mpsc::{Receiver, channel};

    use super::*;

    fn notifier(gap: Duration) -> (TmdbNotifier, Receiver<String>) {
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        let emit: Emit = Arc::new(move |p: &str| {
            let _ = tx.lock().unwrap().send(p.to_owned());
        });
        (TmdbNotifier::new(emit, gap), rx)
    }

    #[test]
    fn t_tmdb_notify_01_first_change_is_immediate_and_a_burst_collapses_into_one_trailing_emit() {
        // Arrange
        let (n, rx) = notifier(Duration::from_millis(150));

        // Act: 첫 변경 + 간격 안의 연속 변경 4번
        n.notify("p");
        for _ in 0..4 {
            n.notify("p");
        }

        // Assert: 즉시 1회 + 뒤따르는 1회만, 그 뒤에는 더 없다
        assert_eq!(rx.try_recv().unwrap(), "p");
        assert!(rx.try_recv().is_err(), "burst must not emit again at once");
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5))
                .expect("the last change must be reported"),
            "p"
        );
        assert!(
            rx.recv_timeout(Duration::from_millis(400)).is_err(),
            "exactly two emits"
        );
    }

    #[test]
    fn t_tmdb_notify_02_plugins_are_throttled_independently_and_a_quiet_gap_resets_the_window() {
        // Arrange
        let (n, rx) = notifier(Duration::from_millis(100));

        // Act
        n.notify("a");
        n.notify("b");
        std::thread::sleep(Duration::from_millis(160));
        n.notify("a");

        // Assert: 서로 다른 플러그인은 각자 즉시, 간격이 지난 뒤의 변경도 즉시
        let got: Vec<String> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert_eq!(got, ["a", "b", "a"]);
    }

    #[test]
    fn t_tmdb_notify_03_event_payload_is_camel_case_and_carries_only_the_plugin_id() {
        // Arrange / Act
        let json = serde_json::to_value(TmdbChanged {
            plugin_id: "app.velio.tmdb-mapper".into(),
        })
        .unwrap();

        // Assert
        assert_eq!(
            json,
            serde_json::json!({"pluginId": "app.velio.tmdb-mapper"})
        );
        assert_eq!(TMDB_CHANGED_EVENT, "tmdb://changed");
    }
}
