//! `contributes.providers.structure[]` 검증·구축.

use std::collections::HashSet;

use crate::contrib_types::StructureProvider;
use crate::contributions::build_common;
use crate::error::{ManifestError, required};
use crate::ids::ProviderId;
use crate::limits::MAX_EXCLUDE_CLASSIFIED_BY;
use crate::raw::RawStructureProvider;
use crate::shapes::shape_def;

const DEFAULT_MIN_MEMBERS: u32 = 1;
const MAX_MIN_MEMBERS: u32 = 1000;
const DEFAULT_MIN_CONFIDENCE: f64 = 0.6;

fn out_of_range(path: String, min: f64, max: f64) -> ManifestError {
    ManifestError::OutOfRange { path, min, max }
}

pub(crate) fn build_structure(
    list: Vec<RawStructureProvider>,
    seen: &mut HashSet<String>,
) -> Result<Vec<StructureProvider>, ManifestError> {
    let mut out = Vec::with_capacity(list.len());
    for (i, p) in list.into_iter().enumerate() {
        let base = format!("contributes.providers.structure[{i}]");
        let (id, title, asset_kinds) = build_common(p.id, p.title, p.asset_kinds, &base, seen)?;

        let depth_path = format!("{base}.maxDepth");
        let depth = required(p.max_depth, &depth_path)?;
        let max_depth = u8::try_from(depth)
            .ok()
            .filter(|d| (1..=4).contains(d))
            .ok_or_else(|| out_of_range(depth_path, 1.0, 4.0))?;

        let min_members = p.min_members.unwrap_or(DEFAULT_MIN_MEMBERS);
        if !(1..=MAX_MIN_MEMBERS).contains(&min_members) {
            return Err(out_of_range(
                format!("{base}.minMembers"),
                1.0,
                f64::from(MAX_MIN_MEMBERS),
            ));
        }

        let min_confidence = p.min_confidence.unwrap_or(DEFAULT_MIN_CONFIDENCE);
        if !min_confidence.is_finite() || !(0.0..=1.0).contains(&min_confidence) {
            return Err(out_of_range(format!("{base}.minConfidence"), 0.0, 1.0));
        }

        let shape = parse_shape(p.shape, max_depth, &base)?;

        let refs = parse_exclude_refs(p.exclude_classified_by, &base)?;

        out.push(StructureProvider {
            id,
            title,
            asset_kinds,
            max_depth,
            min_members,
            min_confidence,
            uses_siblings: p.uses_siblings.unwrap_or(false),
            exclude_classified_by: refs,
            shape,
        });
    }
    check_exclude_targets(&out)?;
    Ok(out)
}

/// `shape`: 생략 가능, 값은 `SHAPES` 안, `maxDepth` 는 그 형태의 상한 이하.
fn parse_shape(
    raw: Option<String>,
    max_depth: u8,
    base: &str,
) -> Result<Option<&'static str>, ManifestError> {
    let Some(value) = raw else {
        return Ok(None);
    };
    let Some(def) = shape_def(&value) else {
        return Err(ManifestError::InvalidShape {
            path: format!("{base}.shape"),
            value,
        });
    };
    if max_depth > def.max_depth {
        return Err(ManifestError::ShapeConstraint {
            path: format!("{base}.maxDepth"),
        });
    }
    Ok(Some(def.name))
}

/// 1단계: 개수·문법 (대상 존재 여부는 모든 구성 provider 가 만들어진 뒤 2단계에서 본다).
fn parse_exclude_refs(
    raw: Option<Vec<String>>,
    base: &str,
) -> Result<Vec<ProviderId>, ManifestError> {
    let raw = raw.unwrap_or_default();
    if raw.len() > MAX_EXCLUDE_CLASSIFIED_BY {
        return Err(ManifestError::TooMany {
            path: format!("{base}.excludeClassifiedBy"),
            max: MAX_EXCLUDE_CLASSIFIED_BY,
        });
    }
    raw.iter()
        .enumerate()
        .map(|(j, v)| ProviderId::parse(v, &format!("{base}.excludeClassifiedBy[{j}]")))
        .collect()
}

/// 2단계: 자기 참조 금지·같은 manifest 의 structure provider 만·중복 금지 (서로 참조는 허용).
fn check_exclude_targets(list: &[StructureProvider]) -> Result<(), ManifestError> {
    let ids: HashSet<&ProviderId> = list.iter().map(|p| &p.id).collect();
    for (i, p) in list.iter().enumerate() {
        let mut dup = HashSet::new();
        for (j, r) in p.exclude_classified_by.iter().enumerate() {
            let path = format!("contributes.providers.structure[{i}].excludeClassifiedBy[{j}]");
            if *r == p.id {
                return Err(ManifestError::SelfProviderRef { path });
            }
            if !ids.contains(r) {
                return Err(ManifestError::UnknownProviderRef {
                    path,
                    provider: r.as_str().to_owned(),
                });
            }
            if !dup.insert(r) {
                return Err(ManifestError::DuplicateId {
                    path,
                    id: r.as_str().to_owned(),
                });
            }
        }
    }
    Ok(())
}
