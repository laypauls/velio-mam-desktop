//! 플러그인 구성(structure provider) 데이터 (V35 `plugin_struct_*`) — 노드·소속·사용자 수정·key 재매핑·세대.
//!
//! 이 데이터는 검색 색인 대상이 아니다(V8(a)): `revision`·`search_outbox` 를 쓰지 않는다. 대신 구성 데이터를 쓰는 모든
//! 트랜잭션이 [`members::bump_generation`] 으로 구성별 세대를 올려 집계 캐시 지문(`mam_core::plugin_struct`)을 바꾼다.
//!
//! 모든 쓰기 함수는 호출자가 연 트랜잭션(`&Transaction`)에서 실행한다 — 커밋·롤백은 호출자 몫이다. 정수 키
//! (`plugin_ref`·`provider_ref`)는 이 DB 안에서만 의미가 있으므로 호출자가 레지스트리에서 얻어 넘긴다.
//!
//! - [`nodes`]: 노드 ensure(+재매핑 전파)·빈 노드 정리·구성당 노드 상한
//! - [`members`]: 소속 upsert·세대 증가
//! - [`edits`]: 사용자 수정(옮기기·되돌리기·제안 수락)·합치기·분리
//! - [`requeue`]: 형제 재처리용 SQL (피드 연결은 런타임 몫)

pub mod edits;
pub mod members;
pub mod nodes;
pub mod requeue;

/// 구성당 노드 수 상한 — 넘으면 새 노드를 만들지 않는다 (`QuotaExceeded`)
pub const MAX_NODES_PER_PROVIDER: i64 = 200_000;
/// 형제 재처리 작업의 `jobs.priority` — 피드·전체 실행(70)보다 뒤 (값이 클수록 뒤)
pub const SIBLING_PRIORITY: i64 = 80;
/// `key_path` 구분자 (U+001F) — manifest·출력 검증이 key 의 제어 문자를 금지하므로 안전하다
pub const KEY_SEP: char = '\u{1f}';
/// 노드 깊이 상한 (스키마 CHECK 와 같다)
pub const MAX_DEPTH: i64 = 4;

#[derive(Debug, thiserror::Error)]
pub enum StructError {
    #[error("sqlite error: {0}")]
    Db(#[from] rusqlite::Error),
    /// 구성당 노드 수가 [`MAX_NODES_PER_PROVIDER`] 에 닿았다
    #[error("struct node quota exceeded")]
    QuotaExceeded,
    /// 노드가 없거나 이 구성의 노드가 아니다 / 합친 기록이 없다
    #[error("struct node not found")]
    NotFound,
    /// 입력이 규칙을 어겼다 (같은 노드·깊이 다름·순환·잘못된 경로 등) — 고정 사유 문자열
    #[error("invalid struct input: {0}")]
    Invalid(&'static str),
}
