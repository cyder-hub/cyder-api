//! Stateless, secret-free Portable Config Preview projection.

use std::{collections::BTreeMap, sync::Arc};

use chrono::Utc;
use cyder_database::{
    portable_config::{
        ConfigurationEligibilitySnapshot, PortableConfigRepository, PortableConfigRepositoryError,
    },
    runtime::DatabaseRuntime,
};
use cyder_domain::{
    api_key::hash_api_key,
    portable_config::{
        ConfigurationTargetEligibility, ImportKeyPlan, PreviewResponse, PreviewState,
        SafeDownstreamApiKeyPreview, SafeLogicalModelPreview, SafeModelRateCardBindingPreview,
        SafePatchVariantPreview, SafePhysicalModelPreview, SafePreviewDetails,
        SafePricingAdjustmentPreview, SafeProviderCredentialPreview, SafeProviderPreview,
        SafeRateCardPreview, SafeRateVersionPreview, SafeSourcePreview, V2DownstreamCredential,
        V2Manifest, V2SecretCredentialKind,
    },
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use thiserror::Error;

use super::{
    PortableConfigCrypto, PortableConfigDeepParseError, PortableConfigPlan, PortableConfigPlanner,
};
use crate::service::admin::provider::secret_mask_parts;

pub(crate) const PREVIEW_CONTRACT_VERSION: u16 = 2;

#[derive(Clone)]
pub struct PortableConfigPreviewService {
    database: Arc<DatabaseRuntime>,
    crypto: Arc<PortableConfigCrypto>,
}

impl PortableConfigPreviewService {
    pub(crate) fn new(database: Arc<DatabaseRuntime>, crypto: Arc<PortableConfigCrypto>) -> Self {
        Self { database, crypto }
    }

    pub async fn preview(
        &self,
        passphrase: &str,
        package: &[u8],
    ) -> Result<PreviewResponse, PortableConfigPreviewError> {
        self.preview_at(passphrase, package, Utc::now().timestamp_millis().max(0))
            .await
    }

    pub async fn preview_at(
        &self,
        passphrase: &str,
        package: &[u8],
        preview_now: i64,
    ) -> Result<PreviewResponse, PortableConfigPreviewError> {
        if preview_now < 0 {
            return Err(PortableConfigPreviewError::InvalidPreviewTime);
        }
        let plan = PortableConfigPlanner::decrypt_and_plan_at(
            &self.crypto,
            passphrase,
            package,
            preview_now,
        )
        .await
        .map_err(PortableConfigPreviewError::DeepParse)?;
        let eligibility = PortableConfigRepository::configuration_eligibility(&self.database)
            .await
            .map_err(PortableConfigPreviewError::Repository)?;
        if !eligibility.is_clean() {
            return Err(PortableConfigPreviewError::TargetNotEmpty(
                PortableConfigTargetNonEmptySummary::from_eligibility(&eligibility),
            ));
        }

        let (key_plan, stable_key_plan) = classify_keys(&plan, &eligibility);
        let plan_fingerprint = plan_fingerprint(&plan, &eligibility, stable_key_plan)?;
        Ok(PreviewResponse {
            preview_contract_version: PREVIEW_CONTRACT_VERSION,
            state: PreviewState::ReadyToApply,
            manifest_id: plan.manifest().manifest_id.clone(),
            package_digest: plan.package_digest().to_string(),
            plan_fingerprint,
            configuration_target_eligibility: ConfigurationTargetEligibility::Clean,
            modules: plan.safe_projection().modules.clone(),
            details: safe_preview_details(plan.manifest(), preview_now),
            key_plan,
            dispositions: plan.safe_projection().dispositions.clone(),
            reset_warnings: plan.safe_projection().reset_warnings.clone(),
        })
    }
}

fn safe_preview_details(manifest: &V2Manifest, preview_now: i64) -> SafePreviewDetails {
    let mut provider_keys = BTreeMap::new();
    let mut source_profiles = BTreeMap::new();
    let mut source_providers = BTreeMap::new();
    let mut source_dependencies = BTreeMap::<String, (u64, u64)>::new();
    let mut model_names = BTreeMap::new();
    let mut rate_card_names = BTreeMap::new();

    for provider in &manifest.modules.provider_connectivity.providers {
        provider_keys.insert(provider.provider_ref.clone(), provider.provider_key.clone());
        for source in &provider.sources {
            source_profiles.insert(source.source_ref.clone(), enum_name(&source.profile_type));
            source_providers.insert(source.source_ref.clone(), provider.provider_ref.clone());
        }
    }
    for model in &manifest.modules.physical_model.physical_models {
        model_names.insert(model.model_ref.clone(), model.public_name.clone());
        if enum_name(&model.source_selection_mode) == "INHERIT_ALL" {
            for (source_ref, provider_ref) in &source_providers {
                if provider_ref == &model.provider_ref {
                    source_dependencies.entry(source_ref.clone()).or_default().0 += 1;
                }
            }
        } else {
            for binding in &model.source_bindings {
                source_dependencies
                    .entry(binding.source_ref.clone())
                    .or_default()
                    .0 += 1;
            }
        }
    }
    for variant in &manifest.modules.request_patch.variants {
        source_dependencies
            .entry(variant.source_ref.clone())
            .or_default()
            .1 += 1;
    }
    for card in &manifest.modules.cost_configuration.rate_cards {
        rate_card_names.insert(card.rate_card_ref.clone(), card.name.clone());
    }

    let providers = manifest
        .modules
        .provider_connectivity
        .providers
        .iter()
        .map(|provider| SafeProviderPreview {
            provider_key: provider.provider_key.clone(),
            name: provider.name.clone(),
            is_enabled: provider.is_enabled,
            credential_selection_mode: enum_name(&provider.credential_selection_mode),
            sources: provider
                .sources
                .iter()
                .map(|source| {
                    let dependency = source_dependencies
                        .get(&source.source_ref)
                        .copied()
                        .unwrap_or_default();
                    SafeSourcePreview {
                        profile_type: enum_name(&source.profile_type),
                        reported_cost_profile: enum_name(&source.reported_cost_profile),
                        is_enabled: source.is_enabled,
                        is_default: provider.default_source_ref.as_ref()
                            == Some(&source.source_ref),
                        chat_completions_enabled: source.chat_completions_enabled,
                        embeddings_enabled: source.embeddings_enabled,
                        rerank_enabled: source.rerank_enabled,
                        physical_model_dependencies: dependency.0,
                        patch_variant_dependencies: dependency.1,
                    }
                })
                .collect(),
            credentials: provider
                .credentials
                .iter()
                .map(|credential| SafeProviderCredentialPreview {
                    description: credential.description.clone(),
                    is_enabled: credential.is_enabled,
                    key_prefix: credential.key_prefix.clone(),
                    key_last4: credential.key_last4.clone(),
                })
                .collect(),
        })
        .collect();

    let physical_models = manifest
        .modules
        .physical_model
        .physical_models
        .iter()
        .map(|model| SafePhysicalModelPreview {
            public_name: model.public_name.clone(),
            upstream_model_name: model.upstream_model_name.clone(),
            provider_key: provider_keys
                .get(&model.provider_ref)
                .cloned()
                .unwrap_or_default(),
            model_kind: enum_name(&model.model_kind),
            source_selection_mode: enum_name(&model.source_selection_mode),
            billing_mode: enum_name(&model.billing_mode),
            is_enabled: model.is_enabled,
            direct_access_enabled: model.direct_access_enabled,
            source_binding_count: model.source_bindings.len() as u64,
            default_source_binding_count: model
                .source_bindings
                .iter()
                .filter(|binding| binding.is_default)
                .count() as u64,
        })
        .collect();

    let logical_models = manifest
        .modules
        .logical_model
        .logical_models
        .iter()
        .map(|model| SafeLogicalModelPreview {
            public_name: model.public_name.clone(),
            description: model.description.clone(),
            model_kind: enum_name(&model.model_kind),
            target_model_public_name: model_names
                .get(&model.target_model_ref)
                .cloned()
                .unwrap_or_default(),
            is_enabled: model.is_enabled,
        })
        .collect();

    let patch_variants = manifest
        .modules
        .request_patch
        .variants
        .iter()
        .map(|variant| SafePatchVariantPreview {
            source_profile_type: source_profiles
                .get(&variant.source_ref)
                .cloned()
                .unwrap_or_default(),
            model_public_name: variant
                .model_ref
                .as_ref()
                .and_then(|reference| model_names.get(reference))
                .cloned(),
            suffix: variant.suffix.clone(),
            is_enabled: variant.is_enabled,
            expose_in_models: variant.expose_in_models,
            rule_count: variant.rules.len() as u64,
        })
        .collect();

    let rate_cards = manifest
        .modules
        .cost_configuration
        .rate_cards
        .iter()
        .map(|card| SafeRateCardPreview {
            name: card.name.clone(),
            name_key: card.name_key.clone(),
            description: card.description.clone(),
            model_kind: enum_name(&card.model_kind),
            currency_code: enum_name(&card.currency_code),
            archived: card.archived,
            versions: card
                .versions
                .iter()
                .enumerate()
                .map(|(index, version)| {
                    let (bands, items, windows) = pricing_counts(&version.pricing);
                    SafeRateVersionPreview {
                        version_no: (index + 1) as i64,
                        effective_from: version.effective_from,
                        price_band_count: bands,
                        price_item_count: items,
                        time_window_count: windows,
                    }
                })
                .collect(),
        })
        .collect();

    let model_rate_card_bindings = manifest
        .modules
        .physical_model
        .physical_models
        .iter()
        .filter_map(|model| {
            let card_ref = model.current_rate_card_ref.as_ref()?;
            Some(SafeModelRateCardBindingPreview {
                model_public_name: model.public_name.clone(),
                rate_card_name: rate_card_names.get(card_ref).cloned().unwrap_or_default(),
            })
        })
        .collect();

    let pricing_adjustments = manifest
        .modules
        .cost_configuration
        .pricing_adjustments
        .iter()
        .map(|adjustment| {
            let effective_end = adjustment.stopped_at.unwrap_or(adjustment.ends_at);
            let status = if effective_end <= preview_now {
                "ENDED"
            } else if adjustment.starts_at > preview_now {
                "FUTURE"
            } else if adjustment.stopped_at.is_some() {
                "STOPPED"
            } else {
                "ACTIVE"
            };
            SafePricingAdjustmentPreview {
                name: adjustment.name.clone(),
                status: status.to_string(),
                target: model_names
                    .get(&adjustment.model_ref)
                    .cloned()
                    .unwrap_or_default(),
                starts_at: adjustment.starts_at,
                ends_at: adjustment.ends_at,
                factor_ppm: adjustment.factor_ppm,
            }
        })
        .collect();

    let downstream_api_keys = manifest
        .modules
        .downstream_api_key
        .api_keys
        .iter()
        .map(|key| {
            let (kind, mask, capability) = match &key.credential {
                V2DownstreamCredential::PlaintextSecret { secret } => {
                    let (prefix, last4) = secret_mask_parts(secret.as_str());
                    (
                        "PLAINTEXT_SECRET",
                        format!("{prefix}…{last4}"),
                        "REVEALABLE",
                    )
                }
                V2DownstreamCredential::Sha256VerifierV1 {
                    key_prefix,
                    key_last4,
                    ..
                } => (
                    "SHA256_VERIFIER_V1",
                    format!("{key_prefix}…{key_last4}"),
                    "AUTHENTICATION_ONLY",
                ),
            };
            SafeDownstreamApiKeyPreview {
                name: key.name.clone(),
                description: key.description.clone(),
                expires_at: key.expires_at,
                account_currency: enum_name(&key.account_currency),
                credential_kind: kind.to_string(),
                credential_mask: mask,
                credential_capability: capability.to_string(),
            }
        })
        .collect();

    SafePreviewDetails {
        providers,
        physical_models,
        logical_models,
        patch_variants,
        rate_cards,
        model_rate_card_bindings,
        pricing_adjustments,
        downstream_api_keys,
    }
}

fn pricing_counts(pricing: &cyder_domain::portable_config::V2PricingPayload) -> (u64, u64, u64) {
    let mut bands = 0;
    let mut items = 0;
    for profile in pricing.standard.iter().chain(
        pricing
            .scheduled
            .iter()
            .flat_map(|scheduled| [&scheduled.default_profile, &scheduled.alternate_profile]),
    ) {
        bands += 1 + profile.tiers.len() as u64;
        items += profile.base.items.len() as u64;
        items += profile
            .tiers
            .iter()
            .map(|band| band.items.len() as u64)
            .sum::<u64>();
    }
    let windows = pricing
        .scheduled
        .as_ref()
        .map_or(0, |scheduled| scheduled.windows.len() as u64);
    (bands, items, windows)
}

fn enum_name(value: &impl Serialize) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_default()
}

