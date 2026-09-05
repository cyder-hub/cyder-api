//! Stateless Portable Config Preview planning.
//!
//! Preview decrypts and validates the submitted package, reads target
//! eligibility and the undeleted API-key verifier inventory, and returns a
//! deterministic safe projection.  No server-side preview state is created.

use std::{collections::BTreeMap, sync::Arc};

use chrono::Utc;
use cyder_database::{
    portable_config::{
        ConfigurationEligibilitySnapshot, PortableConfigRepository, PortableConfigRepositoryError,
    },
    runtime::DatabaseRuntime,
};
use cyder_domain::portable_config::{
    ConfigurationTargetEligibility, ImportKeyPlan, PreviewResponse, PreviewState,
    SafeDownstreamApiKeyPreview, SafeLogicalModelPreview, SafeModelRateCardBindingPreview,
    SafePatchVariantPreview, SafePhysicalModelPreview, SafePreviewDetails, SafePromotionPreview,
    SafeProviderCredentialPreview, SafeProviderPreview, SafeRateCardPreview,
    SafeRateVersionPreview, SafeSourcePreview, V1Manifest, V1SecretCredential,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use thiserror::Error;

use super::{
    PortableConfigCrypto, PortableConfigDeepParseError, PortableConfigPlan, PortableConfigPlanner,
};
use crate::service::admin::provider::secret_mask_parts;
use cyder_domain::api_key::hash_api_key;

pub(crate) const PREVIEW_CONTRACT_VERSION: u16 = 1;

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
        let plan = PortableConfigPlanner::decrypt_and_plan(&self.crypto, passphrase, package)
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

        let (key_plan, stable_key_plan) = classify_keys(&plan, &eligibility, preview_now);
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

/// Build the detailed Manager projection without carrying any package
/// references or sensitive values across the service boundary. Display names
/// and counts are safe; source URLs, patch targets/values, verifier digests,
/// Secrets, and database identities are intentionally not represented.
fn safe_preview_details(manifest: &V1Manifest, preview_now: i64) -> SafePreviewDetails {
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
        model_names.insert(model.model_ref.clone(), model.model_name.clone());
        if matches!(
            model.source_selection_mode,
            cyder_domain::portable_config::v1::V1SourceSelectionMode::InheritAll
        ) {
            for (source_ref, provider_ref) in &source_providers {
                if provider_ref == &model.provider_ref {
                    source_dependencies.entry(source_ref.clone()).or_default().0 += 1;
                }
            }
        } else {
            for selection in &model.source_selections {
                source_dependencies
                    .entry(selection.source_ref.clone())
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
            provider_api_key_mode: enum_name(&provider.provider_api_key_mode),
            sources: provider
                .sources
                .iter()
                .map(|source| {
                    let (physical_model_dependencies, patch_variant_dependencies) =
                        source_dependencies
                            .get(&source.source_ref)
                            .copied()
                            .unwrap_or_default();
                    SafeSourcePreview {
                        profile_type: enum_name(&source.profile_type),
                        reported_cost_profile: enum_name(&source.reported_cost_profile),
                        is_enabled: source.is_enabled,
                        is_default: source.is_default,
                        chat_completions_enabled: source.chat_completions_enabled,
                        embeddings_enabled: source.embeddings_enabled,
                        rerank_enabled: source.rerank_enabled,
                        physical_model_dependencies,
                        patch_variant_dependencies,
                        credential_binding: if source.credential_ref.is_some() {
                            "PROVIDER_POOL_MAPPED_SOURCE_REFERENCE".to_string()
                        } else {
                            "PROVIDER_POOL".to_string()
                        },
                    }
                })
                .collect(),
            credentials: provider
                .credentials
                .iter()
                .map(|credential| {
                    let (key_prefix, key_last4) = secret_mask_parts(credential.secret.as_str());
                    SafeProviderCredentialPreview {
                        description: credential.description.clone(),
                        is_enabled: credential.is_enabled,
                        key_prefix,
                        key_last4,
                    }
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
            model_name: model.model_name.clone(),
            real_model_name: model.real_model_name.clone(),
            provider_key: provider_keys
                .get(&model.provider_ref)
                .cloned()
                .unwrap_or_else(|| "<unresolved>".to_string()),
            model_kind: enum_name(&model.model_kind),
            source_selection_mode: enum_name(&model.source_selection_mode),
            billing_mode: enum_name(&model.billing_mode),
            is_enabled: model.is_enabled,
            is_direct_access_enabled: model.is_direct_access_enabled,
            source_selection_count: model.source_selections.len() as u64,
            default_source_selection_count: model
                .source_selections
                .iter()
                .filter(|selection| selection.is_default)
                .count() as u64,
        })
        .collect();

    let logical_models = manifest
        .modules
        .logical_model
        .logical_models
        .iter()
        .map(|model| SafeLogicalModelPreview {
            name: model.name.clone(),
            description: model.description.clone(),
            model_kind: enum_name(&model.model_kind),
            target_model_name: model_names
                .get(&model.target_model_ref)
                .cloned()
                .unwrap_or_else(|| "<unresolved>".to_string()),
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
                .unwrap_or_else(|| "<unresolved>".to_string()),
            model_name: variant
                .model_ref
                .as_ref()
                .and_then(|model_ref| model_names.get(model_ref).cloned()),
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
            currency_code: card.currency_code.clone(),
            state: enum_name(&card.state),
            versions: card
                .versions
                .iter()
                .map(|version| SafeRateVersionPreview {
                    version_number: version.version_number,
                    state: enum_name(&version.state),
                    effective_from: version.effective_from,
                    price_band_count: (usize::from(version.base.is_some()) + version.tiers.len())
                        as u64,
                    price_item_count: version
                        .base
                        .iter()
                        .map(|band| band.items.len())
                        .chain(version.tiers.iter().map(|band| band.items.len()))
                        .sum::<usize>() as u64,
                    time_window_count: version.time_windows.len() as u64,
                })
                .collect(),
        })
        .collect();

    let model_bindings = manifest
        .modules
        .cost_configuration
        .model_bindings
        .iter()
        .map(|binding| SafeModelRateCardBindingPreview {
            model_name: model_names
                .get(&binding.model_ref)
                .cloned()
                .unwrap_or_else(|| "<unresolved>".to_string()),
            rate_card_name: rate_card_names
                .get(&binding.rate_card_ref)
                .cloned()
                .unwrap_or_else(|| "<unresolved>".to_string()),
        })
        .collect();

    let promotions = manifest
        .modules
        .cost_configuration
        .promotions
        .iter()
        .map(|promotion| SafePromotionPreview {
            name: promotion.name.clone(),
            scope: enum_name(&promotion.scope),
            status: promotion_status(promotion, preview_now).to_string(),
            target: match promotion.scope {
                cyder_domain::portable_config::v1::V1PromotionScope::Provider => provider_keys
                    .get(&promotion.target_ref)
                    .cloned()
                    .unwrap_or_else(|| "<unresolved>".to_string()),
                cyder_domain::portable_config::v1::V1PromotionScope::Model => model_names
                    .get(&promotion.target_ref)
                    .cloned()
                    .unwrap_or_else(|| "<unresolved>".to_string()),
            },
            starts_at: promotion.starts_at,
            ends_at: promotion.ends_at,
        })
        .collect();

    let downstream_api_keys = manifest
        .modules
        .downstream_api_key
        .api_keys
        .iter()
        .map(|key| {
            let (credential_kind, credential_mask, credential_capability) =
                safe_credential_summary(&key.credential);
            SafeDownstreamApiKeyPreview {
                name: key.name.clone(),
                description: key.description.clone(),
                expires_at: key.expires_at,
                account_currency: enum_name(&key.account_currency),
                credential_kind,
                credential_mask,
                credential_capability,
            }
        })
        .collect();

    SafePreviewDetails {
        providers,
        physical_models,
        logical_models,
        patch_variants,
        rate_cards,
        model_bindings,
        promotions,
        downstream_api_keys,
    }
}

fn enum_name<T: Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(ToOwned::to_owned))
        .unwrap_or_else(|| "<unresolved>".to_string())
}

fn promotion_status(
    promotion: &cyder_domain::portable_config::v1::V1PromotionResource,
    preview_now: i64,
) -> &'static str {
    if promotion.cancelled_at.is_some() {
        "CANCELLED"
    } else if promotion.terminated_at.is_some() {
        "TERMINATED"
    } else if promotion
        .ends_at
        .is_some_and(|ends_at| preview_now >= ends_at)
    {
        "ENDED"
    } else if preview_now < promotion.starts_at {
        "FUTURE"
    } else {
        "ACTIVE"
    }
}

