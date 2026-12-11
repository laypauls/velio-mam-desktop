//! `contributes.providers.enrichment[]` 검증·구축.
//!
//! 권한(`source` 의 권한이 `permissions` 에 있는가)·비밀(`secrets`)은 모든 필드가 모인 뒤 `manifest.rs` 가 확인한다.

use std::collections::HashSet;

use crate::contrib_types::EnrichmentProvider;
use crate::contributions::build_common;
use crate::error::{ManifestError, required};
use crate::limits::MAX_ENRICHMENT_PROVIDERS;
use crate::raw::RawEnrichmentProvider;
use crate::shapes::{shape_def, source_def};

pub(crate) fn build_enrichment(
    list: Vec<RawEnrichmentProvider>,
    seen: &mut HashSet<String>,
) -> Result<Vec<EnrichmentProvider>, ManifestError> {
    if list.len() > MAX_ENRICHMENT_PROVIDERS {
        return Err(ManifestError::TooMany {
            path: "contributes.providers.enrichment".to_owned(),
            max: MAX_ENRICHMENT_PROVIDERS,
        });
    }
    let mut pairs = HashSet::new();
    let mut out = Vec::with_capacity(list.len());
    for (i, p) in list.into_iter().enumerate() {
        let base = format!("contributes.providers.enrichment[{i}]");
        // 보강은 노드 단위라 assetKinds 가 없다
        let (id, title, _) = build_common(p.id, p.title, None, &base, seen)?;

        let shape_path = format!("{base}.targetShape");
        let target = required(p.target_shape, &shape_path)?;
        let Some(shape) = shape_def(&target) else {
            return Err(ManifestError::InvalidShape {
                path: shape_path,
                value: target,
            });
        };

        let source_path = format!("{base}.source");
        let source = required(p.source, &source_path)?;
        let def = source_def(&source)
            .filter(|d| d.shapes.contains(&shape.name))
            .ok_or_else(|| ManifestError::InvalidSource {
                path: source_path.clone(),
                value: source.clone(),
            })?;

        if !pairs.insert((shape.name, def.name)) {
            return Err(ManifestError::DuplicateId {
                path: source_path,
                id: format!("{}:{}", shape.name, def.name),
            });
        }
        out.push(EnrichmentProvider {
            id,
            title,
            target_shape: shape.name,
            source: def.name,
        });
    }
    Ok(out)
}
