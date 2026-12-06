use std::fmt;
use std::str::FromStr;

use serde::{Serialize, Serializer};

use crate::error::ManifestError;

/// 알려진 권한 8종. 그 외 문자열은 `UnknownPermission`.
/// 새 권한은 **끝에만** 추가한다 — 게이트웨이 권한 비트가 `ALL` 의 인덱스다(`grants.rs` `bit`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Permission {
    AssetReadMetadata,
    AssetReadDerived,
    KvRead,
    KvWrite,
    TagWrite,
    ExportWrite,
    AssetReadLocation,
    /// TMDB 메타 조회(`meta.search`·`meta.details`)와 구성 결과 `ref` — 선언하려면 비밀 `tmdbApiKey` 도 선언해야 한다
    MetaTmdb,
}

impl Permission {
    pub const ALL: [Permission; 8] = [
        Permission::AssetReadMetadata,
        Permission::AssetReadDerived,
        Permission::KvRead,
        Permission::KvWrite,
        Permission::TagWrite,
        Permission::ExportWrite,
        Permission::AssetReadLocation,
        Permission::MetaTmdb,
    ];

    /// 사용자의 권한 Dialog 가 아니라 별도 동의(`tmdb_set_consent`)로만 허용되는 권한 — 켜기·업그레이드 판정에서 빠지고,
    /// 허용 요청에 들어 있어도 조용히 걸러진다 (번들·사용자 설치본 공통)
    pub const CONSENT_GRANTED: [Permission; 1] = [Permission::MetaTmdb];

    pub fn is_consent_granted(self) -> bool {
        Self::CONSENT_GRANTED.contains(&self)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Permission::AssetReadMetadata => "asset.read.metadata",
            Permission::AssetReadDerived => "asset.read.derived",
            Permission::KvRead => "kv.read",
            Permission::KvWrite => "kv.write",
            Permission::TagWrite => "tag.write",
            Permission::ExportWrite => "export.write",
            Permission::AssetReadLocation => "asset.read.location",
            Permission::MetaTmdb => "meta.tmdb",
        }
    }
}

impl FromStr for Permission {
    type Err = ManifestError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Permission::ALL
            .into_iter()
            .find(|p| p.as_str() == s)
            .ok_or_else(|| ManifestError::UnknownPermission {
                value: s.to_owned(),
            })
    }
}

impl fmt::Display for Permission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for Permission {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}
