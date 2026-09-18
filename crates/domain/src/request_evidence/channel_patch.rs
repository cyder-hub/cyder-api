//! Body-free four-layer Patch identity for the selected channel request contract.

use serde::Serialize;
use thiserror::Error;

use crate::{
    channel::{ApiRequestContractId, FrozenChannelApiIdentity},
    request_patch::{
        RequestPatchApplicability, RequestPatchEvaluation, RequestPatchExplainStatus,
        RequestPatchLayerState, RequestPatchVariantOrigin, validate_request_patch_suffix,
    },
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FrozenRequestPatchVariantSnapshot {
    variant_id: i64,
    version_id: i64,
    enabled: bool,
    applicability: RequestPatchApplicability,
    status: RequestPatchExplainStatus,
}

/// Fixed slots, rather than an unbounded list, preserve the actual layer order.
/// Disabled and masked identities are retained; rules and body values are not.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FrozenRequestPatchSnapshot {
    provider_id: i64,
    model_id: i64,
    request_contract: ApiRequestContractId,
    suffix: Option<String>,
    provider_base: Option<FrozenRequestPatchVariantSnapshot>,
    model_base: Option<FrozenRequestPatchVariantSnapshot>,
    provider_suffix: Option<FrozenRequestPatchVariantSnapshot>,
    model_suffix: Option<FrozenRequestPatchVariantSnapshot>,
    executable: bool,
    has_conflicts: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum FrozenRequestPatchError {
    #[error("utility request contracts cannot carry Patch snapshots")]
    UnsupportedRequestContract,
    #[error("Patch evaluation does not belong to the frozen target and request contract")]
    IncompatibleScope,
    #[error("Patch evaluation has missing, extra, or reordered layers")]
    InvalidLayers,
    #[error("Patch layer root and version identity are missing, invalid, or duplicated")]
    InvalidVariantIdentity,
    #[error("Patch suffix is not canonical")]
    InvalidSuffix,
    #[error("Patch evaluation claims execution despite conflicts or inapplicability")]
    InvalidExecutionState,
}

impl FrozenRequestPatchVariantSnapshot {
    pub const fn variant_id(&self) -> i64 {
        self.variant_id
    }
    pub const fn version_id(&self) -> i64 {
        self.version_id
    }
    pub const fn enabled(&self) -> bool {
        self.enabled
    }
    pub const fn applicability(&self) -> RequestPatchApplicability {
        self.applicability
    }
    pub fn status(&self) -> &RequestPatchExplainStatus {
        &self.status
    }
}

impl FrozenRequestPatchSnapshot {
    /// Also captures rejected evaluations for pre-dispatch failure evidence.
    /// A current dispatched-record constructor must separately require executable.
    pub fn capture(
        identity: FrozenChannelApiIdentity,
        evaluation: &RequestPatchEvaluation,
    ) -> Result<Self, FrozenRequestPatchError> {
        if !identity.request_contract().accepts_patch() {
            return Err(FrozenRequestPatchError::UnsupportedRequestContract);
        }
        if evaluation.provider_id != identity.provider_id()
            || evaluation.model_id != Some(identity.model_id())
            || evaluation.request_contract != identity.request_contract()
            || evaluation.applicability == RequestPatchApplicability::UnsupportedRequestContract
        {
            return Err(FrozenRequestPatchError::IncompatibleScope);
        }
        if evaluation.executable
            && (evaluation.has_conflicts
                || evaluation.applicability != RequestPatchApplicability::Applicable)
        {
            return Err(FrozenRequestPatchError::InvalidExecutionState);
        }
        if let Some(suffix) = &evaluation.suffix {
            validate_request_patch_suffix(suffix)
                .map_err(|_| FrozenRequestPatchError::InvalidSuffix)?;
        }
        let expected = [
            RequestPatchVariantOrigin::ProviderBase,
            RequestPatchVariantOrigin::ModelBase,
            RequestPatchVariantOrigin::ProviderSuffix,
            RequestPatchVariantOrigin::ModelSuffix,
        ];
        let expected = if evaluation.suffix.is_some() {
            &expected[..]
        } else {
            &expected[..2]
        };
        if evaluation.layers.len() != expected.len()
            || evaluation
                .layers
                .iter()
                .zip(expected)
                .any(|(layer, origin)| &layer.origin != origin)
        {
            return Err(FrozenRequestPatchError::InvalidLayers);
        }
        let mut ids = std::collections::BTreeSet::new();
        let mut freeze = |layer: &RequestPatchLayerState| match (layer.variant_id, layer.version_id)
        {
            (None, None) if !layer.enabled && layer.rule_count == 0 && !layer.expose_in_models => {
                Ok(None)
            }
            (Some(variant_id), Some(version_id))
                if variant_id > 0 && version_id > 0 && ids.insert(variant_id) =>
            {
                Ok(Some(FrozenRequestPatchVariantSnapshot {
                    variant_id,
                    version_id,
                    enabled: layer.enabled,
                    applicability: layer.applicability,
                    status: layer.status.clone(),
                }))
            }
            _ => Err(FrozenRequestPatchError::InvalidVariantIdentity),
        };
        let provider_base = freeze(&evaluation.layers[0])?;
        let model_base = freeze(&evaluation.layers[1])?;
        let provider_suffix = match evaluation.layers.get(2) {
            Some(layer) => freeze(layer)?,
            None => None,
        };
        let model_suffix = match evaluation.layers.get(3) {
            Some(layer) => freeze(layer)?,
            None => None,
        };
        if evaluation.suffix.is_none() && (provider_suffix.is_some() || model_suffix.is_some()) {
            return Err(FrozenRequestPatchError::IncompatibleScope);
        }
        Ok(Self {
            provider_id: identity.provider_id(),
            model_id: identity.model_id(),
            request_contract: identity.request_contract(),
            suffix: evaluation.suffix.clone(),
            provider_base,
            model_base,
            provider_suffix,
            model_suffix,
            executable: evaluation.executable,
            has_conflicts: evaluation.has_conflicts,
        })
    }

    pub const fn provider_id(&self) -> i64 {
        self.provider_id
    }
    pub const fn model_id(&self) -> i64 {
        self.model_id
    }
    pub const fn request_contract(&self) -> ApiRequestContractId {
        self.request_contract
    }
    pub fn suffix(&self) -> Option<&str> {
        self.suffix.as_deref()
    }
    pub fn provider_base(&self) -> Option<&FrozenRequestPatchVariantSnapshot> {
        self.provider_base.as_ref()
    }
    pub fn model_base(&self) -> Option<&FrozenRequestPatchVariantSnapshot> {
        self.model_base.as_ref()
    }
    pub fn provider_suffix(&self) -> Option<&FrozenRequestPatchVariantSnapshot> {
        self.provider_suffix.as_ref()
    }
    pub fn model_suffix(&self) -> Option<&FrozenRequestPatchVariantSnapshot> {
        self.model_suffix.as_ref()
    }
    pub const fn executable(&self) -> bool {
        self.executable
    }
    pub const fn has_conflicts(&self) -> bool {
        self.has_conflicts
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        channel::{
            CHANNEL_RULES_VERSION, ChannelApiId, ChannelApiIdentity, ChannelType,
            FrozenChannelApiIdentityInput,
        },
        enums::{RequestPatchOperation, RequestPatchPlacement},
        request_patch::{
            CatalogRequestPatchRule, CatalogRequestPatchVariant,
            evaluate_request_patch_variants_for_channel,
        },
    };

    fn identity() -> FrozenChannelApiIdentity {
        FrozenChannelApiIdentity::try_from(FrozenChannelApiIdentityInput {
            provider_id: 1,
            provider_version_id: 11,
            model_id: 2,
            model_version_id: 22,
            api: ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::Responses,
            },
            request_contract: ApiRequestContractId::Responses,
            rules_version: CHANNEL_RULES_VERSION,
        })
        .unwrap()
    }

    fn variants() -> Vec<CatalogRequestPatchVariant> {
        [
            (10, None, None),
            (20, Some(2), None),
            (30, None, Some("precise")),
            (40, Some(2), Some("precise")),
        ]
        .into_iter()
        .map(|(id, model_id, suffix)| CatalogRequestPatchVariant {
            id,
            version_id: id + 1,
            provider_id: 1,
            request_contract: ApiRequestContractId::Responses,
            model_id,
            suffix: suffix.map(str::to_owned),
            enabled: true,
            expose_in_models: true,
            rules: vec![CatalogRequestPatchRule {
                variant_id: id,
                version_id: id + 1,
                ordinal: 0,
                placement: RequestPatchPlacement::Body,
                target: match id {
                    10 => "/temperature",
                    20 => "/top_p",
                    30 => "/max_output_tokens",
                    _ => "/store",
                }
                .into(),
                operation: RequestPatchOperation::Set,
                value_json: Some(
                    match id {
                        10 => "0.5",
                        20 => "0.8",
                        30 => "5",
                        _ => "false",
                    }
                    .into(),
                ),
                description: None,
                created_at: 1,
                updated_at: 1,
            }],
        })
        .collect()
    }

    fn evaluate(variants: &[CatalogRequestPatchVariant]) -> RequestPatchEvaluation {
        evaluate_request_patch_variants_for_channel(
            variants,
            1,
            ChannelType::Openai,
            ApiRequestContractId::Responses,
            Some(2),
            Some("precise"),
        )
    }

    #[test]
    fn all_four_layers_have_exact_frozen_versions_and_no_rule_values() {
        let evaluation = evaluate(&variants());
        let frozen = FrozenRequestPatchSnapshot::capture(identity(), &evaluation).unwrap();
        for (layer, id) in [
            (frozen.provider_base(), 10),
            (frozen.model_base(), 20),
            (frozen.provider_suffix(), 30),
            (frozen.model_suffix(), 40),
        ] {
            let layer = layer.unwrap();
            assert_eq!(layer.variant_id(), id);
            assert_eq!(layer.version_id(), id + 1);
            assert!(layer.enabled());
            assert_eq!(layer.applicability(), RequestPatchApplicability::Applicable);
        }
        assert_eq!(frozen.provider_id(), 1);
        assert_eq!(frozen.model_id(), 2);
        assert_eq!(frozen.request_contract(), ApiRequestContractId::Responses);
        assert_eq!(frozen.suffix(), Some("precise"));
        assert!(!frozen.has_conflicts());
        let json = serde_json::to_string(&frozen).unwrap();
        assert_eq!(
            json,
            concat!(
                r#"{"provider_id":1,"model_id":2,"request_contract":"RESPONSES","suffix":"precise","provider_base":{"variant_id":10,"version_id":11,"enabled":true,"applicability":"APPLICABLE","status":"Effective"},"#,
                r#""model_base":{"variant_id":20,"version_id":21,"enabled":true,"applicability":"APPLICABLE","status":"Effective"},"#,
                r#""provider_suffix":{"variant_id":30,"version_id":31,"enabled":true,"applicability":"APPLICABLE","status":"Effective"},"#,
                r#""model_suffix":{"variant_id":40,"version_id":41,"enabled":true,"applicability":"APPLICABLE","status":"Effective"},"executable":true,"has_conflicts":false}"#,
            )
        );
        for forbidden in ["value_json", "description", "rules", "source_id", "secret"] {
            assert!(!json.contains(forbidden));
        }
        assert!(json.find("provider_base").unwrap() < json.find("model_base").unwrap());
        assert!(json.find("model_base").unwrap() < json.find("provider_suffix").unwrap());
        assert!(json.find("provider_suffix").unwrap() < json.find("model_suffix").unwrap());
    }

    #[test]
    fn model_tombstone_and_masked_provider_identity_are_not_dropped() {
        let mut variants = variants();
        variants[3].enabled = false;
        let evaluation = evaluate(&variants);
        let frozen = FrozenRequestPatchSnapshot::capture(identity(), &evaluation).unwrap();
        assert!(!frozen.model_suffix().unwrap().enabled());
        assert_eq!(frozen.provider_suffix().unwrap().variant_id(), 30);
        assert_eq!(
            frozen.provider_suffix().unwrap().status(),
            &RequestPatchExplainStatus::Masked
        );
        assert_eq!(frozen.model_suffix().unwrap().version_id(), 41);
        variants[3].enabled = true;
        variants[3].version_id = 42;
        assert!(!frozen.model_suffix().unwrap().enabled());
        assert_eq!(frozen.model_suffix().unwrap().version_id(), 41);
    }

    #[test]
    fn other_provider_model_or_contract_cannot_supply_frozen_layers() {
        let baseline = evaluate(&variants());
        for index in 0..3 {
            let mut invalid = baseline.clone();
            match index {
                0 => invalid.provider_id = 3,
                1 => invalid.model_id = Some(3),
                _ => invalid.request_contract = ApiRequestContractId::ChatCompletions,
            }
            assert_eq!(
                FrozenRequestPatchSnapshot::capture(identity(), &invalid),
                Err(FrozenRequestPatchError::IncompatibleScope)
            );
        }
    }

    #[test]
    fn missing_reordered_and_duplicate_layer_identity_fail_closed() {
        let baseline = evaluate(&variants());
        let mut invalid = baseline.clone();
        invalid.layers.pop();
        assert_eq!(
            FrozenRequestPatchSnapshot::capture(identity(), &invalid),
            Err(FrozenRequestPatchError::InvalidLayers)
        );
        let mut invalid = baseline.clone();
        invalid.layers.swap(0, 1);
        assert_eq!(
            FrozenRequestPatchSnapshot::capture(identity(), &invalid),
            Err(FrozenRequestPatchError::InvalidLayers)
        );
        for pair in [
            (Some(0), Some(11)),
            (Some(-1), Some(11)),
            (Some(10), Some(0)),
            (Some(10), None),
            (None, Some(11)),
        ] {
            let mut invalid = baseline.clone();
            invalid.layers[0].variant_id = pair.0;
            invalid.layers[0].version_id = pair.1;
            assert_eq!(
                FrozenRequestPatchSnapshot::capture(identity(), &invalid),
                Err(FrozenRequestPatchError::InvalidVariantIdentity)
            );
        }
        let mut invalid = baseline;
        invalid.layers[1].variant_id = invalid.layers[0].variant_id;
        assert_eq!(
            FrozenRequestPatchSnapshot::capture(identity(), &invalid),
            Err(FrozenRequestPatchError::InvalidVariantIdentity)
        );
    }

    #[test]
    fn absent_layers_are_null_not_invented_versions_and_suffixes_stay_canonical() {
        let evaluation = evaluate_request_patch_variants_for_channel(
            &[],
            1,
            ChannelType::Openai,
            ApiRequestContractId::Responses,
            Some(2),
            None,
        );
        let frozen = FrozenRequestPatchSnapshot::capture(identity(), &evaluation).unwrap();
        assert!(frozen.provider_base().is_none());
        assert!(frozen.model_base().is_none());
        assert!(frozen.provider_suffix().is_none());
        assert!(frozen.model_suffix().is_none());
        assert!(frozen.executable());
        let mut invalid = evaluation.clone();
        invalid.layers[0].enabled = true;
        assert_eq!(
            FrozenRequestPatchSnapshot::capture(identity(), &invalid),
            Err(FrozenRequestPatchError::InvalidVariantIdentity)
        );
        let mut invalid = evaluation;
        invalid.suffix = Some("Precise".into());
        assert_eq!(
            FrozenRequestPatchSnapshot::capture(identity(), &invalid),
            Err(FrozenRequestPatchError::InvalidSuffix)
        );
    }

    #[test]
    fn rejected_channel_evaluation_retains_identity_without_enabling_it() {
        let mut variants = variants();
        variants[0].rules[0].value_json = Some("3".into());
        let evaluation = evaluate(&variants);
        let frozen = FrozenRequestPatchSnapshot::capture(identity(), &evaluation).unwrap();
        assert!(!frozen.executable());
        assert_eq!(
            frozen.provider_base().unwrap().applicability(),
            RequestPatchApplicability::InvalidRules
        );
        assert!(frozen.provider_base().unwrap().enabled());
        assert_eq!(frozen.provider_base().unwrap().version_id(), 11);
        assert!(
            !serde_json::to_string(&frozen)
                .unwrap()
                .contains("temperature")
        );
    }

    #[test]
    fn unsupported_contract_cannot_be_claimed_as_a_selected_api_snapshot() {
        let evaluation = evaluate_request_patch_variants_for_channel(
            &variants(),
            1,
            ChannelType::Anthropic,
            ApiRequestContractId::Responses,
            Some(2),
            Some("precise"),
        );
        assert_eq!(
            FrozenRequestPatchSnapshot::capture(identity(), &evaluation),
            Err(FrozenRequestPatchError::IncompatibleScope)
        );
        let utility = FrozenChannelApiIdentity::try_from(FrozenChannelApiIdentityInput {
            provider_id: 1,
            provider_version_id: 11,
            model_id: 2,
            model_version_id: 22,
            api: ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::Embeddings,
            },
            request_contract: ApiRequestContractId::OpenaiEmbeddings,
            rules_version: CHANNEL_RULES_VERSION,
        })
        .unwrap();
        assert_eq!(
            FrozenRequestPatchSnapshot::capture(utility, &evaluation),
            Err(FrozenRequestPatchError::UnsupportedRequestContract)
        );
    }

    #[test]
    fn conflicting_or_inapplicable_evaluation_cannot_claim_executable() {
        let baseline = evaluate(&variants());
        let mut invalid = baseline.clone();
        invalid.has_conflicts = true;
        invalid.executable = true;
        assert_eq!(
            FrozenRequestPatchSnapshot::capture(identity(), &invalid),
            Err(FrozenRequestPatchError::InvalidExecutionState)
        );
        let mut invalid = baseline;
        invalid.applicability = RequestPatchApplicability::InvalidRules;
        invalid.executable = true;
        assert_eq!(
            FrozenRequestPatchSnapshot::capture(identity(), &invalid),
            Err(FrozenRequestPatchError::InvalidExecutionState)
        );
    }
}
