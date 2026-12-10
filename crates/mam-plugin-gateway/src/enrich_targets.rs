//! 보강 대상 레지스트리 `EnrichTargets` (명세 §3.2) — "어느 보강 provider(E)가 어느 구성 트리를 맡는가"를 메모리에 둔다.
//!
//! 권한 레지스트리(`GrantRegistry`)와 같은 방식이다: 런타임이 설치·활성·권한·업그레이드·제거 때마다 전체를 다시 만들어
//! [`EnrichTargets::replace`] 로 넘기고, 구성 기록 경로(`record_struct_write`)가 같은 트랜잭션에서 touch 할 보강자를 여기서 묻는다.
//! 락은 말단이다(DB·호스트 호출 중 보유 금지). 낡아도 안전하다 — 디스패처의 시드 패스가 빠진 작업 행을 채운다.
//!
//! 세 가지를 함께 든다.
//! 1. 선언 목록 — 보강 provider(`EnricherDecl`)·shape 구성 provider(`TreeDecl`). `active` 는 "지금 디스패치·touch 대상인가"
//!    (보강: 켜짐 ∧ 상태 Ok ∧ 원천 권한 허용 / 구성: 켜짐 ∧ 상태 Ok).
//! 2. 디스패처 깨우기(`wake`) — touch 커밋·레지스트리 교체 때 최선 노력으로 부른다.
//! 3. "보강자가 마지막으로 처리한 노드 제목" — 같은 key 에 다른 제목을 번갈아 기록하는 자산들이 있으면 매 기록이 `Retitled` 로
//!    보고된다. 이미 처리한 제목으로 되돌아온 `Retitled` 는 touch 하지 않아 재호출 반복을 막는다(제목이 실제로 바뀐 만큼만 재호출).

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, RwLock};
use std::time::Duration;

use mam_core::tmdb::{MetaTargets, TargetTree};

/// 기억하는 노드 수 상한 — 넘으면 비운다(비워도 정확성은 같고 재호출이 조금 늘 뿐이다)
const MAX_PROCESSED: usize = 200_000;

/// 보강 provider 선언 (E)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnricherDecl {
    pub plugin: String,
    pub provider: String,
    /// 대상 구성 shape (`mam_plugin_manifest::SHAPES` 이름)
    pub shape: &'static str,
    /// 원천 이름 (`SOURCES` 이름) — 연결 검증·권한 판단
    pub source: &'static str,
    /// 켜짐 ∧ 상태 Ok ∧ 원천 권한 허용
    pub active: bool,
}

/// shape 를 선언한 구성 provider
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeDecl {
    pub plugin: String,
    pub provider: String,
    pub shape: &'static str,
    /// 켜짐 ∧ 상태 Ok
    pub active: bool,
}

#[derive(Default)]
struct State {
    enrichers: Vec<EnricherDecl>,
    trees: Vec<TreeDecl>,
    generation: u64,
}

/// 처리한 노드의 식별 — DB 로컬 정수 키(보강자·노드 소유자)와 1단 노드 key
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NodeId {
    pub enricher: (i64, i64),
    pub owner: (i64, i64),
    pub key: String,
}

#[derive(Default)]
struct WakeFlag {
    flag: Mutex<bool>,
    cv: Condvar,
}

/// 보강·허용 상태가 바뀐 뒤 부르는 알림 (호스트가 TMDB 워커의 보수 패스를 앞당기는 데 쓴다)
pub type ChangeListener = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
pub struct EnrichTargets {
    state: RwLock<State>,
    wake: WakeFlag,
    processed: Mutex<HashMap<NodeId, u64>>,
    listener: RwLock<Option<ChangeListener>>,
}

fn title_hash(title: &str) -> u64 {
    let mut h = DefaultHasher::new();
    title.hash(&mut h);
    h.finish()
}

