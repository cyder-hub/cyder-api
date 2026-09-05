//! Database-independent Portable Config V1 export orchestration.
//!
//! This module is intentionally the only place where the persistence snapshot
//! is translated into the encrypted V1 aggregate.  The snapshot is complete
//! before any secret is decrypted, and the result is either one complete
//! package or an error; there is no partial export representation.

use std::{collections::HashMap, sync::Arc};

use chrono::Utc;
use cyder_database::{
    StoredProviderSecretEnvelopeState, StoredSecretEnvelopeState,
    portable_config::{
        ConfigurationSnapshotError, DownstreamApiKeySnapshot, DownstreamKeySelectionSummary,
        PortableConfigSnapshot, PromotionSnapshot, ProviderApiKeySnapshot,
        RateCardPriceBandSnapshot, RateCardPriceItemSnapshot, RateCardSnapshot,
        RateCardTimeWindowSnapshot, RequestPatchRuleSnapshot, SnapshotExportCounts, SourceSnapshot,
    },
    runtime::DatabaseRuntime,
};
use cyder_domain::{
    api_key::hash_api_key,
    portable_config::{v1::*, validate_manifest},
};
use cyder_tools::log::{info, warn};
use serde_json::Value;
use thiserror::Error;
use uuid::Uuid;

use crate::service::{
    admin::provider::secret_mask_parts,
    secret_encryption::{EncryptedSecret, SecretDomain, SecretEncryptionService},
};

use super::{CryptoError, PortableConfigCrypto};

#[derive(Clone)]
pub struct PortableConfigExportService {
    database: Arc<DatabaseRuntime>,
    secret_encryption: Arc<SecretEncryptionService>,
    crypto: Arc<PortableConfigCrypto>,
}

impl PortableConfigExportService {
    pub(crate) fn new(
        database: Arc<DatabaseRuntime>,
        secret_encryption: Arc<SecretEncryptionService>,
    ) -> Self {
        Self::new_with_crypto(
            database,
            secret_encryption,
            Arc::new(PortableConfigCrypto::new()),
        )
    }

    pub(crate) fn new_with_crypto(
        database: Arc<DatabaseRuntime>,
        secret_encryption: Arc<SecretEncryptionService>,
        crypto: Arc<PortableConfigCrypto>,
    ) -> Self {
        Self {
            database,
            secret_encryption,
            crypto,
        }
    }

    pub(crate) fn crypto(&self) -> Arc<PortableConfigCrypto> {
        Arc::clone(&self.crypto)
    }

    pub async fn export(
        &self,
        passphrase: &str,
    ) -> Result<PortableConfigExport, PortableConfigExportError> {
        let exported_at = Utc::now().timestamp_millis().max(0);
        self.export_at(passphrase, exported_at).await
    }

    /// The explicit clock is useful for deterministic service tests and keeps
    /// the package's semantic timestamp independent from the database clock.
    pub async fn export_at(
        &self,
        passphrase: &str,
        exported_at: i64,
    ) -> Result<PortableConfigExport, PortableConfigExportError> {
        let snapshot = PortableConfigSnapshot::load(self.database.as_ref(), exported_at).await?;
        let snapshot_counts = snapshot.counts();
        if snapshot_counts.total() == 0 {
            return Err(PortableConfigExportError::NothingToExport);
        }

        let (modules, downstream_key_selection) =
            build_modules(&snapshot, self.secret_encryption.as_ref())?;
        let mut counts = snapshot_counts;
        counts.api_keys = checked_count(modules.downstream_api_key.api_keys.len())?;
        if counts.total() == 0 {
            return Err(PortableConfigExportError::NothingToExport);
        }

        let manifest = V1Manifest::new(Uuid::new_v4().to_string(), exported_at, modules);
        validate_manifest(&manifest).map_err(|_| PortableConfigExportError::ManifestInvalid)?;
        let package = self.crypto.encrypt(passphrase, manifest).await?;

        if downstream_key_selection.skipped_deleted > 0
            || downstream_key_selection.skipped_disabled > 0
            || downstream_key_selection.skipped_expired > 0
            || downstream_key_selection.skipped_invalid_credential > 0
        {
            warn!(
                "portable_config.export_downstream_keys_filtered skipped_deleted={} skipped_disabled={} skipped_expired={} skipped_invalid_credential={}",
                downstream_key_selection.skipped_deleted,
                downstream_key_selection.skipped_disabled,
                downstream_key_selection.skipped_expired,
                downstream_key_selection.skipped_invalid_credential,
            );
        }
        info!(
            "portable_config.export_succeeded resources={} api_keys={} skipped_invalid_credential={}",
            counts.total(),
            counts.api_keys,
            downstream_key_selection.skipped_invalid_credential,
        );

        Ok(PortableConfigExport {
            package,
            exported_at,
            counts,
            downstream_key_selection,
        })
    }
}

/// Safe export metadata returned to the Manager boundary.  The manifest and
/// package digest are deliberately not included in logs or this summary.
pub struct PortableConfigExport {
    package: Vec<u8>,
    pub exported_at: i64,
    pub counts: SnapshotExportCounts,
    pub downstream_key_selection: DownstreamKeySelectionSummary,
}

impl PortableConfigExport {
    pub fn package(&self) -> &[u8] {
        &self.package
    }

