use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Utc};
use thiserror::Error;

use super::{
    MODULE_SCHEMA_VERSION, V2AccountCurrency, V2BillingMode, V2CostConfigurationModule,
    V2CredentialSelectionMode, V2DownstreamApiKeyModule, V2DownstreamApiKeyResource,
    V2DownstreamCredential, V2LogicalModelModule, V2LogicalModelResource, V2Manifest,
    V2ManifestModules, V2ModelKind, V2PatchRuleResource, V2PatchValue, V2PatchVariantResource,
    V2PhysicalModelModule, V2PhysicalModelResource, V2ProviderConnectivityModule,
    V2ProviderCredentialResource, V2ProviderResource, V2ReportedCostProfile, V2RequestPatchModule,
    V2RequestPatchOperation, V2RequestPatchPlacement, V2Secret, V2SourceBinding, V2SourceResource,
    V2SourceSelectionMode, V2UpstreamProfileType, V2ValidationError, V2VerifierDigest,
    V2WireFamily, ValidatedV2Manifest, validation::validate_patch_variant_shape,
};
use crate::portable_config::v1::{
    self, V1AccountCurrency, V1BillingMode, V1Manifest, V1ModelKind, V1PatchRuleResource,
    V1PatchVariantResource, V1ProviderApiKeyMode, V1ReportedCostProfile, V1RequestPatchOperation,
    V1RequestPatchPlacement, V1SecretCredential, V1SourceSelectionMode, V1UpstreamProfileType,
    V1ValidationError,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CurrentImportPlanSource {
    V1,
    V2,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CurrentImportPlanDisposition {
    V1CostConfigurationDiscarded {
        rate_cards: usize,
        model_bindings: usize,
        promotions: usize,
    },
    V1PatchVariantDiscarded {
        variant_ref: String,
    },
    V1EquivalentSourceCredentialPinRemoved {
        source_count: usize,
    },
    ExpiredApiKeyDiscarded {
        count: usize,
    },
    ExpiredPricingAdjustmentDiscarded {
        count: usize,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum CurrentImportPlanError {
    #[error("Portable V1 manifest is invalid")]
    InvalidV1(#[from] V1ValidationError),
    #[error("Portable V2 manifest is invalid")]
    InvalidV2(#[from] V2ValidationError),
    #[error("Portable V1 mapped Model contract is invalid: {0}")]
    InvalidMappedV1Model(&'static str),
    #[error("Portable V1 core relationship cannot be represented without changing semantics")]
    CoreRelationshipUnsupported,
    #[error("Portable import evaluation timestamp is invalid")]
    InvalidEvaluationTimestamp,
}

#[derive(Clone, PartialEq, Eq)]
pub struct CurrentImportPlan {
    source: CurrentImportPlanSource,
    manifest: V2Manifest,
    dispositions: Vec<CurrentImportPlanDisposition>,
}

impl CurrentImportPlan {
    pub fn from_v2(
        manifest: ValidatedV2Manifest,
        evaluated_at: i64,
    ) -> Result<Self, CurrentImportPlanError> {
        validate_evaluation_timestamp(evaluated_at)?;
        let mut manifest = manifest.into_manifest();
        let original_key_count = manifest.modules.downstream_api_key.api_keys.len();
        manifest.modules.downstream_api_key.api_keys.retain(|key| {
            key.expires_at
                .is_none_or(|expires_at| expires_at > evaluated_at)
        });
        let original_adjustment_count = manifest
            .modules
            .cost_configuration
            .pricing_adjustments
            .len();
        manifest
            .modules
            .cost_configuration
            .pricing_adjustments
            .retain(|adjustment| {
                adjustment.stopped_at.unwrap_or(adjustment.ends_at) > evaluated_at
            });
        let mut dispositions = Vec::new();
        let expired_keys = original_key_count - manifest.modules.downstream_api_key.api_keys.len();
        if expired_keys > 0 {
            dispositions.push(CurrentImportPlanDisposition::ExpiredApiKeyDiscarded {
                count: expired_keys,
            });
        }
        let expired_adjustments = original_adjustment_count
            - manifest
                .modules
                .cost_configuration
                .pricing_adjustments
                .len();
        if expired_adjustments > 0 {
            dispositions.push(
                CurrentImportPlanDisposition::ExpiredPricingAdjustmentDiscarded {
                    count: expired_adjustments,
                },
            );
        }
        Ok(Self {
            source: CurrentImportPlanSource::V2,
            manifest,
            dispositions,
        })
    }

    pub fn from_v1(
        manifest: V1Manifest,
        evaluated_at: i64,
    ) -> Result<Self, CurrentImportPlanError> {
        // The frozen validator is the only authority on whether the historical
        // resource is valid.  In particular, the retired cost module is not
        // passed through any current pricing parser or validator.
        v1::validate_manifest(&manifest)?;
        validate_evaluation_timestamp(evaluated_at)?;
        let equivalent_pins = validate_source_credential_equivalence(&manifest)?;

        let cost_disposition = CurrentImportPlanDisposition::V1CostConfigurationDiscarded {
            rate_cards: manifest.modules.cost_configuration.rate_cards.len(),
            model_bindings: manifest.modules.cost_configuration.model_bindings.len(),
            promotions: manifest.modules.cost_configuration.promotions.len(),
        };
        let exported_at = manifest.exported_at;
        let mut dispositions = vec![cost_disposition];
        if equivalent_pins > 0 {
            dispositions.push(
                CurrentImportPlanDisposition::V1EquivalentSourceCredentialPinRemoved {
                    source_count: equivalent_pins,
                },
            );
        }

        let mut patch_variants = Vec::new();
        for variant in manifest.modules.request_patch.variants {
            let variant_ref = variant.variant_ref.clone();
            match map_patch_variant(variant) {
                Ok(mapped) => patch_variants.push(mapped),
                Err(()) => dispositions
                    .push(CurrentImportPlanDisposition::V1PatchVariantDiscarded { variant_ref }),
            }
        }

        let providers = manifest
            .modules
            .provider_connectivity
            .providers
            .into_iter()
            .map(|provider| {
                let default_source_ref = provider
                    .sources
                    .iter()
                    .find(|source| source.is_default)
                    .map(|source| source.source_ref.clone());
                V2ProviderResource {
                    provider_ref: provider.provider_ref,
                    provider_key: provider.provider_key,
                    name: provider.name,
                    is_enabled: provider.is_enabled,
                    credential_selection_mode: match provider.provider_api_key_mode {
                        V1ProviderApiKeyMode::Queue => V2CredentialSelectionMode::Queue,
                        V1ProviderApiKeyMode::Random => V2CredentialSelectionMode::Random,
                    },
                    default_source_ref,
                    sources: provider
                        .sources
                        .into_iter()
                        .map(|source| {
                            let profile_type = map_profile_type(source.profile_type);
                            V2SourceResource {
                                source_ref: source.source_ref,
                                wire_family: wire_family(profile_type),
                                profile_type,
                                reported_cost_profile: match source.reported_cost_profile {
                                    V1ReportedCostProfile::None => V2ReportedCostProfile::None,
                                    V1ReportedCostProfile::OpenrouterUsageCostUsd => {
                                        V2ReportedCostProfile::OpenrouterUsageCostUsd
                                    }
                                },
                                base_url: source.base_url,
                                use_proxy: source.use_proxy,
                                chat_completions_enabled: source.chat_completions_enabled,
                                chat_completions_path_override: source
                                    .chat_completions_path_override,
                                embeddings_enabled: source.embeddings_enabled,
                                embeddings_path_override: source.embeddings_path_override,
                                rerank_enabled: source.rerank_enabled,
                                rerank_path_override: source.rerank_path_override,
                                is_enabled: source.is_enabled,
                            }
                        })
                        .collect(),
                    credentials: provider
                        .credentials
                        .into_iter()
                        .map(|credential| V2ProviderCredentialResource {
                            credential_ref: credential.credential_ref,
                            description: credential.description,
                            key_prefix: credential.key_prefix,
                            key_last4: credential.key_last4,
                            secret: V2Secret::new(credential.secret.into_inner()),
                            is_enabled: credential.is_enabled,
                        })
                        .collect(),
                }
            })
            .collect();

        let physical_models = manifest
            .modules
            .physical_model
            .physical_models
            .into_iter()
            .map(|model| V2PhysicalModelResource {
                model_ref: model.model_ref,
                provider_ref: model.provider_ref,
                public_name: model.model_name.clone(),
                upstream_model_name: model.real_model_name.unwrap_or(model.model_name),
                model_kind: map_model_kind(model.model_kind),
                source_selection_mode: match model.source_selection_mode {
                    V1SourceSelectionMode::InheritAll => V2SourceSelectionMode::InheritAll,
                    V1SourceSelectionMode::Explicit => V2SourceSelectionMode::Explicit,
                },
                billing_mode: match model.billing_mode {
                    V1BillingMode::Free => V2BillingMode::Free,
                    V1BillingMode::Metered => V2BillingMode::Metered,
                },
                current_rate_card_ref: None,
                is_enabled: model.is_enabled,
                direct_access_enabled: model.is_direct_access_enabled,
                source_bindings: model
                    .source_selections
                    .into_iter()
                    .map(|selection| V2SourceBinding {
                        source_ref: selection.source_ref,
                        is_default: selection.is_default,
                    })
                    .collect(),
            })
            .collect();

        let logical_models = manifest
            .modules
            .logical_model
            .logical_models
            .into_iter()
            .map(|model| V2LogicalModelResource {
                logical_model_ref: model.logical_model_ref,
                public_name: model.name,
                description: model.description,
                model_kind: map_model_kind(model.model_kind),
                target_model_ref: model.target_model_ref,
                is_enabled: model.is_enabled,
            })
            .collect();

        let original_key_count = manifest.modules.downstream_api_key.api_keys.len();
        let api_keys = manifest
            .modules
            .downstream_api_key
            .api_keys
            .into_iter()
            .filter(|key| {
                key.expires_at
                    .is_none_or(|expires_at| expires_at > evaluated_at)
            })
            .map(map_api_key)
            .collect::<Result<Vec<_>, _>>()?;
        let expired_keys = original_key_count - api_keys.len();
        if expired_keys > 0 {
            dispositions.push(CurrentImportPlanDisposition::ExpiredApiKeyDiscarded {
                count: expired_keys,
            });
        }

        let mapped = V2Manifest::new(
            manifest.manifest_id,
            exported_at,
            V2ManifestModules {
                provider_connectivity: V2ProviderConnectivityModule {
                    schema_version: MODULE_SCHEMA_VERSION,
                    providers,
                },
                physical_model: V2PhysicalModelModule {
                    schema_version: MODULE_SCHEMA_VERSION,
                    physical_models,
                },
                logical_model: V2LogicalModelModule {
                    schema_version: MODULE_SCHEMA_VERSION,
                    logical_models,
                },
                request_patch: V2RequestPatchModule {
                    schema_version: MODULE_SCHEMA_VERSION,
                    variants: patch_variants,
                },
                cost_configuration: V2CostConfigurationModule {
                    schema_version: MODULE_SCHEMA_VERSION,
                    rate_cards: Vec::new(),
                    pricing_adjustments: Vec::new(),
                },
                downstream_api_key: V2DownstreamApiKeyModule {
                    schema_version: MODULE_SCHEMA_VERSION,
                    api_keys,
                },
            },
        );
        let manifest = match ValidatedV2Manifest::try_new(mapped.clone()) {
            Ok(validated) => validated.into_manifest(),
            Err(V2ValidationError::InvalidModel) => {
                return Err(CurrentImportPlanError::InvalidMappedV1Model(
                    diagnose_mapped_model_contract(&mapped),
                ));
            }
            Err(error) => return Err(CurrentImportPlanError::InvalidV2(error)),
        };
        dispositions.shrink_to_fit();
        Ok(Self {
            source: CurrentImportPlanSource::V1,
            manifest,
            dispositions,
        })
    }

    pub const fn source(&self) -> CurrentImportPlanSource {
        self.source
    }

    pub fn manifest(&self) -> &V2Manifest {
        &self.manifest
    }

    pub fn dispositions(&self) -> &[CurrentImportPlanDisposition] {
        &self.dispositions
    }

    pub fn into_parts(
        self,
    ) -> (
        CurrentImportPlanSource,
        V2Manifest,
        Vec<CurrentImportPlanDisposition>,
    ) {
        (self.source, self.manifest, self.dispositions)
    }
}

fn validate_evaluation_timestamp(value: i64) -> Result<(), CurrentImportPlanError> {
    if value < 0 || DateTime::<Utc>::from_timestamp_millis(value).is_none() {
        Err(CurrentImportPlanError::InvalidEvaluationTimestamp)
    } else {
        Ok(())
    }
}

fn diagnose_mapped_model_contract(manifest: &V2Manifest) -> &'static str {
    let providers = manifest
        .modules
        .provider_connectivity
        .providers
        .iter()
        .map(|provider| provider.provider_ref.as_str())
        .collect::<BTreeSet<_>>();
    let mut physical_refs = BTreeMap::new();
    let mut physical_names = BTreeSet::new();
    for model in &manifest.modules.physical_model.physical_models {
        if !valid_text(&model.public_name, 255) {
            return "physical_public_name";
        }
        if !valid_text(&model.upstream_model_name, 1_024) {
            return "upstream_model_name";
        }
        if physical_refs
            .insert(model.model_ref.as_str(), model)
            .is_some()
        {
            return "duplicate_physical_reference";
        }
        if !physical_names.insert((model.provider_ref.as_str(), model.public_name.as_str())) {
            return "duplicate_physical_public_name";
        }
        if !providers.contains(model.provider_ref.as_str()) {
            return "physical_provider_reference";
        }
        let defaults = model
            .source_bindings
            .iter()
            .filter(|binding| binding.is_default)
            .count();
        if defaults > 1 {
            return "multiple_default_source_bindings";
        }
        if model.source_selection_mode == V2SourceSelectionMode::InheritAll
            && !model.source_bindings.is_empty()
        {
            return "inherit_all_with_source_bindings";
        }
        if model.source_selection_mode == V2SourceSelectionMode::Explicit
            && model.source_bindings.is_empty()
        {
            return "explicit_without_source_binding";
        }
    }

    let mut logical_refs = BTreeSet::new();
    let mut logical_names = BTreeSet::new();
    for logical in &manifest.modules.logical_model.logical_models {
        if !valid_text(&logical.public_name, 255) {
            return "logical_public_name";
        }
        if logical
            .description
            .as_deref()
            .is_some_and(|description| !valid_text(description, 500))
        {
            return "logical_description";
        }
        let Some(target) = physical_refs.get(logical.target_model_ref.as_str()) else {
            return "logical_target_reference";
        };
        if !logical_refs.insert(logical.logical_model_ref.as_str()) {
            return "duplicate_logical_reference";
        }
        if !logical_names.insert(logical.public_name.as_str()) {
            return "duplicate_logical_public_name";
        }
        if logical.model_kind != target.model_kind {
            return "logical_target_kind";
        }
    }

    let mut registry = BTreeSet::new();
    for name in logical_names {
        if crate::logical_model::validate_logical_public_name(name).is_err() {
            return "public_name_registry_syntax";
        }
        if !registry.insert(name) {
            return "duplicate_logical_public_name";
        }
    }
    "derived_public_name_registry"
}

fn valid_text(value: &str, max_chars: usize) -> bool {
    !value.trim().is_empty()
        && value.trim() == value
        && value.chars().count() <= max_chars
        && !value.chars().any(char::is_control)
}

fn validate_source_credential_equivalence(
    manifest: &V1Manifest,
) -> Result<usize, CurrentImportPlanError> {
    let mut equivalent_pins = 0;
    for provider in &manifest.modules.provider_connectivity.providers {
        let enabled = provider
            .credentials
            .iter()
            .filter(|credential| credential.is_enabled)
            .collect::<Vec<_>>();
        for source in &provider.sources {
            let Some(credential_ref) = &source.credential_ref else {
                continue;
            };
            if enabled.len() != 1 || enabled[0].credential_ref != *credential_ref {
                return Err(CurrentImportPlanError::CoreRelationshipUnsupported);
            }
            equivalent_pins += 1;
        }
    }
    Ok(equivalent_pins)
}

fn map_patch_variant(variant: V1PatchVariantResource) -> Result<V2PatchVariantResource, ()> {
    let mapped = V2PatchVariantResource {
        variant_ref: variant.variant_ref,
        source_ref: variant.source_ref,
        model_ref: variant.model_ref,
        suffix: variant.suffix,
        is_enabled: variant.is_enabled,
        expose_in_models: variant.expose_in_models,
        rules: variant
            .rules
            .into_iter()
            .map(map_patch_rule)
            .collect::<Result<Vec<_>, _>>()?,
    };
    validate_patch_variant_shape(&mapped).map_err(|_| ())?;
    Ok(mapped)
}

fn map_patch_rule(rule: V1PatchRuleResource) -> Result<V2PatchRuleResource, ()> {
    let value_json = match rule.value_json {
        None => None,
        Some(None) => Some(None),
        Some(Some(value)) => Some(Some(V2PatchValue::try_from_value(value).map_err(|_| ())?)),
    };
    Ok(V2PatchRuleResource {
        placement: match rule.placement {
            V1RequestPatchPlacement::Header => V2RequestPatchPlacement::Header,
            V1RequestPatchPlacement::Query => V2RequestPatchPlacement::Query,
            V1RequestPatchPlacement::Body => V2RequestPatchPlacement::Body,
        },
        target: rule.target,
        operation: match rule.operation {
            V1RequestPatchOperation::Set => V2RequestPatchOperation::Set,
            V1RequestPatchOperation::Remove => V2RequestPatchOperation::Remove,
        },
        value_json,
        description: rule.description,
    })
}

fn map_api_key(
    key: v1::V1DownstreamApiKeyResource,
) -> Result<V2DownstreamApiKeyResource, CurrentImportPlanError> {
    let credential = match key.credential {
        V1SecretCredential::PlaintextSecret { secret } => V2DownstreamCredential::PlaintextSecret {
            secret: V2Secret::new(secret.into_inner()),
        },
        V1SecretCredential::Sha256VerifierV1 {
            digest_hex,
            key_prefix,
            key_last4,
        } => V2DownstreamCredential::Sha256VerifierV1 {
            digest_hex: V2VerifierDigest::try_new(digest_hex.into_inner())
                .map_err(|_| CurrentImportPlanError::CoreRelationshipUnsupported)?,
            key_prefix,
            key_last4,
        },
    };
    Ok(V2DownstreamApiKeyResource {
        api_key_ref: key
            .api_key_ref
            .replacen("downstream_api_key:", "api_key:", 1),
        name: key.name,
        description: key.description,
        expires_at: key.expires_at,
        account_currency: match key.account_currency {
            V1AccountCurrency::Cny => V2AccountCurrency::Cny,
            V1AccountCurrency::Usd => V2AccountCurrency::Usd,
        },
        credential,
    })
}

const fn map_model_kind(kind: V1ModelKind) -> V2ModelKind {
    match kind {
        V1ModelKind::Chat => V2ModelKind::Chat,
        V1ModelKind::Embedding => V2ModelKind::Embedding,
        V1ModelKind::Rerank => V2ModelKind::Rerank,
    }
}

const fn map_profile_type(profile: V1UpstreamProfileType) -> V2UpstreamProfileType {
    match profile {
        V1UpstreamProfileType::Openai => V2UpstreamProfileType::Openai,
        V1UpstreamProfileType::OpenaiCompatible => V2UpstreamProfileType::OpenaiCompatible,
        V1UpstreamProfileType::Gemini => V2UpstreamProfileType::Gemini,
        V1UpstreamProfileType::Vertex => V2UpstreamProfileType::Vertex,
        V1UpstreamProfileType::Anthropic => V2UpstreamProfileType::Anthropic,
        V1UpstreamProfileType::Responses => V2UpstreamProfileType::Responses,
        V1UpstreamProfileType::GeminiOpenai => V2UpstreamProfileType::GeminiOpenai,
    }
}

const fn wire_family(profile: V2UpstreamProfileType) -> V2WireFamily {
    match profile {
        V2UpstreamProfileType::Openai
        | V2UpstreamProfileType::OpenaiCompatible
        | V2UpstreamProfileType::GeminiOpenai => V2WireFamily::Openai,
        V2UpstreamProfileType::Responses => V2WireFamily::Responses,
        V2UpstreamProfileType::Anthropic => V2WireFamily::Anthropic,
        V2UpstreamProfileType::Gemini | V2UpstreamProfileType::Vertex => V2WireFamily::Gemini,
    }
}