impl EnrichTargets {
    fn read(&self) -> std::sync::RwLockReadGuard<'_, State> {
        self.state.read().unwrap_or_else(|p| p.into_inner())
    }

    fn processed(&self) -> MutexGuard<'_, HashMap<NodeId, u64>> {
        self.processed.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// 선언 목록 전체를 교체한다. 내용이 바뀌었으면 세대를 올리고 디스패처를 깨운다 (같으면 아무 일도 없다)
    pub fn replace(&self, enrichers: Vec<EnricherDecl>, trees: Vec<TreeDecl>) {
        {
            let mut st = self.state.write().unwrap_or_else(|p| p.into_inner());
            if st.enrichers == enrichers && st.trees == trees {
                return;
            }
            st.enrichers = enrichers;
            st.trees = trees;
            st.generation += 1;
        }
        self.wake();
        self.notify_changed();
    }

    /// 상태 변경 알림을 받을 곳을 정한다 (하나만 — 다시 부르면 바꾼다). 부팅 때 워커를 만든 뒤 한 번 연결한다
    pub fn set_change_listener(&self, listener: ChangeListener) {
        *self.listener.write().unwrap_or_else(|p| p.into_inner()) = Some(listener);
    }

    /// 보강 선언(`replace` 가 바뀐 때)이나 허용 권한(런타임 `refresh_grants`)이 바뀐 뒤 부른다 — 연결된 곳이 없으면 아무 일도 없다.
    /// 두 갱신의 순서가 경로마다 달라(항목 교체 → 권한 / 권한 → 항목 교체) 양쪽에서 부른다: 마지막 알림은 항상 두 갱신 뒤에 온다.
    /// 락 밖에서 부르며 알림은 논블로킹이어야 한다
    pub fn notify_changed(&self) {
        let l = self
            .listener
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        if let Some(f) = l {
            f();
        }
    }

    /// 교체 횟수 — 디스패처가 시드를 다시 돌릴지 판단한다
    pub fn generation(&self) -> u64 {
        self.read().generation
    }

    /// 지금 디스패치 대상인 `(보강자, 대상 구성)` 쌍 — 구성이 켜져 있고 shape 가 같은 것
    pub fn active_pairs(&self) -> Vec<(EnricherDecl, TreeDecl)> {
        let st = self.read();
        let mut out = Vec::new();
        for e in st.enrichers.iter().filter(|e| e.active) {
            for t in st.trees.iter().filter(|t| t.active && t.shape == e.shape) {
                out.push((e.clone(), t.clone()));
            }
        }
        out
    }

    /// 이 구성 provider 의 1단 노드를 맡는 활성 보강자 (touch 대상)
    pub fn enrichers_for(&self, tree_plugin: &str, tree_provider: &str) -> Vec<EnricherDecl> {
        let st = self.read();
        let Some(tree) = st
            .trees
            .iter()
            .find(|t| t.active && t.plugin == tree_plugin && t.provider == tree_provider)
        else {
            return Vec::new();
        };
        st.enrichers
            .iter()
            .filter(|e| e.active && e.shape == tree.shape)
            .cloned()
            .collect()
    }

    /// 이 플러그인이 지금 디스패치 가능한 보강자인가 (`jobs` 가 대기 작업을 가져올 대상 판단)
    pub fn is_active_enricher(&self, plugin: &str, provider: &str) -> bool {
        self.read()
            .enrichers
            .iter()
            .any(|e| e.active && e.plugin == plugin && e.provider == provider)
    }

    /// 선언된 보강 provider 전부 (시험·진단용 조회 — Q6 충돌 판정은 런타임이 자기 레지스트리로 한다)
    pub fn enrichers(&self) -> Vec<EnricherDecl> {
        self.read().enrichers.clone()
    }

    // ---- 디스패처 깨우기 ----

    /// 최선 노력 — 대기 중인 디스패처를 깨운다
    pub fn wake(&self) {
        let mut f = self.wake.flag.lock().unwrap_or_else(|p| p.into_inner());
        *f = true;
        self.wake.cv.notify_all();
    }

    /// 깨움 신호나 `timeout` 까지 잔다. 깨움으로 끝났으면 `true`(신호는 소비된다)
    pub fn wait(&self, timeout: Duration) -> bool {
        let g = self.wake.flag.lock().unwrap_or_else(|p| p.into_inner());
        let (mut g, _) = self
            .wake
            .cv
            .wait_timeout_while(g, timeout, |woken| !*woken)
            .unwrap_or_else(|p| p.into_inner());
        std::mem::take(&mut *g)
    }

    // ---- 처리한 제목 ----

    /// 보강자가 이 노드를 이 제목으로 처리했다고 기록한다 (커밋 뒤에 부른다)
    pub fn note_processed(&self, node: NodeId, title: &str) {
        let mut m = self.processed();
        if m.len() >= MAX_PROCESSED && !m.contains_key(&node) {
            m.clear();
        }
        m.insert(node, title_hash(title));
    }

    /// 보강자가 마지막으로 처리한 제목이 `title` 인가
    pub fn processed_title_is(&self, node: &NodeId, title: &str) -> bool {
        self.processed().get(node) == Some(&title_hash(title))
    }

    /// 보강자의 기억을 모두 잊는다 (전체 재처리·시험)
    pub fn forget_processed(&self) {
        self.processed().clear();
    }
}