    pub fn into_package(self) -> Vec<u8> {
        self.package
    }
}

#[derive(Debug, Error)]
pub enum PortableConfigExportError {
    #[error(transparent)]
    Snapshot(#[from] ConfigurationSnapshotError),
    #[error("portable config contains no exportable resources")]
    NothingToExport,
    #[error("portable config provider secret is unavailable")]
    ProviderSecretUnavailable,
    #[error("portable config manifest contains an invalid domain value")]
    DomainValue,
    #[error("portable config manifest is invalid")]
    ManifestInvalid,
    #[error("portable config export count overflow")]
    CountOverflow,
    #[error(transparent)]
    Crypto(#[from] CryptoError),
}

struct RefMaps {
    providers: HashMap<i64, String>,
    sources: HashMap<i64, String>,
    provider_credentials: HashMap<i64, String>,
    physical_models: HashMap<i64, String>,
    logical_models: HashMap<i64, String>,
    patch_variants: HashMap<i64, String>,
    patch_rules: HashMap<i64, String>,
    rate_cards: HashMap<i64, String>,
    rate_versions: HashMap<i64, String>,
    promotions: HashMap<i64, String>,
    downstream_api_keys: HashMap<i64, String>,
}

impl RefMaps {
    fn new(snapshot: &PortableConfigSnapshot) -> Self {
        Self {
            providers: ordinal_refs(snapshot.providers.iter().map(|row| row.id), "provider"),
            sources: ordinal_refs(snapshot.sources.iter().map(|row| row.id), "source"),
            provider_credentials: ordinal_refs(
                snapshot.provider_credentials.iter().map(|row| row.id),
                "provider_credential",
            ),
            physical_models: ordinal_refs(
                snapshot.physical_models.iter().map(|row| row.id),
                "physical_model",
            ),
            logical_models: ordinal_refs(
                snapshot.logical_models.iter().map(|row| row.id),
                "logical_model",
            ),
            patch_variants: ordinal_refs(
                snapshot.patch_variants.iter().map(|row| row.id),
                "patch_variant",
            ),
            patch_rules: ordinal_refs(snapshot.patch_rules.iter().map(|row| row.id), "patch_rule"),
            rate_cards: ordinal_refs(snapshot.rate_cards.iter().map(|row| row.id), "rate_card"),
            rate_versions: ordinal_refs(
                snapshot.rate_versions.iter().map(|row| row.id),
                "rate_version",
            ),
            promotions: ordinal_refs(snapshot.promotions.iter().map(|row| row.id), "promotion"),
            downstream_api_keys: ordinal_refs(
                snapshot.downstream_api_keys.iter().map(|row| row.id),
                "downstream_api_key",
            ),
        }
    }
}

fn ordinal_refs<I>(ids: I, kind: &str) -> HashMap<i64, String>
where
    I: IntoIterator<Item = i64>,
{
    ids.into_iter()
        .enumerate()
        .map(|(index, id)| (id, format!("{kind}:{:08}", index + 1)))
        .collect()
}

fn ref_for(map: &HashMap<i64, String>, id: i64) -> Result<String, PortableConfigExportError> {
    map.get(&id)
        .cloned()
        .ok_or(PortableConfigExportError::DomainValue)
}

fn build_modules(
    snapshot: &PortableConfigSnapshot,
    secret_encryption: &SecretEncryptionService,
) -> Result<(V1ManifestModules, DownstreamKeySelectionSummary), PortableConfigExportError> {
    let refs = RefMaps::new(snapshot);

    let mut credentials_by_provider = HashMap::<i64, Vec<V1SecretCredentialResource>>::new();
    for credential in &snapshot.provider_credentials {
        credentials_by_provider
            .entry(credential.provider_id)
            .or_default()
            .push(build_provider_credential(
                credential,
                &refs,
                secret_encryption,
            )?);
    }

    let providers = snapshot
        .providers
        .iter()
        .map(|provider| {
            let sources = snapshot
                .sources
                .iter()
                .filter(|source| source.provider_id == provider.id)
                .map(|source| build_source(source, &refs))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(V1ProviderResource {
                provider_ref: ref_for(&refs.providers, provider.id)?,
                provider_key: provider.provider_key.clone(),
                name: provider.name.clone(),
                is_enabled: provider.is_enabled,
                provider_api_key_mode: map_provider_api_key_mode(&provider.provider_api_key_mode)?,
                sources,
                credentials: credentials_by_provider
                    .remove(&provider.id)
                    .unwrap_or_default(),
            })
        })
        .collect::<Result<Vec<_>, PortableConfigExportError>>()?;
    if !credentials_by_provider.is_empty() {
        return Err(PortableConfigExportError::DomainValue);
    }

    let physical_models = snapshot
        .physical_models
        .iter()
        .map(|model| {
            let source_selections = snapshot
                .source_selections
                .iter()
                .filter(|selection| selection.model_id == model.id)
                .map(|selection| {
                    Ok(V1SourceSelection {
                        source_ref: ref_for(&refs.sources, selection.source_id)?,
                        is_default: selection.is_default,
                    })
                })
                .collect::<Result<Vec<_>, PortableConfigExportError>>()?;
            Ok(V1PhysicalModelResource {
                model_ref: ref_for(&refs.physical_models, model.id)?,
                provider_ref: ref_for(&refs.providers, model.provider_id)?,
                model_name: model.model_name.clone(),
                real_model_name: model.real_model_name.clone(),
                model_kind: map_model_kind(&model.model_kind)?,
                source_selection_mode: map_source_selection_mode(&model.source_selection_mode)?,
                billing_mode: map_billing_mode(&model.billing_mode)?,
                is_enabled: model.is_enabled,
                is_direct_access_enabled: model.is_direct_access_enabled,
                source_selections,
            })
        })
        .collect::<Result<Vec<_>, PortableConfigExportError>>()?;

    let logical_models = snapshot
        .logical_models
        .iter()
        .map(|model| {
            Ok(V1LogicalModelResource {
                logical_model_ref: ref_for(&refs.logical_models, model.id)?,
                name: model.name.clone(),
                description: model.description.clone(),
                model_kind: map_model_kind(&model.model_kind)?,
                target_model_ref: ref_for(&refs.physical_models, model.target_model_id)?,
                is_enabled: model.is_enabled,
            })
        })
        .collect::<Result<Vec<_>, PortableConfigExportError>>()?;

    let variants = snapshot
        .patch_variants
        .iter()
        .map(|variant| {
            let rules = snapshot
                .patch_rules
                .iter()
                .filter(|rule| rule.variant_id == variant.id)
                .map(|rule| build_patch_rule(rule, &refs))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(V1PatchVariantResource {
                variant_ref: ref_for(&refs.patch_variants, variant.id)?,
                source_ref: ref_for(&refs.sources, variant.source_id)?,
                model_ref: variant
                    .model_id
                    .map(|id| ref_for(&refs.physical_models, id))
                    .transpose()?,
                suffix: variant.suffix.clone(),
                is_enabled: variant.is_enabled,
                expose_in_models: variant.expose_in_models,
                rules,
            })
        })
        .collect::<Result<Vec<_>, PortableConfigExportError>>()?;

    let rate_cards = snapshot
        .rate_cards
        .iter()
        .map(|card| build_rate_card(card, snapshot, &refs))
        .collect::<Result<Vec<_>, _>>()?;
    let model_bindings = snapshot
        .model_bindings
        .iter()
        .map(|binding| {
            Ok(V1ModelRateCardBinding {
                model_ref: ref_for(&refs.physical_models, binding.model_id)?,
                rate_card_ref: ref_for(&refs.rate_cards, binding.rate_card_id)?,
            })
        })
        .collect::<Result<Vec<_>, PortableConfigExportError>>()?;
    let promotions = snapshot
        .promotions
        .iter()
        .map(|promotion| build_promotion(promotion, &refs))
        .collect::<Result<Vec<_>, _>>()?;
    let (api_keys, downstream_key_selection) =
        build_downstream_keys(snapshot, &refs, secret_encryption)?;

    Ok((
        V1ManifestModules {
            provider_connectivity: V1ProviderConnectivityModule {
                schema_version: RESOURCE_SCHEMA_VERSION,
                providers,
            },
            physical_model: V1PhysicalModelModule {
                schema_version: RESOURCE_SCHEMA_VERSION,
                physical_models,
            },
            logical_model: V1LogicalModelModule {
                schema_version: RESOURCE_SCHEMA_VERSION,
                logical_models,
            },
            request_patch: V1RequestPatchModule {
                schema_version: RESOURCE_SCHEMA_VERSION,
                variants,
            },
            cost_configuration: V1CostConfigurationModule {
                schema_version: RESOURCE_SCHEMA_VERSION,
                rate_cards,
                model_bindings,
                promotions,
            },
            downstream_api_key: V1DownstreamApiKeyModule {
                schema_version: RESOURCE_SCHEMA_VERSION,
                api_keys,
            },
        },
        downstream_key_selection,
    ))
}

fn build_provider_credential(
    row: &ProviderApiKeySnapshot,
    refs: &RefMaps,
    secret_encryption: &SecretEncryptionService,
) -> Result<V1SecretCredentialResource, PortableConfigExportError> {
    let StoredProviderSecretEnvelopeState::Complete(stored) = &row.secret else {
        return Err(PortableConfigExportError::ProviderSecretUnavailable);
    };
    let encrypted = EncryptedSecret::from_stored_envelope(stored.secret().clone())
        .map_err(|_| PortableConfigExportError::ProviderSecretUnavailable)?;
    let plaintext = secret_encryption
        .decrypt_current(SecretDomain::ProviderApiKey(row.id), &encrypted)
        .map_err(|_| PortableConfigExportError::ProviderSecretUnavailable)?;
    if plaintext.expose().is_empty() {
        return Err(PortableConfigExportError::ProviderSecretUnavailable);
    }
    let expected_hmac = secret_encryption
        .provider_secret_fingerprint(row.provider_id, &plaintext)
        .map_err(|_| PortableConfigExportError::ProviderSecretUnavailable)?;
    if stored.hmac() != expected_hmac.as_str() {
        return Err(PortableConfigExportError::ProviderSecretUnavailable);
    }
    let (key_prefix, key_last4) = secret_mask_parts(plaintext.expose());
    if key_prefix != row.key_prefix || key_last4 != row.key_last4 {
        return Err(PortableConfigExportError::ProviderSecretUnavailable);
    }

    Ok(V1SecretCredentialResource {
        credential_ref: ref_for(&refs.provider_credentials, row.id)?,
        description: row.description.clone().filter(|value| !value.is_empty()),
        key_prefix,
        key_last4,
        secret: V1Secret::new(plaintext.to_unprotected_string()),
        is_enabled: row.is_enabled,
    })
}

fn build_source(
    source: &SourceSnapshot,
    refs: &RefMaps,
) -> Result<V1SourceResource, PortableConfigExportError> {
    Ok(V1SourceResource {
        source_ref: ref_for(&refs.sources, source.id)?,
        profile_type: map_profile_type(&source.profile_type)?,
        reported_cost_profile: map_reported_cost_profile(&source.reported_cost_profile)?,
        base_url: source.base_url.clone(),
        use_proxy: source.use_proxy,
        chat_completions_enabled: source.chat_completions_enabled,
        chat_completions_path_override: source.chat_completions_path_override.clone(),
        embeddings_enabled: source.embeddings_enabled,
        embeddings_path_override: source.embeddings_path_override.clone(),
        rerank_enabled: source.rerank_enabled,
        rerank_path_override: source.rerank_path_override.clone(),
        is_enabled: source.is_enabled,
        is_default: source.is_default,
        // The current source schema selects Provider credentials through the
        // provider's pool/mode and has no source credential foreign key.
        credential_ref: None,
    })
}

fn build_patch_rule(
    rule: &RequestPatchRuleSnapshot,
    refs: &RefMaps,
) -> Result<V1PatchRuleResource, PortableConfigExportError> {
    let operation = map_patch_operation(&rule.operation)?;
    let value_json = match (operation, rule.value_json.as_deref()) {
        (V1RequestPatchOperation::Set, Some(value)) => Some(Some(
            serde_json::from_str::<Value>(value)
                .map_err(|_| PortableConfigExportError::DomainValue)?,
        )),
        (V1RequestPatchOperation::Remove, None) => Some(None),
        _ => return Err(PortableConfigExportError::DomainValue),
    };
    Ok(V1PatchRuleResource {
        rule_ref: ref_for(&refs.patch_rules, rule.id)?,
        placement: map_patch_placement(&rule.placement)?,
        target: rule.target.clone(),
        operation,
        value_json,
        description: rule.description.clone(),
    })
}

fn build_rate_card(
    card: &RateCardSnapshot,
    snapshot: &PortableConfigSnapshot,
    refs: &RefMaps,
) -> Result<V1RateCardResource, PortableConfigExportError> {
    let versions = snapshot
        .rate_versions
        .iter()
        .filter(|version| version.rate_card_id == card.id)
        .map(|version| {
            let mut base = None;
            let mut tiers = Vec::new();
            for band in snapshot
                .price_bands
                .iter()
                .filter(|band| band.version_id == version.id)
            {
                let resource = build_price_band(band, snapshot)?;
                if band.min_total_input_tokens == 0 {
                    if base.replace(resource).is_some() {
                        return Err(PortableConfigExportError::DomainValue);
                    }
                } else {
                    tiers.push(resource);
                }
            }
            let time_windows = snapshot
                .time_windows
                .iter()
                .filter(|window| window.version_id == version.id)
                .map(build_time_window)
                .collect::<Result<Vec<_>, _>>()?;
            Ok(V1RateVersionResource {
                version_ref: ref_for(&refs.rate_versions, version.id)?,
                version_number: version.version_number,
                state: map_rate_version_state(&version.state)?,
                effective_from: version.effective_from,
                base,
                tiers,
                time_windows,
            })
        })
        .collect::<Result<Vec<_>, PortableConfigExportError>>()?;
    Ok(V1RateCardResource {
        rate_card_ref: ref_for(&refs.rate_cards, card.id)?,
        name: card.name.clone(),
        name_key: card.name_key.clone(),
        description: card.description.clone(),
        model_kind: map_model_kind(&card.model_kind)?,
        currency_code: card.currency_code.clone(),
        state: map_rate_card_state(&card.state)?,
        versions,
    })
}

fn build_price_band(
    band: &RateCardPriceBandSnapshot,
    snapshot: &PortableConfigSnapshot,
) -> Result<V1PriceBandResource, PortableConfigExportError> {
    let items = snapshot
        .price_items
        .iter()
        .filter(|item| item.price_band_id == band.id)
        .map(build_price_item)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(V1PriceBandResource {
        min_total_input_tokens: band.min_total_input_tokens,
        items,
    })
}

fn build_price_item(
    item: &RateCardPriceItemSnapshot,
) -> Result<V1PriceItemResource, PortableConfigExportError> {
    Ok(V1PriceItemResource {
        meter: item.meter.clone(),
        amount_picos: item.amount_picos,
        pricing_quantity: item.pricing_quantity,
        charge_trigger: item.charge_trigger.clone(),
    })
}

fn build_time_window(
    window: &RateCardTimeWindowSnapshot,
) -> Result<V1TimeWindowResource, PortableConfigExportError> {
    Ok(V1TimeWindowResource {
        weekday: window.weekday,
        start_minute: window.start_minute,
        end_minute: window.end_minute,
        multiplier_ppm: window.multiplier_ppm,
    })
}

fn build_promotion(
    promotion: &PromotionSnapshot,
    refs: &RefMaps,
) -> Result<V1PromotionResource, PortableConfigExportError> {
    let (scope, target_ref) = match (
        promotion.scope.as_str(),
        promotion.provider_id,
        promotion.model_id,
    ) {
        ("PROVIDER", Some(provider_id), None) => (
            V1PromotionScope::Provider,
            ref_for(&refs.providers, provider_id)?,
        ),
        ("MODEL", None, Some(model_id)) => (
            V1PromotionScope::Model,
            ref_for(&refs.physical_models, model_id)?,
        ),
        _ => return Err(PortableConfigExportError::DomainValue),
    };
    Ok(V1PromotionResource {
        promotion_ref: ref_for(&refs.promotions, promotion.id)?,
        name: promotion.name.clone(),
        description: promotion.description.clone(),
        scope,
        target_ref,
        multiplier_ppm: promotion.multiplier_ppm,
        starts_at: promotion.starts_at,
        ends_at: promotion.ends_at,
        cancelled_at: promotion.cancelled_at,
        terminated_at: promotion.terminated_at,
    })
}

fn build_downstream_keys(
    snapshot: &PortableConfigSnapshot,
    refs: &RefMaps,
    secret_encryption: &SecretEncryptionService,
) -> Result<
    (
        Vec<V1DownstreamApiKeyResource>,
        DownstreamKeySelectionSummary,
    ),
    PortableConfigExportError,
> {
    let mut summary = snapshot.downstream_key_selection;
    let mut resources = Vec::with_capacity(snapshot.downstream_api_keys.len());
    for row in &snapshot.downstream_api_keys {
        let Some(credential) = downstream_credential(row, secret_encryption) else {
            summary.included = summary
                .included
                .checked_sub(1)
                .ok_or(PortableConfigExportError::CountOverflow)?;
            summary.skipped_invalid_credential = summary
                .skipped_invalid_credential
                .checked_add(1)
                .ok_or(PortableConfigExportError::CountOverflow)?;
            continue;
        };
        resources.push(V1DownstreamApiKeyResource {
            api_key_ref: ref_for(&refs.downstream_api_keys, row.id)?,
            name: row.name.clone(),
            description: row.description.clone(),
            expires_at: row.expires_at,
            account_currency: map_account_currency(&row.account_currency)?,
            credential,
        });
    }
    Ok((resources, summary))
}

fn downstream_credential(
    row: &DownstreamApiKeySnapshot,
    secret_encryption: &SecretEncryptionService,
) -> Option<V1SecretCredential> {
    if let StoredSecretEnvelopeState::Complete(stored) = &row.secret {
        if let Ok(encrypted) = EncryptedSecret::from_stored_envelope(stored.clone())
            && let Ok(plaintext) = secret_encryption
                .decrypt_current(SecretDomain::DownstreamApiKey(row.id), &encrypted)
        {
            if plaintext.expose().is_empty() || hash_api_key(plaintext.expose()) != row.api_key_hash
            {
                return None;
            }
            return Some(V1SecretCredential::PlaintextSecret {
                secret: V1Secret::new(plaintext.to_unprotected_string()),
            });
        }
    }
    if is_valid_verifier(&row.api_key_hash) && is_valid_hint(&row.key_prefix, &row.key_last4) {
        return Some(V1SecretCredential::Sha256VerifierV1 {
            digest_hex: V1VerifierDigest::new(row.api_key_hash.clone()),
            key_prefix: row.key_prefix.clone(),
            key_last4: row.key_last4.clone(),
        });
    }
    None
}

fn is_valid_verifier(value: &str) -> bool {
    value.len() == 64
        && value.bytes().all(|byte| byte.is_ascii_hexdigit())
        && value == value.to_ascii_lowercase()
}

fn is_valid_hint(prefix: &str, last4: &str) -> bool {
    !prefix.is_empty()
        && prefix.len() <= 32
        && last4.len() == 4
        && !prefix.chars().any(char::is_control)
        && !last4.chars().any(char::is_control)
}

fn checked_count(value: usize) -> Result<u64, PortableConfigExportError> {
    u64::try_from(value).map_err(|_| PortableConfigExportError::CountOverflow)
}

fn map_provider_api_key_mode(
    value: &str,
) -> Result<V1ProviderApiKeyMode, PortableConfigExportError> {
    match value {
        "QUEUE" => Ok(V1ProviderApiKeyMode::Queue),
        "RANDOM" => Ok(V1ProviderApiKeyMode::Random),
        _ => Err(PortableConfigExportError::DomainValue),
    }
}

fn map_profile_type(value: &str) -> Result<V1UpstreamProfileType, PortableConfigExportError> {
    match value {
        "OPENAI" => Ok(V1UpstreamProfileType::Openai),
        "OPENAI_COMPATIBLE" => Ok(V1UpstreamProfileType::OpenaiCompatible),
        "GEMINI" => Ok(V1UpstreamProfileType::Gemini),
        "VERTEX" => Ok(V1UpstreamProfileType::Vertex),
        "ANTHROPIC" => Ok(V1UpstreamProfileType::Anthropic),
        "RESPONSES" => Ok(V1UpstreamProfileType::Responses),
        "GEMINI_OPENAI" => Ok(V1UpstreamProfileType::GeminiOpenai),
        _ => Err(PortableConfigExportError::DomainValue),
    }
}

fn map_reported_cost_profile(
    value: &str,
) -> Result<V1ReportedCostProfile, PortableConfigExportError> {
    match value {
        "NONE" => Ok(V1ReportedCostProfile::None),
        "OPENROUTER_USAGE_COST_USD" => Ok(V1ReportedCostProfile::OpenrouterUsageCostUsd),
        _ => Err(PortableConfigExportError::DomainValue),
    }
}

fn map_model_kind(value: &str) -> Result<V1ModelKind, PortableConfigExportError> {
    match value {
        "CHAT" => Ok(V1ModelKind::Chat),
        "EMBEDDING" => Ok(V1ModelKind::Embedding),
        "RERANK" => Ok(V1ModelKind::Rerank),
        _ => Err(PortableConfigExportError::DomainValue),
    }
}

fn map_source_selection_mode(
    value: &str,
) -> Result<V1SourceSelectionMode, PortableConfigExportError> {
    match value {
        "INHERIT_ALL" => Ok(V1SourceSelectionMode::InheritAll),
        "EXPLICIT" => Ok(V1SourceSelectionMode::Explicit),
        _ => Err(PortableConfigExportError::DomainValue),
    }
}

fn map_billing_mode(value: &str) -> Result<V1BillingMode, PortableConfigExportError> {
    match value {
        "FREE" => Ok(V1BillingMode::Free),
        "METERED" => Ok(V1BillingMode::Metered),
        _ => Err(PortableConfigExportError::DomainValue),
    }
}

fn map_patch_placement(value: &str) -> Result<V1RequestPatchPlacement, PortableConfigExportError> {
    match value {
        "HEADER" => Ok(V1RequestPatchPlacement::Header),
        "QUERY" => Ok(V1RequestPatchPlacement::Query),
        "BODY" => Ok(V1RequestPatchPlacement::Body),
        _ => Err(PortableConfigExportError::DomainValue),
    }
}

fn map_patch_operation(value: &str) -> Result<V1RequestPatchOperation, PortableConfigExportError> {
    match value {
        "SET" => Ok(V1RequestPatchOperation::Set),
        "REMOVE" => Ok(V1RequestPatchOperation::Remove),
        _ => Err(PortableConfigExportError::DomainValue),
    }
}

fn map_rate_card_state(value: &str) -> Result<V1RateCardState, PortableConfigExportError> {
    match value {
        "ACTIVE" => Ok(V1RateCardState::Active),
        "ARCHIVED" => Ok(V1RateCardState::Archived),
        _ => Err(PortableConfigExportError::DomainValue),
    }
}

fn map_rate_version_state(value: &str) -> Result<V1RateVersionState, PortableConfigExportError> {
    match value {
        "DRAFT" => Ok(V1RateVersionState::Draft),
        "PUBLISHED" => Ok(V1RateVersionState::Published),
        "CANCELLED" => Ok(V1RateVersionState::Cancelled),
        _ => Err(PortableConfigExportError::DomainValue),
    }
}

fn map_account_currency(value: &str) -> Result<V1AccountCurrency, PortableConfigExportError> {
    match value {
        "CNY" => Ok(V1AccountCurrency::Cny),
        "USD" => Ok(V1AccountCurrency::Usd),
        _ => Err(PortableConfigExportError::DomainValue),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::SecretEncryptionConfig,
        service::secret_encryption::{SecretDomain, SensitiveSecret},
    };
    use cyder_database::portable_config::{
        LogicalModelSnapshot, ModelRateCardBindingSnapshot, ModelSourceBindingSnapshot,
        PhysicalModelSnapshot, ProviderSnapshot, RateCardVersionSnapshot,
        RequestPatchVariantSnapshot,
    };
    use cyder_database::{StoredProviderSecretEnvelope, StoredSecretEnvelope};

    const EXPORT_KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

    fn secret_service() -> SecretEncryptionService {
        let config: SecretEncryptionConfig = serde_yaml::from_str(&format!(
            "downstream_mode: recoverable\nencryption_key: '{EXPORT_KEY}'\n"
        ))
        .expect("test encryption config should parse");
        SecretEncryptionService::from_config(&config)
    }

    fn provider_secret(
        service: &SecretEncryptionService,
        provider_id: i64,
        key_id: i64,
        value: &str,
    ) -> StoredProviderSecretEnvelopeState {
        let plaintext = SensitiveSecret::new(value.to_string());
        let encrypted = service
            .encrypt_current(SecretDomain::ProviderApiKey(key_id), &plaintext)
            .expect("provider test secret should encrypt");
        let hmac = service
            .provider_secret_fingerprint(provider_id, &plaintext)
            .expect("provider test secret should fingerprint");
        StoredProviderSecretEnvelopeState::Complete(StoredProviderSecretEnvelope::new(
            encrypted.to_stored_envelope(),
            hmac.as_str().to_string(),
        ))
    }

    fn downstream_secret(
        service: &SecretEncryptionService,
        key_id: i64,
        value: &str,
    ) -> StoredSecretEnvelopeState {
        let plaintext = SensitiveSecret::new(value.to_string());
        let encrypted = service
            .encrypt_current(SecretDomain::DownstreamApiKey(key_id), &plaintext)
            .expect("downstream test secret should encrypt");
        StoredSecretEnvelopeState::Complete(encrypted.to_stored_envelope())
    }

    fn fixture_snapshot() -> PortableConfigSnapshot {
        let service = secret_service();
        PortableConfigSnapshot {
            providers: vec![ProviderSnapshot {
                id: 1,
                provider_key: "provider-key".to_string(),
                name: "Provider".to_string(),
                is_enabled: true,
                provider_api_key_mode: "QUEUE".to_string(),
                created_at: 1,
                updated_at: 2,
            }],
            sources: vec![SourceSnapshot {
                id: 2,
                provider_id: 1,
                profile_type: "OPENAI_COMPATIBLE".to_string(),
                reported_cost_profile: "NONE".to_string(),
                base_url: "https://upstream.example/v1".to_string(),
                use_proxy: false,
                chat_completions_enabled: Some(true),
                chat_completions_path_override: None,
                embeddings_enabled: Some(false),
                embeddings_path_override: None,
                rerank_enabled: Some(false),
                rerank_path_override: None,
                is_enabled: true,
                is_default: true,
                created_at: 1,
                updated_at: 2,
            }],
            provider_credentials: vec![ProviderApiKeySnapshot {
                id: 3,
                provider_id: 1,
                description: Some("Provider credential".to_string()),
                key_prefix: "prov".to_string(),
                key_last4: "cret".to_string(),
                secret: provider_secret(&service, 1, 3, "provider-secret"),
                is_enabled: true,
                created_at: 1,
                updated_at: 2,
            }],
            physical_models: vec![PhysicalModelSnapshot {
                id: 4,
                provider_id: 1,
                model_name: "portable-model".to_string(),
                real_model_name: Some("real-model".to_string()),
                model_kind: "CHAT".to_string(),
                source_selection_mode: "EXPLICIT".to_string(),
                billing_mode: "METERED".to_string(),
                is_enabled: true,
                is_direct_access_enabled: true,
                created_at: 1,
                updated_at: 2,
            }],
            source_selections: vec![ModelSourceBindingSnapshot {
                model_id: 4,
                source_id: 2,
                is_default: true,
                created_at: 1,
                updated_at: 2,
            }],
            logical_models: vec![LogicalModelSnapshot {
                id: 5,
                name: "public-model".to_string(),
                description: Some("Public model".to_string()),
                model_kind: "CHAT".to_string(),
                target_model_id: 4,
                is_enabled: true,
                revision: 1,
                created_at: 1,
                updated_at: 2,
            }],
            patch_variants: vec![RequestPatchVariantSnapshot {
                id: 6,
                source_id: 2,
                model_id: Some(4),
                suffix: Some("portable".to_string()),
                is_enabled: true,
                expose_in_models: true,
                created_at: 1,
                updated_at: 2,
            }],
            patch_rules: vec![RequestPatchRuleSnapshot {
                id: 7,
                variant_id: 6,
                placement: "BODY".to_string(),
                target: "/temperature".to_string(),
                operation: "SET".to_string(),
                value_json: Some("0.2".to_string()),
                description: Some("Stable temperature".to_string()),
                created_at: 1,
                updated_at: 2,
            }],
            rate_cards: vec![RateCardSnapshot {
                id: 8,
                name: "Portable card".to_string(),
                name_key: "portable-card".to_string(),
                description: Some("Card".to_string()),
                model_kind: "CHAT".to_string(),
                currency_code: "CNY".to_string(),
                state: "ACTIVE".to_string(),
                revision: 1,
                created_at: 1,
                updated_at: 2,
            }],
            rate_versions: vec![RateCardVersionSnapshot {
                id: 9,
                rate_card_id: 8,
                version_number: 1,
                state: "PUBLISHED".to_string(),
                revision: 1,
                effective_from: Some(1_000),
                created_at: 1,
                updated_at: 2,
            }],
            price_bands: vec![RateCardPriceBandSnapshot {
                id: 10,
                version_id: 9,
                min_total_input_tokens: 0,
                created_at: 1,
                updated_at: 2,
            }],
            price_items: vec![RateCardPriceItemSnapshot {
                id: 11,
                price_band_id: 10,
                meter: "token.uncached_input".to_string(),
                amount_picos: 10,
                pricing_quantity: 1_000,
                charge_trigger: Some("UPSTREAM_SUCCESS".to_string()),
                created_at: 1,
                updated_at: 2,
            }],
            time_windows: vec![RateCardTimeWindowSnapshot {
                id: 12,
                version_id: 9,
                weekday: 1,
                start_minute: 0,
                end_minute: 60,
                multiplier_ppm: 1_000_000,
                created_at: 1,
                updated_at: 2,
            }],
            model_bindings: vec![ModelRateCardBindingSnapshot {
                model_id: 4,
                rate_card_id: 8,
                revision: 1,
                created_at: 1,
                updated_at: 2,
            }],
            promotions: vec![PromotionSnapshot {
                id: 13,
                name: "Provider promotion".to_string(),
                description: Some("Promotion".to_string()),
                scope: "PROVIDER".to_string(),
                provider_id: Some(1),
                model_id: None,
                multiplier_ppm: 900_000,
                starts_at: 1_000,
                ends_at: Some(2_000),
                revision: 1,
                cancelled_at: None,
                terminated_at: None,
                created_at: 1,
                updated_at: 2,
            }],
            downstream_api_keys: vec![
                DownstreamApiKeySnapshot {
                    id: 14,
                    api_key_hash: hash_api_key("cyder-downstream-secret"),
                    key_prefix: "cyder-downst".to_string(),
                    key_last4: "cret".to_string(),
                    name: "Plain key".to_string(),
                    description: Some("Plain".to_string()),
                    expires_at: Some(3_000),
                    account_currency: "CNY".to_string(),
                    secret: downstream_secret(&service, 14, "cyder-downstream-secret"),
                },
                DownstreamApiKeySnapshot {
                    id: 15,
                    api_key_hash:
                        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
                            .to_string(),
                    key_prefix: "sk-".to_string(),
                    key_last4: "1234".to_string(),
                    name: "Verifier key".to_string(),
                    description: None,
                    expires_at: None,
                    account_currency: "USD".to_string(),
                    secret: StoredSecretEnvelopeState::Absent,
                },
            ],
            downstream_key_selection: DownstreamKeySelectionSummary {
                total: 2,
                included: 2,
                ..DownstreamKeySelectionSummary::default()
            },
        }
    }

    #[test]
    fn full_snapshot_maps_to_valid_six_module_manifest_without_database_identity() {
        let snapshot = fixture_snapshot();
        let service = secret_service();
        let (modules, summary) = build_modules(&snapshot, &service).unwrap();
        assert_eq!(summary.included, 2);
        assert_eq!(modules.provider_connectivity.providers.len(), 1);
        assert_eq!(modules.physical_model.physical_models.len(), 1);
        assert_eq!(modules.logical_model.logical_models.len(), 1);
        assert_eq!(modules.request_patch.variants[0].rules.len(), 1);
        assert_eq!(modules.cost_configuration.rate_cards[0].versions.len(), 1);
        assert_eq!(modules.downstream_api_key.api_keys.len(), 2);
        assert!(matches!(
            modules.downstream_api_key.api_keys[0].credential,
            V1SecretCredential::PlaintextSecret { .. }
        ));
        assert!(matches!(
            modules.downstream_api_key.api_keys[1].credential,
            V1SecretCredential::Sha256VerifierV1 { .. }
        ));

        let manifest = V1Manifest::new(
            "123e4567-e89b-42d3-a456-426614174000".to_string(),
            1,
            modules,
        );
        validate_manifest(&manifest).expect("exported aggregate should satisfy V1");
        let json = serde_json::to_string(&manifest).unwrap();
        assert!(!json.contains("\"id\""));
        assert!(!json.contains("secret_ciphertext"));
        assert!(!json.contains("key_fingerprint"));
    }

    #[test]
    fn provider_secret_mismatch_fails_the_whole_export_and_invalid_downstream_falls_back_or_skips()
    {
        let service = secret_service();
        let mut snapshot = fixture_snapshot();
        snapshot.provider_credentials[0].secret = StoredProviderSecretEnvelopeState::Incomplete;
        assert!(matches!(
            build_modules(&snapshot, &service),
            Err(PortableConfigExportError::ProviderSecretUnavailable)
        ));

        let mut snapshot = fixture_snapshot();
        snapshot.downstream_api_keys.push(DownstreamApiKeySnapshot {
            id: 16,
            api_key_hash: "not-a-verifier".to_string(),
            key_prefix: "bad".to_string(),
            key_last4: "bad".to_string(),
            name: "Invalid key".to_string(),
            description: None,
            expires_at: None,
            account_currency: "CNY".to_string(),
            secret: StoredSecretEnvelopeState::Complete(StoredSecretEnvelope::new(
                vec![1, 2, 3],
                vec![4; 24],
                1,
                EXPORT_KEY.to_string(),
            )),
        });
        snapshot.downstream_key_selection.total = 3;
        snapshot.downstream_key_selection.included = 3;
        let (modules, summary) = build_modules(&snapshot, &service).unwrap();
        assert_eq!(modules.downstream_api_key.api_keys.len(), 2);
        assert_eq!(summary.skipped_invalid_credential, 1);
        assert_eq!(summary.included, 2);

        let mut snapshot = fixture_snapshot();
        snapshot.downstream_api_keys[0].api_key_hash = "b".repeat(64);
        let (modules, summary) = build_modules(&snapshot, &service).unwrap();
        assert_eq!(modules.downstream_api_key.api_keys.len(), 1);
        assert_eq!(summary.skipped_invalid_credential, 1);
        assert_eq!(summary.included, 1);
    }

    #[test]
    fn provider_export_normalizes_empty_descriptions_and_accepts_short_unicode_masks() {
        let service = secret_service();
        let mut snapshot = fixture_snapshot();
        let credential = &mut snapshot.provider_credentials[0];
        credential.description = Some(String::new());
        credential.key_prefix.clear();
        credential.key_last4.clear();
        credential.secret = provider_secret(&service, credential.provider_id, credential.id, "密");

        let (modules, _) = build_modules(&snapshot, &service).unwrap();
        let exported = &modules.provider_connectivity.providers[0].credentials[0];
        assert_eq!(exported.description, None);
        assert_eq!(exported.key_prefix, "");
        assert_eq!(exported.key_last4, "");
        let manifest = V1Manifest::new(
            "123e4567-e89b-42d3-a456-426614174000".to_string(),
            1,
            modules,
        );
        validate_manifest(&manifest).expect("short valid Provider masks must round-trip");
    }
}
