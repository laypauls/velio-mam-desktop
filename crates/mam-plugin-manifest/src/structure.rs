//! `contributes.providers.structure[]` 검증·구축.

use std::collections::HashSet;

use crate::contrib_types::StructureProvider;
use crate::contributions::build_common;
use crate::error::{ManifestError, required};
use crate::raw::RawStructureProvider;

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

        out.push(StructureProvider {
            id,
            title,
            asset_kinds,
            max_depth,
            min_members,
            min_confidence,
            uses_siblings: p.uses_siblings.unwrap_or(false),
        });
    }
    Ok(out)
}
