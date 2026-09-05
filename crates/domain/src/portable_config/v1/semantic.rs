use super::V1Manifest;

/// Frozen semantic view kept separate from current persistence/domain models.
/// At V1 it is a transparent ownership boundary: the compatibility translator
/// consumes this type and creates current-version apply inputs explicitly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct V1SemanticManifest {
    manifest: V1Manifest,
}

impl V1SemanticManifest {
    pub fn new(manifest: V1Manifest) -> Self {
        Self {
            manifest: canonicalize_manifest(manifest),
        }
    }

    pub fn as_manifest(&self) -> &V1Manifest {
        &self.manifest
    }

    pub fn into_manifest(self) -> V1Manifest {
        self.manifest
    }
}

impl From<V1Manifest> for V1SemanticManifest {
    fn from(value: V1Manifest) -> Self {
        Self::new(value)
    }
}

/// Canonicalize collections whose order is not part of the V1 meaning.
///
/// The wire Manifest retains the frozen writer order and is never mutated by
/// this function.  The semantic boundary instead uses explicit package
/// references (and the already-defined business keys for nested collections)
/// so a database snapshot or an equivalent hand-authored package cannot alter
/// the plan merely by permuting an order-insensitive array.
fn canonicalize_manifest(mut manifest: V1Manifest) -> V1Manifest {
    let modules = &mut manifest.modules;

    modules
        .provider_connectivity
        .providers
        .sort_unstable_by(|left, right| left.provider_ref.cmp(&right.provider_ref));
    for provider in &mut modules.provider_connectivity.providers {
        provider
            .sources
            .sort_unstable_by(|left, right| left.source_ref.cmp(&right.source_ref));
        provider
            .credentials
            .sort_unstable_by(|left, right| left.credential_ref.cmp(&right.credential_ref));
    }

    modules
        .physical_model
        .physical_models
        .sort_unstable_by(|left, right| left.model_ref.cmp(&right.model_ref));
    for model in &mut modules.physical_model.physical_models {
        model
            .source_selections
            .sort_unstable_by(|left, right| left.source_ref.cmp(&right.source_ref));
    }

    modules
        .logical_model
        .logical_models
        .sort_unstable_by(|left, right| left.logical_model_ref.cmp(&right.logical_model_ref));

    modules
        .request_patch
        .variants
        .sort_unstable_by(|left, right| left.variant_ref.cmp(&right.variant_ref));
    for variant in &mut modules.request_patch.variants {
        variant.rules.sort_unstable_by(|left, right| {
            patch_placement_rank(left.placement)
                .cmp(&patch_placement_rank(right.placement))
                .then_with(|| left.target.cmp(&right.target))
                .then_with(|| {
                    patch_operation_rank(left.operation).cmp(&patch_operation_rank(right.operation))
                })
                .then_with(|| left.rule_ref.cmp(&right.rule_ref))
        });
    }

    modules
        .cost_configuration
        .rate_cards
        .sort_unstable_by(|left, right| left.rate_card_ref.cmp(&right.rate_card_ref));
    for card in &mut modules.cost_configuration.rate_cards {
        card.versions
            .sort_unstable_by(|left, right| left.version_ref.cmp(&right.version_ref));
        for version in &mut card.versions {
            if let Some(base) = &mut version.base {
                base.items
                    .sort_unstable_by(|left, right| left.meter.cmp(&right.meter));
            }
            for tier in &mut version.tiers {
                tier.items
                    .sort_unstable_by(|left, right| left.meter.cmp(&right.meter));
            }
            version.time_windows.sort_unstable_by(|left, right| {
                (
                    left.weekday,
                    left.start_minute,
                    left.end_minute,
                    left.multiplier_ppm,
                )
                    .cmp(&(
                        right.weekday,
                        right.start_minute,
                        right.end_minute,
                        right.multiplier_ppm,
                    ))
            });
        }
    }
    modules
        .cost_configuration
        .model_bindings
        .sort_unstable_by(|left, right| {
            (left.model_ref.as_str(), left.rate_card_ref.as_str())
                .cmp(&(right.model_ref.as_str(), right.rate_card_ref.as_str()))
        });
    modules
        .cost_configuration
        .promotions
        .sort_unstable_by(|left, right| left.promotion_ref.cmp(&right.promotion_ref));

    modules
        .downstream_api_key
        .api_keys
        .sort_unstable_by(|left, right| left.api_key_ref.cmp(&right.api_key_ref));

    manifest
}

const fn patch_placement_rank(placement: super::V1RequestPatchPlacement) -> u8 {
    match placement {
        super::V1RequestPatchPlacement::Header => 0,
        super::V1RequestPatchPlacement::Query => 1,
        super::V1RequestPatchPlacement::Body => 2,
    }
}

const fn patch_operation_rank(operation: super::V1RequestPatchOperation) -> u8 {
    match operation {
        super::V1RequestPatchOperation::Set => 0,
        super::V1RequestPatchOperation::Remove => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::portable_config::v1::canonical_json_bytes;

    fn fixture() -> V1Manifest {
        serde_json::from_str(include_str!("fixtures/r9_4_v1_manifest.json"))
            .expect("frozen V1 fixture should parse")
    }

    #[test]
    fn semantic_plan_is_independent_of_order_insensitive_resource_arrays() {
        let first = V1SemanticManifest::new(fixture());
        let mut reordered_manifest = fixture();
        reordered_manifest
            .modules
            .downstream_api_key
            .api_keys
            .reverse();
        let second = V1SemanticManifest::new(reordered_manifest);

        assert_eq!(first, second);
        assert_eq!(
            canonical_json_bytes(first.as_manifest()).unwrap(),
            canonical_json_bytes(second.as_manifest()).unwrap()
        );
    }
}