fn safe_credential_summary(credential: &V1SecretCredential) -> (String, String, String) {
    match credential {
        V1SecretCredential::PlaintextSecret { secret } => (
            "PLAINTEXT_SECRET".to_string(),
            mask_secret(secret.as_str()),
            "REVEALABLE".to_string(),
        ),
        V1SecretCredential::Sha256VerifierV1 {
            key_prefix,
            key_last4,
            ..
        } => (
            "SHA256_VERIFIER_V1".to_string(),
            format!("{key_prefix}***{key_last4}"),
            "AUTHENTICATION_ONLY".to_string(),
        ),
    }
}

fn mask_secret(secret: &str) -> String {
    let chars = secret.chars().collect::<Vec<_>>();
    if chars.len() <= 8 {
        return "••••".to_string();
    }
    let prefix = chars.iter().take(6).collect::<String>();
    let suffix = chars[chars.len() - 4..].iter().collect::<String>();
    format!("{prefix}***{suffix}")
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

/// Fixed logical categories used in a target-not-empty response.  Physical
/// table names and row identities never cross this service boundary.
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
                "provider" | "upstream_source" | "provider_api_key" => {
                    summary.provider_connectivity =
                        summary.provider_connectivity.saturating_add(table.count);
                }
                "model" | "model_source_binding" => {
                    summary.physical_model = summary.physical_model.saturating_add(table.count);
                }
                "logical_model" => {
                    summary.logical_model = summary.logical_model.saturating_add(table.count);
                }
                "request_patch_variant" | "request_patch_rule" => {
                    summary.request_patch = summary.request_patch.saturating_add(table.count);
                }
                "rate_card"
                | "rate_card_version"
                | "rate_card_price_band"
                | "rate_card_price_item"
                | "rate_card_tou_window"
                | "model_rate_card_binding"
                | "promotion" => {
                    summary.cost_configuration =
                        summary.cost_configuration.saturating_add(table.count);
                }
                _ => {}
            }
        }
        summary
    }

    pub fn total(&self) -> u64 {
        self.provider_connectivity
            .saturating_add(self.physical_model)
            .saturating_add(self.logical_model)
            .saturating_add(self.request_patch)
            .saturating_add(self.cost_configuration)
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
    preview_now: i64,
) -> (ImportKeyPlan, StableKeyPlan) {
    let mut key_plan = ImportKeyPlan {
        will_import: 0,
        skipped_existing: 0,
        skipped_expired: 0,
        plaintext_credentials: 0,
        verifier_only_credentials: 0,
    };
    let mut stable = StableKeyPlan {
        total: 0,
        existing: 0,
        plaintext_credentials: 0,
        verifier_only_credentials: 0,
    };
    for key in &plan.manifest().modules.downstream_api_key.api_keys {
        stable.total += 1;
        let digest = credential_digest(key);
        let is_existing = eligibility.key_verifiers.contains(&digest);
        if is_existing {
            stable.existing += 1;
        }
        match &key.credential {
            V1SecretCredential::PlaintextSecret { .. } => stable.plaintext_credentials += 1,
            V1SecretCredential::Sha256VerifierV1 { .. } => stable.verifier_only_credentials += 1,
        }
        if key
            .expires_at
            .is_some_and(|expires_at| expires_at <= preview_now)
        {
            key_plan.skipped_expired += 1;
        } else if is_existing {
            key_plan.skipped_existing += 1;
        } else {
            key_plan.will_import += 1;
            match &key.credential {
                V1SecretCredential::PlaintextSecret { .. } => key_plan.plaintext_credentials += 1,
                V1SecretCredential::Sha256VerifierV1 { .. } => {
                    key_plan.verifier_only_credentials += 1
                }
            }
        }
    }
    (key_plan, stable)
}

