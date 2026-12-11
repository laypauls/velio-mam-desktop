//! `plugin://struct-changed` 스로틀 (명세 §7.4) — 구성(플러그인·provider)별 **최대 1회/간격**, 마지막 변경은 반드시 1회 보낸다.
//!
//! 규칙: 마지막 방출이 간격보다 오래됐으면 즉시 방출한다. 간격 안이면 "뒤따르는 방출" 하나만 예약한다(이미 예약돼 있으면 합친다) —
//! 예약된 방출은 마지막 방출 시각 + 간격에 나가며, 그 사이 들어온 변경은 모두 그 한 번에 담긴다. 예약은 짧은 수명의 스레드 1개가 맡는다
//! (구성당 최대 1개, 간격 안에 끝난다). 방출 함수는 락 밖에서 부른다.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::api::{StructChanged, StructSink};

/// 제품 기본 간격 — 구성당 1초에 1회
pub(super) const STRUCT_NOTIFY_GAP: Duration = Duration::from_secs(1);

#[derive(Default)]
struct Slot {
    last: Option<Instant>,
    /// 뒤따르는 방출이 예약돼 있다
    trailing: bool,
}

pub(super) struct StructNotifier {
    sink: StructSink,
    gap: Duration,
    slots: Arc<Mutex<HashMap<(String, String), Slot>>>,
}

impl StructNotifier {
    pub(super) fn new(sink: StructSink, gap: Duration) -> Self {
        Self {
            sink,
            gap,
            slots: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// 구성 데이터가 기록됐다 — 즉시 또는 간격 뒤에 `on_struct_change` 로 알린다
    pub(super) fn notify(&self, plugin: &str, provider: &str) {
        let key = (plugin.to_owned(), provider.to_owned());
        let now = Instant::now();
        let wait = {
            let mut slots = self.slots.lock().unwrap_or_else(|p| p.into_inner());
            let slot = slots.entry(key.clone()).or_default();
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
            None => (self.sink)(changed(&key)),
            Some(wait) => self.schedule(key, wait),
        }
    }

    fn schedule(&self, key: (String, String), wait: Duration) {
        let (slots, sink) = (Arc::clone(&self.slots), Arc::clone(&self.sink));
        let spawned = std::thread::Builder::new()
            .name("mam-plugin-struct-notify".into())
            .spawn({
                let key = key.clone();
                move || {
                    std::thread::sleep(wait);
                    {
                        let mut slots = slots.lock().unwrap_or_else(|p| p.into_inner());
                        if let Some(s) = slots.get_mut(&key) {
                            s.trailing = false;
                            s.last = Some(Instant::now());
                        }
                    }
                    sink(changed(&key));
                }
            });
        if let Err(e) = spawned {
            // 스레드를 만들지 못하면 예약을 풀고 지금 보낸다 (알림 누락보다 한 번 더 보내는 편이 안전하다)
            tracing::warn!(error = %e, "cannot schedule struct-changed notification");
            if let Some(s) = self
                .slots
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get_mut(&key)
            {
                s.trailing = false;
                s.last = Some(Instant::now());
            }
            (self.sink)(changed(&key));
        }
    }
}

fn changed(key: &(String, String)) -> StructChanged {
    StructChanged {
        plugin_id: key.0.clone(),
        provider_id: key.1.clone(),
    }
}

#[cfg(test)]
mod tests {
    //! 분류: Boundary(간격 안/밖) / Concurrency(합치기) / Time(뒤따르는 방출 보장). 대기는 채널 수신 타임아웃뿐이다.
    use std::sync::mpsc::{Receiver, channel};

    use super::*;

    fn notifier(gap: Duration) -> (StructNotifier, Receiver<StructChanged>) {
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        let sink: StructSink = Arc::new(move |c| {
            let _ = tx.lock().unwrap().send(c);
        });
        (StructNotifier::new(sink, gap), rx)
    }

    #[test]
    fn t_pstruct_47_first_change_is_immediate_and_burst_collapses_into_one_trailing_emit() {
        // Arrange
        let (n, rx) = notifier(Duration::from_millis(150));

        // Act — 첫 변경 + 간격 안의 연속 변경 4번
        n.notify("p", "tv");
        for _ in 0..4 {
            n.notify("p", "tv");
        }

        // Assert — 즉시 1회 + 뒤따르는 1회만 (총 2회), 그 뒤에는 더 없다
        assert_eq!(rx.try_recv().unwrap().provider_id, "tv");
        assert!(rx.try_recv().is_err(), "burst must not emit again at once");
        let trailing = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the last change must be reported");
        assert_eq!(
            (trailing.plugin_id.as_str(), trailing.provider_id.as_str()),
            ("p", "tv")
        );
        assert!(
            rx.recv_timeout(Duration::from_millis(400)).is_err(),
            "exactly two emits"
        );
    }

    #[test]
    fn t_pstruct_47b_structures_are_throttled_independently_and_a_later_change_emits_again() {
        // Arrange
        let (n, rx) = notifier(Duration::from_millis(60));

        // Act / Assert — 서로 다른 구성은 서로를 막지 않는다
        n.notify("p", "tv");
        n.notify("p", "movies");
        assert_eq!(
            (
                rx.try_recv().unwrap().provider_id,
                rx.try_recv().unwrap().provider_id
            ),
            ("tv".to_owned(), "movies".to_owned())
        );
        // 간격이 지난 뒤의 변경은 다시 즉시 방출된다 (예약 상태가 남지 않았다)
        std::thread::sleep(Duration::from_millis(120));
        n.notify("p", "tv");
        assert_eq!(rx.try_recv().unwrap().provider_id, "tv");
    }
}
