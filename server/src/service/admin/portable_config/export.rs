//! Database-independent Portable Config V2 export orchestration.

use std::{collections::HashMap, sync::Arc};

use chrono::Utc;
use cyder_database::{
    StoredProviderSecretEnvelopeState, StoredSecretEnvelopeState,
    portable_config::{
        ConfigurationSnapshotError, DownstreamApiKeySnapshot, DownstreamKeySelectionSummary,
        PortableConfigSnapshot, ProviderCredentialSnapshot, SnapshotExportCounts,
    },
    runtime::DatabaseRuntime,
};
use cyder_domain::{
    canonical::ContentDigest,
    cost::rate_card::{
        ChargeTrigger, DaySelectorV1, PriceBandV1, PriceItemV1, PriceProfileV1, PricingPayloadV1,
        ScheduleWindowV1, ScheduledPricingV1, ValidatedPricingPayloadV1,
    },
    enums::ModelKind,
    portable_config::{
        V2ChargeTrigger, V2CostConfigurationModule, V2DaySelector, V2DownstreamApiKeyModule,
        V2DownstreamApiKeyResource, V2DownstreamCredential, V2LogicalModelModule,
        V2LogicalModelResource, V2Manifest, V2ManifestModules, V2PatchRuleResource, V2PatchValue,
        V2PatchVariantResource, V2PhysicalModelModule, V2PhysicalModelResource, V2PriceBand,
        V2PriceItem, V2PriceProfile, V2PricingAdjustmentResource, V2PricingPayload,
        V2ProviderBalanceAuthType, V2ProviderBalanceQueryConfig, V2ProviderConnectivityModule,
        V2ProviderCredentialResource, V2ProviderResource, V2RateCardResource,
        V2RateCardVersionResource, V2RequestPatchModule, V2RequestPatchOperation, V2ScheduleWindow,
        V2ScheduledPricing, V2Secret, V2SourceBinding, V2SourceResource, V2UsageMeter,
        V2ValidationError, V2VerifierDigest, ValidatedV2Manifest, v2::MODULE_SCHEMA_VERSION,
    },
    request_patch::{RequestPatchRulePayloadV1, RequestPatchRulesPayload},
    usage::UsageMeter,
};
use cyder_tools::log::{info, warn};
use serde::de::DeserializeOwned;
use thiserror::Error;
use uuid::Uuid;

use crate::service::secret_encryption::{EncryptedSecret, SecretDomain, SecretEncryptionService};

use super::{CryptoError, PortableConfigCrypto};

#[derive(Clone)]
pub struct PortableConfigExportService {
    database: Arc<DatabaseRuntime>,
    secret_encryption: Arc<SecretEncryptionService>,
    crypto: Arc<PortableConfigCrypto>,
}

