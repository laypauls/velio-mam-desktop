//! 호스트가 정의하는 닫힌 집합 — 구성 `shape` 와 보강 `source`.
//!
//! 매니페스트 검증(이 crate)과 게이트웨이·런타임이 같은 정의를 공유한다. 새 값은 호스트 릴리스에서만 추가한다.

use crate::TMDB_API_KEY_SECRET;
use crate::permission::Permission;

/// 구성(structure) 결과의 형태 — 형태별로 허용되는 `attrs` 와 경로 깊이가 정해진다.
#[derive(Debug, PartialEq, Eq)]
pub struct ShapeDef {
    pub name: &'static str,
    /// 이 형태를 선언한 구성 provider 의 `maxDepth` 상한
    pub max_depth: u8,
    /// `(경로 깊이(1 기반), attrs 키)` — 해당 깊이의 노드가 가질 수 있는 attrs
    pub node_attrs: &'static [(u8, &'static str)],
    /// 자산(멤버)이 가질 수 있는 attrs 키
    pub member_attrs: &'static [&'static str],
}

/// 보강(enrichment) 원천 — 권한·비밀·대상 형태·연결 종류.
#[derive(Debug, PartialEq, Eq)]
pub struct SourceDef {
    pub name: &'static str,
    /// 이 원천을 쓰는 보강 provider 가 매니페스트에 선언해야 하는 권한
    pub permission: Permission,
    /// `permission` 이 함께 요구하는 비밀 키 이름(`secrets`)
    pub secret: &'static str,
    /// 이 원천이 보강할 수 있는 형태(`SHAPES` 의 이름)
    pub shapes: &'static [&'static str],
    pub link_types: &'static [&'static str],
}

pub const SHAPES: &[ShapeDef] = &[ShapeDef {
    name: "series",
    max_depth: 2,
    node_attrs: &[(2, "season")],
    member_attrs: &["season", "episode"],
}];

pub const SOURCES: &[SourceDef] = &[SourceDef {
    name: "tmdb",
    permission: Permission::MetaTmdb,
    secret: TMDB_API_KEY_SECRET,
    shapes: &["series"],
    link_types: &["tv", "movie"],
}];

/// 이름으로 형태 정의를 찾는다(정확 일치).
pub fn shape_def(name: &str) -> Option<&'static ShapeDef> {
    SHAPES.iter().find(|s| s.name == name)
}

/// 이름으로 원천 정의를 찾는다(정확 일치).
pub fn source_def(name: &str) -> Option<&'static SourceDef> {
    SOURCES.iter().find(|s| s.name == name)
}

/// 권한이 요구하는 비밀 키 — `SOURCES` 표에서 찾는다(해당 권한을 쓰는 원천이 없으면 `None`).
pub(crate) fn required_secret(permission: Permission) -> Option<&'static str> {
    SOURCES
        .iter()
        .find(|s| s.permission == permission)
        .map(|s| s.secret)
}