fn credential_digest(
    key: &cyder_domain::portable_config::v1::V1DownstreamApiKeyResource,
) -> String {
    match &key.credential {
        V1SecretCredential::PlaintextSecret { secret } => hash_api_key(secret.as_str()),
        V1SecretCredential::Sha256VerifierV1 { digest_hex, .. } => digest_hex.as_str().to_string(),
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
        modules: &plan.safe_projection().modules,
        dispositions: &plan.safe_projection().dispositions,
        reset_warnings: &plan.safe_projection().reset_warnings,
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use cyder_database::TestDatabase;
    use cyder_database::api_key::{CreateApiKeyCreditAccountPayload, CreateApiKeyPayload};
    use cyder_domain::{
        credit::AccountCurrency,
        enums::Action,
        portable_config::v1::{V1Manifest, V1Secret, V1SecretCredential},
    };

    use crate::service::{
        admin::portable_config::{PortableConfigCrypto, PortableConfigPreviewService},
        app_state::create_test_app_state,
    };

    const PASSPHRASE: &str = "correct horse battery staple";
    const BEFORE_EXPIRY: i64 = 1_700_000_000_000;
    const AT_EXPIRY: i64 = 1_700_000_100_000;

    fn fixture_manifest() -> V1Manifest {
        serde_json::from_str(include_str!(
            "../../../../../crates/domain/src/portable_config/v1/fixtures/r9_4_v1_manifest.json"
        ))
        .expect("portable config manifest fixture should parse")
    }

    fn fixture_package_bytes() -> Vec<u8> {
        include_str!("fixtures/r9_4_v1_package.hex")
            .trim()
            .as_bytes()
            .chunks_exact(2)
            .map(|pair| {
                u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16)
                    .expect("portable config package fixture should be hex")
            })
            .collect()
    }

    #[test]
    fn provider_preview_masks_are_derived_from_the_authenticated_secret() {
        let mut manifest = fixture_manifest();
        let credential = &mut manifest.modules.provider_connectivity.providers[0].credentials[0];
        credential.key_prefix = "familiar".to_string();
        credential.key_last4 = "9999".to_string();
        credential.secret = V1Secret::new("different-provider-secret");

        let details = super::safe_preview_details(&manifest, BEFORE_EXPIRY);
        let displayed = &details.providers[0].credentials[0];
        let (expected_prefix, expected_last4) =
            crate::service::admin::provider::secret_mask_parts("different-provider-secret");
        assert_eq!(displayed.key_prefix, expected_prefix);
        assert_eq!(displayed.key_last4, expected_last4);
        assert_ne!(displayed.key_prefix, "familiar");
        assert_ne!(displayed.key_last4, "9999");
    }

    #[tokio::test]
    async fn preview_replay_is_stateless_and_only_time_changes_expired_classification() {
        let database =
            TestDatabase::new_sqlite_default("portable-config-preview-replay.sqlite").await;
        let service = PortableConfigPreviewService::new(
            database.runtime(),
            Arc::new(PortableConfigCrypto::new()),
        );
        let package = fixture_package_bytes();

        let before = service
            .preview_at(PASSPHRASE, &package, BEFORE_EXPIRY)
            .await
            .expect("clean target should produce a preview");
        let replay = service
            .preview_at(PASSPHRASE, &package, BEFORE_EXPIRY)
            .await
            .expect("replaying the same preview should remain stateless");
        assert_eq!(before, replay);
        assert_eq!(
            before.state,
            cyder_domain::portable_config::PreviewState::ReadyToApply
        );
        assert_eq!(before.key_plan.will_import, 2);
        assert_eq!(before.key_plan.skipped_existing, 0);
        assert_eq!(before.key_plan.skipped_expired, 0);
        assert_eq!(before.plan_fingerprint, replay.plan_fingerprint);
        assert_eq!(before.details.providers.len(), 1);
        assert_eq!(before.details.providers[0].sources.len(), 1);
        assert_eq!(
            before.details.providers[0].sources[0].credential_binding,
            "PROVIDER_POOL_MAPPED_SOURCE_REFERENCE"
        );
        assert_eq!(before.details.physical_models[0].model_name, "gpt-fixture");
        assert_eq!(
            before.details.logical_models[0].target_model_name,
            "gpt-fixture"
        );
        assert_eq!(
            before.details.downstream_api_keys[0].credential_capability,
            "REVEALABLE"
        );
        assert_eq!(
            before.details.downstream_api_keys[1].credential_capability,
            "AUTHENTICATION_ONLY"
        );

        let after = service
            .preview_at(PASSPHRASE, &package, AT_EXPIRY)
            .await
            .expect("preview after one key expires should still be valid");
        assert_eq!(after.key_plan.will_import, 1);
        assert_eq!(after.key_plan.skipped_expired, 1);
        assert_eq!(after.key_plan.skipped_existing, 0);
        assert_eq!(before.plan_fingerprint, after.plan_fingerprint);

        let serialized = serde_json::to_string(&before).expect("preview should serialize");
        assert!(!serialized.contains("https://example.test"));
        assert!(!serialized.contains("temperature"));
        assert!(!serialized.contains("provider-secret"));
        assert!(!serialized.contains("cyder-plain-fixture"));
        assert!(
            !serialized
                .contains("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        );
    }

    #[tokio::test]
    async fn preview_uses_undeleted_target_verifier_inventory_for_existing_key_skip() {
        let database =
            TestDatabase::new_sqlite_default("portable-config-preview-existing-key.sqlite").await;
        let app_state = create_test_app_state(database).await;
        let created = app_state
            .admin()
            .api_key
            .create_api_key(CreateApiKeyPayload {
                name: "preview-existing-key".to_string(),
                description: None,
                default_action: Some(Action::Allow),
                is_enabled: Some(false),
                expires_at: None,
                rate_limit_rpm: None,
                max_concurrent_requests: None,
                quota_daily_requests: None,
                quota_daily_tokens: None,
                quota_monthly_tokens: None,
                acl_rules: None,
                credit_account: CreateApiKeyCreditAccountPayload::zero_balance_for_test(
                    AccountCurrency::Cny,
                ),
            })
            .await
            .expect("target API key should be created");

        let mut manifest = fixture_manifest();
        match &mut manifest.modules.downstream_api_key.api_keys[0].credential {
            V1SecretCredential::PlaintextSecret { secret } => {
                *secret = V1Secret::new(created.reveal.api_key.clone());
            }
            V1SecretCredential::Sha256VerifierV1 { .. } => {
                panic!("fixture first key should be plaintext")
            }
        }
        let package = PortableConfigCrypto::new()
            .encrypt(PASSPHRASE, manifest)
            .await
            .expect("test package should encrypt");

        let preview = app_state
            .admin()
            .portable_config_preview
            .preview_at(PASSPHRASE, &package, BEFORE_EXPIRY)
            .await
            .expect("API key rows do not make the configuration target nonempty");
        assert_eq!(preview.key_plan.will_import, 1);
        assert_eq!(preview.key_plan.skipped_existing, 1);
        assert_eq!(preview.key_plan.skipped_expired, 0);
        assert_eq!(preview.key_plan.plaintext_credentials, 0);
        assert_eq!(preview.key_plan.verifier_only_credentials, 1);
    }
}