impl PortableConfigExportService {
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
        self.export_at(passphrase, Utc::now().timestamp_millis().max(0))
            .await
    }

    pub async fn export_at(
        &self,
        passphrase: &str,
        exported_at: i64,
    ) -> Result<PortableConfigExport, PortableConfigExportError> {
        let snapshot = PortableConfigSnapshot::load(self.database.as_ref(), exported_at).await?;
        if snapshot.counts().total() == 0 {
            return Err(PortableConfigExportError::NothingToExport);
        }
        let manifest = build_manifest(&snapshot, self.secret_encryption.as_ref(), exported_at)?;
        ValidatedV2Manifest::try_new(manifest.clone())
            .map_err(PortableConfigExportError::ManifestInvalid)?;
        let counts = counts(&manifest)?;
        if counts.total() == 0 {
            return Err(PortableConfigExportError::NothingToExport);
        }
        let package = self.crypto.encrypt(passphrase, manifest).await?;
        let selection = snapshot.downstream_key_selection;
        if selection.skipped_deleted
            + selection.skipped_disabled
            + selection.skipped_expired
            + selection.skipped_invalid_credential
            > 0
        {
            warn!(
                "portable_config.export_downstream_keys_filtered skipped_deleted={} skipped_disabled={} skipped_expired={} skipped_invalid_credential={}",
                selection.skipped_deleted,
                selection.skipped_disabled,
                selection.skipped_expired,
                selection.skipped_invalid_credential
            );
        }
        info!(
            "portable_config.export_v2_succeeded resources={} api_keys={}",
            counts.total(),
            counts.api_keys
        );
        Ok(PortableConfigExport {
            package,
            exported_at,
            counts,
            downstream_key_selection: selection,
        })
    }
}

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
    #[error("portable config manifest is invalid: {0}")]
    ManifestInvalid(#[source] V2ValidationError),
    #[error("portable config export count overflow")]
    CountOverflow,
    #[error(transparent)]
    Crypto(#[from] CryptoError),
}

struct RefMaps {
    providers: HashMap<i64, String>,
    sources: HashMap<i64, String>,
    credentials: HashMap<i64, String>,
    models: HashMap<i64, String>,
    logical_models: HashMap<i64, String>,
    patches: HashMap<i64, String>,
    rate_cards: HashMap<i64, String>,
    rate_versions: HashMap<i64, String>,
    adjustments: HashMap<i64, String>,
    api_keys: HashMap<i64, String>,
}

impl RefMaps {
    fn new(snapshot: &PortableConfigSnapshot) -> Self {
        Self {
            providers: refs(snapshot.providers.iter().map(|row| row.id), "provider"),
            sources: refs(snapshot.sources.iter().map(|row| row.id), "source"),
            credentials: refs(
                snapshot.provider_credentials.iter().map(|row| row.id),
                "provider_credential",
            ),
            models: refs(
                snapshot.physical_models.iter().map(|row| row.id),
                "physical_model",
            ),
            logical_models: refs(
                snapshot.logical_models.iter().map(|row| row.id),
                "logical_model",
            ),
            patches: refs(
                snapshot.patch_variants.iter().map(|row| row.id),
                "patch_variant",
            ),
            rate_cards: refs(snapshot.rate_cards.iter().map(|row| row.id), "rate_card"),
            rate_versions: refs(
                snapshot.rate_versions.iter().map(|row| row.id),
                "rate_card_version",
            ),
            adjustments: refs(
                snapshot.pricing_adjustments.iter().map(|row| row.id),
                "pricing_adjustment",
            ),
            api_keys: refs(
                snapshot.downstream_api_keys.iter().map(|row| row.id),
                "api_key",
            ),
        }
    }
}

fn refs(ids: impl IntoIterator<Item = i64>, kind: &str) -> HashMap<i64, String> {
    ids.into_iter()
        .enumerate()
        .map(|(index, id)| (id, format!("{kind}:{:08}", index + 1)))
        .collect()
}

fn reference(map: &HashMap<i64, String>, id: i64) -> Result<String, PortableConfigExportError> {
    map.get(&id)
        .cloned()
        .ok_or(PortableConfigExportError::DomainValue)
}

fn build_manifest(
    snapshot: &PortableConfigSnapshot,
    encryption: &SecretEncryptionService,
    exported_at: i64,
) -> Result<V2Manifest, PortableConfigExportError> {
    let refs = RefMaps::new(snapshot);
    let mut credentials = HashMap::<i64, Vec<V2ProviderCredentialResource>>::new();
    for row in &snapshot.provider_credentials {
        credentials
            .entry(row.provider_id)
            .or_default()
            .push(provider_credential(row, &refs, encryption)?);
    }

    let providers = snapshot
        .providers
        .iter()
        .map(|provider| {
            let sources = snapshot
                .sources
                .iter()
                .filter(|source| source.provider_id == provider.id)
                .map(|source| {
                    Ok(V2SourceResource {
                        source_ref: reference(&refs.sources, source.id)?,
                        wire_family: enum_value(&source.wire_family)?,
                        profile_type: enum_value(&source.profile_type)?,
                        reported_cost_profile: enum_value(&source.reported_cost_profile)?,
                        base_url: source.base_url.clone(),
                        use_proxy: source.use_proxy,
                        chat_completions_enabled: source.chat_completions_enabled,
                        chat_completions_path_override: source
                            .chat_completions_path_override
                            .clone(),
                        embeddings_enabled: source.embeddings_enabled,
                        embeddings_path_override: source.embeddings_path_override.clone(),
                        rerank_enabled: source.rerank_enabled,
                        rerank_path_override: source.rerank_path_override.clone(),
                        is_enabled: source.is_enabled,
                    })
                })
                .collect::<Result<Vec<_>, PortableConfigExportError>>()?;
            Ok(V2ProviderResource {
                provider_ref: reference(&refs.providers, provider.id)?,
                provider_key: provider.provider_key.clone(),
                name: provider.name.clone(),
                is_enabled: provider.is_enabled,
                credential_selection_mode: enum_value(&provider.credential_selection_mode)?,
                default_source_ref: provider
                    .default_source_id
                    .map(|id| reference(&refs.sources, id))
                    .transpose()?,
                balance_query_config: provider.balance_query_config.as_ref().map(|config| {
                    V2ProviderBalanceQueryConfig {
                        url: config.url.clone(),
                        auth_type: match config.auth_type {
                            cyder_domain::provider::balance::ProviderBalanceAuthType::BearerApiKey => {
                                V2ProviderBalanceAuthType::BearerApiKey
                            }
                            cyder_domain::provider::balance::ProviderBalanceAuthType::AnthropicApiKey => {
                                V2ProviderBalanceAuthType::AnthropicApiKey
                            }
                            cyder_domain::provider::balance::ProviderBalanceAuthType::GeminiApiKey => {
                                V2ProviderBalanceAuthType::GeminiApiKey
                            }
                            cyder_domain::provider::balance::ProviderBalanceAuthType::VertexOauth => {
                                V2ProviderBalanceAuthType::VertexOauth
                            }
                        },
                        currency: config.currency.as_str().to_string(),
                        use_proxy: config.use_proxy,
                        expression: config.expression.clone(),
                    }
                }),
                sources,
                credentials: credentials.remove(&provider.id).unwrap_or_default(),
            })
        })
        .collect::<Result<Vec<_>, PortableConfigExportError>>()?;
    if !credentials.is_empty() {
        return Err(PortableConfigExportError::DomainValue);
    }

    let physical_models = snapshot
        .physical_models
        .iter()
        .map(|model| {
            let source_bindings = snapshot
                .source_bindings
                .iter()
                .filter(|binding| binding.model_id == model.id)
                .map(|binding| {
                    Ok(V2SourceBinding {
                        source_ref: reference(&refs.sources, binding.source_id)?,
                        is_default: binding.is_default,
                    })
                })
                .collect::<Result<Vec<_>, PortableConfigExportError>>()?;
            Ok(V2PhysicalModelResource {
                model_ref: reference(&refs.models, model.id)?,
                provider_ref: reference(&refs.providers, model.provider_id)?,
                public_name: model.public_name.clone(),
                upstream_model_name: model.upstream_model_name.clone(),
                model_kind: enum_value(&model.model_kind)?,
                source_selection_mode: enum_value(&model.source_selection_mode)?,
                billing_mode: enum_value(&model.billing_mode)?,
                current_rate_card_ref: model
                    .current_rate_card_id
                    .map(|id| reference(&refs.rate_cards, id))
                    .transpose()?,
                is_enabled: model.is_enabled,
                direct_access_enabled: model.direct_access_enabled,
                source_bindings,
            })
        })
        .collect::<Result<Vec<_>, PortableConfigExportError>>()?;

    let logical_models = snapshot
        .logical_models
        .iter()
        .map(|model| {
            Ok(V2LogicalModelResource {
                logical_model_ref: reference(&refs.logical_models, model.id)?,
                public_name: model.public_name.clone(),
                description: model.description.clone(),
                model_kind: enum_value(&model.model_kind)?,
                target_model_ref: reference(&refs.models, model.target_model_id)?,
                is_enabled: model.is_enabled,
            })
        })
        .collect::<Result<Vec<_>, PortableConfigExportError>>()?;

    let variants = snapshot
        .patch_variants
        .iter()
        .map(|variant| {
            if variant.rules_schema_version != 1 {
                return Err(PortableConfigExportError::DomainValue);
            }
            let payload = RequestPatchRulesPayload::decode(
                &variant.rules_payload,
                ContentDigest::try_from_slice(&variant.payload_hash)
                    .map_err(|_| PortableConfigExportError::DomainValue)?,
            )
            .map_err(|_| PortableConfigExportError::DomainValue)?;
            let rules = payload
                .rules()
                .iter()
                .map(map_patch_rule)
                .collect::<Result<Vec<_>, _>>()?;
            Ok(V2PatchVariantResource {
                variant_ref: reference(&refs.patches, variant.id)?,
                source_ref: reference(&refs.sources, variant.source_id)?,
                model_ref: variant
                    .model_id
                    .map(|id| reference(&refs.models, id))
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
        .map(|card| {
            let kind = model_kind(&card.model_kind)?;
            let versions = snapshot
                .rate_versions
                .iter()
                .filter(|version| version.rate_card_id == card.id)
                .map(|version| {
                    if version.pricing_schema_version != 1 {
                        return Err(PortableConfigExportError::DomainValue);
                    }
                    let pricing = ValidatedPricingPayloadV1::decode(
                        kind,
                        &version.pricing_payload,
                        ContentDigest::try_from_slice(&version.payload_hash)
                            .map_err(|_| PortableConfigExportError::DomainValue)?,
                    )
                    .map_err(|_| PortableConfigExportError::DomainValue)?;
                    Ok(V2RateCardVersionResource {
                        version_ref: reference(&refs.rate_versions, version.id)?,
                        effective_from: version.effective_from,
                        pricing: map_pricing_payload(pricing.payload()),
                    })
                })
                .collect::<Result<Vec<_>, PortableConfigExportError>>()?;
            Ok(V2RateCardResource {
                rate_card_ref: reference(&refs.rate_cards, card.id)?,
                name_key: card.name_key.clone(),
                name: card.name.clone(),
                description: card.description.clone(),
                model_kind: enum_value(&card.model_kind)?,
                currency_code: enum_value(&card.currency_code)?,
                archived: card.archived_at.is_some(),
                versions,
            })
        })
        .collect::<Result<Vec<_>, PortableConfigExportError>>()?;

    let pricing_adjustments = snapshot
        .pricing_adjustments
        .iter()
        .map(|adjustment| {
            Ok(V2PricingAdjustmentResource {
                adjustment_ref: reference(&refs.adjustments, adjustment.id)?,
                model_ref: reference(&refs.models, adjustment.model_id)?,
                name: adjustment.name.clone(),
                description: adjustment.description.clone(),
                factor_ppm: adjustment.factor_ppm,
                starts_at: adjustment.starts_at,
                ends_at: adjustment.ends_at,
                stopped_at: adjustment.stopped_at,
            })
        })
        .collect::<Result<Vec<_>, PortableConfigExportError>>()?;
    let api_keys = snapshot
        .downstream_api_keys
        .iter()
        .map(|key| downstream_key(key, &refs, encryption))
        .collect::<Result<Vec<_>, _>>()?;

    Ok(V2Manifest::new(
        Uuid::new_v4().to_string(),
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
                variants,
            },
            cost_configuration: V2CostConfigurationModule {
                schema_version: MODULE_SCHEMA_VERSION,
                rate_cards,
                pricing_adjustments,
            },
            downstream_api_key: V2DownstreamApiKeyModule {
                schema_version: MODULE_SCHEMA_VERSION,
                api_keys,
            },
        },
    ))
}

fn provider_credential(
    row: &ProviderCredentialSnapshot,
    refs: &RefMaps,
    encryption: &SecretEncryptionService,
) -> Result<V2ProviderCredentialResource, PortableConfigExportError> {
    let StoredProviderSecretEnvelopeState::Complete(stored) = &row.secret else {
        return Err(PortableConfigExportError::ProviderSecretUnavailable);
    };
    let encrypted = EncryptedSecret::from_stored_envelope(stored.secret().clone())
        .map_err(|_| PortableConfigExportError::ProviderSecretUnavailable)?;
    let plaintext = encryption
        .decrypt_current(SecretDomain::ProviderApiKey(row.id), &encrypted)
        .map_err(|_| PortableConfigExportError::ProviderSecretUnavailable)?;
    let expected = encryption
        .provider_secret_fingerprint(row.provider_id, &plaintext)
        .map_err(|_| PortableConfigExportError::ProviderSecretUnavailable)?;
    if expected.as_str() != stored.hmac() {
        return Err(PortableConfigExportError::ProviderSecretUnavailable);
    }
    Ok(V2ProviderCredentialResource {
        credential_ref: reference(&refs.credentials, row.id)?,
        description: row.description.clone(),
        key_prefix: row.key_prefix.clone(),
        key_last4: row.key_last4.clone(),
        secret: V2Secret::new(plaintext.to_unprotected_string()),
        is_enabled: row.is_enabled,
    })
}

fn downstream_key(
    row: &DownstreamApiKeySnapshot,
    refs: &RefMaps,
    encryption: &SecretEncryptionService,
) -> Result<V2DownstreamApiKeyResource, PortableConfigExportError> {
    let credential = match &row.secret {
        StoredSecretEnvelopeState::Absent => V2DownstreamCredential::Sha256VerifierV1 {
            digest_hex: V2VerifierDigest::try_new(row.api_key_hash.clone())
                .map_err(|_| PortableConfigExportError::DomainValue)?,
            key_prefix: row.key_prefix.clone(),
            key_last4: row.key_last4.clone(),
        },
        StoredSecretEnvelopeState::Complete(stored) => {
            let encrypted = EncryptedSecret::from_stored_envelope(stored.clone())
                .map_err(|_| PortableConfigExportError::ProviderSecretUnavailable)?;
            let plaintext = encryption
                .decrypt_current(SecretDomain::DownstreamApiKey(row.id), &encrypted)
                .map_err(|_| PortableConfigExportError::ProviderSecretUnavailable)?;
            V2DownstreamCredential::PlaintextSecret {
                secret: V2Secret::new(plaintext.to_unprotected_string()),
            }
        }
        StoredSecretEnvelopeState::Incomplete => {
            return Err(PortableConfigExportError::ProviderSecretUnavailable);
        }
    };
    Ok(V2DownstreamApiKeyResource {
        api_key_ref: reference(&refs.api_keys, row.id)?,
        name: row.name.clone(),
        description: row.description.clone(),
        expires_at: row.expires_at,
        account_currency: enum_value(&row.account_currency)?,
        credential,
    })
}

fn map_patch_rule(
    rule: &RequestPatchRulePayloadV1,
) -> Result<V2PatchRuleResource, PortableConfigExportError> {
    Ok(match rule {
        RequestPatchRulePayloadV1::Set {
            placement,
            target,
            value_json,
            description,
            ..
        } => V2PatchRuleResource {
            placement: enum_value(&enum_text(placement)?)?,
            target: target.clone(),
            operation: V2RequestPatchOperation::Set,
            value_json: Some(Some(
                V2PatchValue::try_from_value(value_json.clone())
                    .map_err(|_| PortableConfigExportError::DomainValue)?,
            )),
            description: description.clone(),
        },
        RequestPatchRulePayloadV1::Remove {
            placement,
            target,
            description,
            ..
        } => V2PatchRuleResource {
            placement: enum_value(&enum_text(placement)?)?,
            target: target.clone(),
            operation: V2RequestPatchOperation::Remove,
            value_json: None,
            description: description.clone(),
        },
    })
}

fn map_pricing_payload(pricing: &PricingPayloadV1) -> V2PricingPayload {
    V2PricingPayload {
        standard: pricing.standard.as_ref().map(map_price_profile),
        scheduled: pricing.scheduled.as_ref().map(map_scheduled_pricing),
    }
}

fn map_scheduled_pricing(pricing: &ScheduledPricingV1) -> V2ScheduledPricing {
    V2ScheduledPricing {
        default_profile: map_price_profile(&pricing.default_profile),
        alternate_profile: map_price_profile(&pricing.alternate_profile),
        timezone: pricing.timezone.clone(),
        windows: pricing.windows.iter().map(map_schedule_window).collect(),
    }
}

fn map_price_profile(profile: &PriceProfileV1) -> V2PriceProfile {
    V2PriceProfile {
        base: map_price_band(&profile.base),
        tiers: profile.tiers.iter().map(map_price_band).collect(),
    }
}

fn map_price_band(band: &PriceBandV1) -> V2PriceBand {
    V2PriceBand {
        min_total_input_tokens: band.min_total_input_tokens,
        items: band.items.iter().map(map_price_item).collect(),
    }
}

fn map_price_item(item: &PriceItemV1) -> V2PriceItem {
    V2PriceItem {
        meter: match item.meter {
            UsageMeter::TokenUncachedInput => V2UsageMeter::TokenUncachedInput,
            UsageMeter::TokenCacheWrite => V2UsageMeter::TokenCacheWrite,
            UsageMeter::TokenCacheRead => V2UsageMeter::TokenCacheRead,
            UsageMeter::TokenOutput => V2UsageMeter::TokenOutput,
            UsageMeter::RequestCount => V2UsageMeter::RequestCount,
            UsageMeter::ImageInputCount => V2UsageMeter::ImageInputCount,
            UsageMeter::ImageOutputCount => V2UsageMeter::ImageOutputCount,
        },
        amount_picos: item.amount_picos,
        pricing_quantity: item.pricing_quantity,
        charge_trigger: item.charge_trigger.map(|trigger| match trigger {
            ChargeTrigger::UpstreamSuccess => V2ChargeTrigger::UpstreamSuccess,
            ChargeTrigger::UpstreamDispatched => V2ChargeTrigger::UpstreamDispatched,
        }),
    }
}

fn map_schedule_window(window: &ScheduleWindowV1) -> V2ScheduleWindow {
    V2ScheduleWindow {
        day_selector: match &window.day_selector {
            DaySelectorV1::EveryDay => V2DaySelector::EveryDay,
            DaySelectorV1::Weekdays => V2DaySelector::Weekdays,
            DaySelectorV1::Weekends => V2DaySelector::Weekends,
            DaySelectorV1::ExplicitDays { weekdays } => V2DaySelector::ExplicitDays {
                weekdays: weekdays.clone(),
            },
        },
        start_minute: window.start_minute,
        end_minute: window.end_minute,
    }
}

fn enum_text(value: &impl serde::Serialize) -> Result<String, PortableConfigExportError> {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .ok_or(PortableConfigExportError::DomainValue)
}

fn enum_value<T: DeserializeOwned>(value: &str) -> Result<T, PortableConfigExportError> {
    serde_json::from_value(serde_json::Value::String(value.to_string()))
        .map_err(|_| PortableConfigExportError::DomainValue)
}

fn model_kind(value: &str) -> Result<ModelKind, PortableConfigExportError> {
    match value {
        "CHAT" => Ok(ModelKind::Chat),
        "EMBEDDING" => Ok(ModelKind::Embedding),
        "RERANK" => Ok(ModelKind::Rerank),
        _ => Err(PortableConfigExportError::DomainValue),
    }
}

fn counts(manifest: &V2Manifest) -> Result<SnapshotExportCounts, PortableConfigExportError> {
    let mut output = SnapshotExportCounts {
        providers: count(manifest.modules.provider_connectivity.providers.len())?,
        sources: 0,
        provider_credentials: 0,
        physical_models: count(manifest.modules.physical_model.physical_models.len())?,
        source_bindings: 0,
        logical_models: count(manifest.modules.logical_model.logical_models.len())?,
        patch_variants: count(manifest.modules.request_patch.variants.len())?,
        patch_rules: 0,
        rate_cards: count(manifest.modules.cost_configuration.rate_cards.len())?,
        rate_versions: 0,
        price_bands: 0,
        price_items: 0,
        time_windows: 0,
        model_rate_card_bindings: 0,
        pricing_adjustments: count(
            manifest
                .modules
                .cost_configuration
                .pricing_adjustments
                .len(),
        )?,
        api_keys: count(manifest.modules.downstream_api_key.api_keys.len())?,
    };
    for provider in &manifest.modules.provider_connectivity.providers {
        add(&mut output.sources, provider.sources.len())?;
        add(&mut output.provider_credentials, provider.credentials.len())?;
    }
    for model in &manifest.modules.physical_model.physical_models {
        add(&mut output.source_bindings, model.source_bindings.len())?;
        if model.current_rate_card_ref.is_some() {
            add(&mut output.model_rate_card_bindings, 1)?;
        }
    }
    for variant in &manifest.modules.request_patch.variants {
        add(&mut output.patch_rules, variant.rules.len())?;
    }
    for card in &manifest.modules.cost_configuration.rate_cards {
        add(&mut output.rate_versions, card.versions.len())?;
        for version in &card.versions {
            for profile in
                version
                    .pricing
                    .standard
                    .iter()
                    .chain(version.pricing.scheduled.iter().flat_map(|scheduled| {
                        [&scheduled.default_profile, &scheduled.alternate_profile]
                    }))
            {
                add(&mut output.price_bands, 1 + profile.tiers.len())?;
                add(&mut output.price_items, profile.base.items.len())?;
                for tier in &profile.tiers {
                    add(&mut output.price_items, tier.items.len())?;
                }
            }
            if let Some(scheduled) = &version.pricing.scheduled {
                add(&mut output.time_windows, scheduled.windows.len())?;
            }
        }
    }
    Ok(output)
}

fn count(value: usize) -> Result<u64, PortableConfigExportError> {
    u64::try_from(value).map_err(|_| PortableConfigExportError::CountOverflow)
}

fn add(target: &mut u64, value: usize) -> Result<(), PortableConfigExportError> {
    *target = target
        .checked_add(count(value)?)
        .ok_or(PortableConfigExportError::CountOverflow)?;
    Ok(())
}