/// 메타 소유자(E) → 대상 구성 트리. 보강 provider 를 선언한 플러그인이면 shape 가 같은 구성 provider 전부(켜짐 여부와 무관 —
/// 연결 행은 꺼져도 남는다), 아니면 레거시 "자기 자신이 대상"이다
impl MetaTargets for EnrichTargets {
    fn targets_of(&self, meta_plugin_id: &str) -> Vec<TargetTree> {
        let st = self.read();
        let shapes: Vec<&'static str> = st
            .enrichers
            .iter()
            .filter(|e| e.plugin == meta_plugin_id)
            .map(|e| e.shape)
            .collect();
        if shapes.is_empty() {
            return vec![TargetTree::plugin(meta_plugin_id)];
        }
        let mut out: Vec<TargetTree> = Vec::new();
        for t in st.trees.iter().filter(|t| shapes.contains(&t.shape)) {
            let tree = TargetTree::provider(&t.plugin, &t.provider);
            if !out.contains(&tree) {
                out.push(tree);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 분류: Happy(활성 쌍) / Boundary(shape 불일치·꺼진 구성) / Concurrency(깨움·세대) / Business rule(제목 기억)

    fn e(plugin: &str, active: bool) -> EnricherDecl {
        EnricherDecl {
            plugin: plugin.into(),
            provider: "tmdb".into(),
            shape: "series",
            source: "tmdb",
            active,
        }
    }

    fn t(plugin: &str, active: bool) -> TreeDecl {
        TreeDecl {
            plugin: plugin.into(),
            provider: "series".into(),
            shape: "series",
            active,
        }
    }

    #[test]
    fn t_penrich_reg_01_pairs_need_active_enricher_and_active_tree() {
        let r = EnrichTargets::default();
        r.replace(
            vec![e("app.e", true), e("app.off", false)],
            vec![t("app.sm", true), t("app.dis", false)],
        );
        let pairs = r.active_pairs();
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].0.plugin, "app.e");
        assert_eq!(pairs[0].1.plugin, "app.sm");
        assert_eq!(r.enrichers_for("app.sm", "series").len(), 1);
        assert!(r.enrichers_for("app.dis", "series").is_empty());
        assert!(r.enrichers_for("app.unknown", "series").is_empty());
    }

    #[test]
    fn t_penrich_reg_02_replace_bumps_generation_only_on_change() {
        let r = EnrichTargets::default();
        let g0 = r.generation();
        r.replace(vec![e("app.e", true)], vec![t("app.sm", true)]);
        let g1 = r.generation();
        r.replace(vec![e("app.e", true)], vec![t("app.sm", true)]);
        assert_eq!(g1, g0 + 1);
        assert_eq!(r.generation(), g1, "identical content keeps the generation");
        r.replace(vec![e("app.e", false)], vec![t("app.sm", true)]);
        assert_eq!(r.generation(), g1 + 1);
    }

    #[test]
    fn t_penrich_reg_03_meta_targets_use_enricher_trees_or_fall_back_to_self() {
        let r = EnrichTargets::default();
        r.replace(
            vec![e("app.e", false)],
            vec![t("app.sm", true), t("app.dis", false)],
        );
        let own = r.targets_of("app.e");
        assert_eq!(
            own,
            vec![
                TargetTree::provider("app.sm", "series"),
                TargetTree::provider("app.dis", "series")
            ],
            "an enricher targets every tree of its shape, enabled or not"
        );
        assert_eq!(
            r.targets_of("app.legacy"),
            vec![TargetTree::plugin("app.legacy")],
            "a plugin without enrichment providers is its own target"
        );
    }

    #[test]
    fn t_penrich_reg_04_wake_is_consumed_once_and_wait_times_out_without_it() {
        let r = EnrichTargets::default();
        assert!(!r.wait(Duration::from_millis(5)));
        r.wake();
        assert!(r.wait(Duration::from_millis(5)));
        assert!(!r.wait(Duration::from_millis(5)), "the signal is consumed");
    }

    // 분류: Happy(바뀌면 알림) / Boundary(같은 내용·리스너 없음) / Business rule(리스너 교체)
    #[test]
    fn t_psplit_13a_change_listener_fires_on_a_real_change_only_and_absence_is_harmless() {
        // Arrange — 리스너 없이도 `replace`·`notify_changed` 는 안전하다
        let r = EnrichTargets::default();
        r.notify_changed();
        r.replace(vec![e("app.e", true)], vec![t("app.sm", true)]);
        let n = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let c = Arc::clone(&n);
        r.set_change_listener(Arc::new(move || {
            c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }));

        // Act / Assert — 같은 내용은 알리지 않고, 바뀌면 한 번, 직접 알림은 매번
        r.replace(vec![e("app.e", true)], vec![t("app.sm", true)]);
        assert_eq!(n.load(std::sync::atomic::Ordering::SeqCst), 0);
        r.replace(vec![e("app.e", false)], vec![t("app.sm", true)]);
        assert_eq!(n.load(std::sync::atomic::Ordering::SeqCst), 1);
        r.notify_changed();
        assert_eq!(n.load(std::sync::atomic::Ordering::SeqCst), 2);

        // Act / Assert — 리스너를 바꾸면 이전 것은 더 이상 불리지 않는다
        let other = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let o = Arc::clone(&other);
        r.set_change_listener(Arc::new(move || {
            o.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }));
        r.notify_changed();
        assert_eq!(
            (
                n.load(std::sync::atomic::Ordering::SeqCst),
                other.load(std::sync::atomic::Ordering::SeqCst)
            ),
            (2, 1)
        );
    }

    #[test]
    fn t_penrich_reg_05_processed_title_is_remembered_per_node() {
        let r = EnrichTargets::default();
        let n = NodeId {
            enricher: (1, 1),
            owner: (2, 2),
            key: "k".into(),
        };
        assert!(!r.processed_title_is(&n, "A"));
        r.note_processed(n.clone(), "A");
        assert!(r.processed_title_is(&n, "A"));
        assert!(!r.processed_title_is(&n, "B"));
        let other = NodeId {
            key: "k2".into(),
            ..n.clone()
        };
        assert!(!r.processed_title_is(&other, "A"));
        r.forget_processed();
        assert!(!r.processed_title_is(&n, "A"));
    }
}