#[derive(Debug, Error)]
pub enum PortableConfigPreviewError {
    #[error(transparent)]
    DeepParse(#[from] PortableConfigDeepParseError),
    #[error("portable config target contains configuration rows")]
    TargetNotEmpty(PortableConfigTargetNonEmptySummary),
    #[error(transparent)]
    Repository(#[from] PortableConfigRepositoryError),
    #[error("portable config preview time is invalid")]
    InvalidPreviewTime,
    #[error("portable config plan fingerprint could not be serialized")]
    FingerprintSerialization,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PortableConfigTargetNonEmptySummary {
    pub provider_connectivity: u64,
    pub physical_model: u64,
    pub logical_model: u64,
    pub request_patch: u64,
    pub cost_configuration: u64,
}

impl PortableConfigTargetNonEmptySummary {
    fn from_eligibility(snapshot: &ConfigurationEligibilitySnapshot) -> Self {
        let mut summary = Self::default();
        for table in &snapshot.tables {
            match table.table.as_str() {
                "provider"
                | "provider_version"
                | "upstream_source"
                | "upstream_source_version"
                | "provider_credential" => {
                    summary.provider_connectivity += table.count;
                }
                "model" | "model_version" | "model_version_source_binding" => {
                    summary.physical_model += table.count;
                }
                "logical_model" | "logical_model_version" => {
                    summary.logical_model += table.count;
                }
                "request_patch_variant" | "request_patch_variant_version" => {
                    summary.request_patch += table.count;
                }
                "rate_card" | "rate_card_version" | "pricing_adjustment" => {
                    summary.cost_configuration += table.count;
                }
                _ => {}
            }
        }
        summary
    }

    pub fn total(&self) -> u64 {
        self.provider_connectivity
            + self.physical_model
            + self.logical_model
            + self.request_patch
            + self.cost_configuration
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StableKeyPlan {
    total: u64,
    existing: u64,
    plaintext_credentials: u64,
    verifier_only_credentials: u64,
}

pub(crate) fn classify_keys(
    plan: &PortableConfigPlan,
    eligibility: &ConfigurationEligibilitySnapshot,
) -> (ImportKeyPlan, StableKeyPlan) {
    let mut key_plan = plan.safe_projection().key_plan.clone();
    let mut stable = StableKeyPlan::default();
    for key in &plan.manifest().modules.downstream_api_key.api_keys {
        let digest = credential_digest(&key.credential);
        if eligibility.key_verifiers.contains(&digest) {
            key_plan.will_import = key_plan.will_import.saturating_sub(1);
            key_plan.skipped_existing += 1;
            match key.credential.kind() {
                V2SecretCredentialKind::PlaintextSecret => {
                    key_plan.plaintext_credentials =
                        key_plan.plaintext_credentials.saturating_sub(1);
                }
                V2SecretCredentialKind::Sha256VerifierV1 => {
                    key_plan.verifier_only_credentials =
                        key_plan.verifier_only_credentials.saturating_sub(1);
                }
            }
        }
    }
    for key in &plan.stable_manifest().modules.downstream_api_key.api_keys {
        stable.total += 1;
        let digest = credential_digest(&key.credential);
        if eligibility.key_verifiers.contains(&digest) {
            stable.existing += 1;
        }
        match key.credential.kind() {
            V2SecretCredentialKind::PlaintextSecret => stable.plaintext_credentials += 1,
            V2SecretCredentialKind::Sha256VerifierV1 => stable.verifier_only_credentials += 1,
        }
    }
    (key_plan, stable)
}

fn credential_digest(credential: &V2DownstreamCredential) -> String {
    match credential {
        V2DownstreamCredential::PlaintextSecret { secret } => hash_api_key(secret.as_str()),
        V2DownstreamCredential::Sha256VerifierV1 { digest_hex, .. } => {
            digest_hex.as_str().to_string()
        }
    }
}

#[derive(Serialize)]
#[serde(deny_unknown_fields)]
struct FingerprintInput<'a> {
    preview_contract_version: u16,
    manifest_id: &'a str,
    package_digest: &'a str,
    modules: &'a cyder_domain::portable_config::SafeModuleSummary,
    dispositions: &'a [cyder_domain::portable_config::CompatibilityDisposition],
    reset_warnings: &'a [String],
    key_plan: StableKeyPlan,
    target_key_verifiers: Vec<&'a str>,
}

pub(crate) fn plan_fingerprint(
    plan: &PortableConfigPlan,
    eligibility: &ConfigurationEligibilitySnapshot,
    stable_key_plan: StableKeyPlan,
) -> Result<String, PortableConfigPreviewError> {
    let mut target_key_verifiers = eligibility
        .key_verifiers
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>();
    target_key_verifiers.sort_unstable();
    let input = FingerprintInput {
        preview_contract_version: PREVIEW_CONTRACT_VERSION,
        manifest_id: &plan.manifest().manifest_id,
        package_digest: plan.package_digest(),
        modules: &plan.stable_safe_projection().modules,
        dispositions: &plan.stable_safe_projection().dispositions,
        reset_warnings: &plan.stable_safe_projection().reset_warnings,
        key_plan: stable_key_plan,
        target_key_verifiers,
    };
    let bytes = serde_json::to_vec(&input)
        .map_err(|_| PortableConfigPreviewError::FingerprintSerialization)?;
    Ok(Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}
