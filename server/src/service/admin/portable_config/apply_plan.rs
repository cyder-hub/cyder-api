//! Build a fresh-ID terminal persistence graph from the common V2 import plan.

use std::collections::{BTreeMap, BTreeSet};

use cyder_database::portable_config::{
    CONFIGURATION_REGISTRY_TABLES, ConfigurationEligibilitySnapshot, PortableConfigApplyApiKey,
    PortableConfigApplyCreditAccount, PortableConfigApplyGraph, PortableConfigApplyLogicalModel,
    PortableConfigApplyPatchVariant, PortableConfigApplyPhysicalModel,
    PortableConfigApplyPricingAdjustment, PortableConfigApplyProvider,
    PortableConfigApplyProviderCredential, PortableConfigApplyRateCard,
    PortableConfigApplyRateVersion, PortableConfigApplySource, PortableConfigApplySourceBinding,
};
use cyder_domain::{
    api_key::hash_api_key,
    cost::rate_card::{
        ChargeTrigger, CurrencyCode, DaySelectorV1, PriceBandV1, PriceItemV1, PriceProfileV1,
        PricingPayloadV1, ScheduleWindowV1, ScheduledPricingV1, ValidatedPricingPayloadV1,
    },
    credit::AccountCurrency,
    enums::{ModelKind, RequestPatchOperation, RequestPatchPlacement},
    id::IdGenerator,
    portable_config::{
        SafeInsertSummary, V2AccountCurrency, V2ChargeTrigger, V2DaySelector,
        V2DownstreamCredential, V2Manifest, V2ModelKind, V2PriceBand, V2PriceItem, V2PriceProfile,
        V2PricingPayload, V2ProviderBalanceAuthType, V2ProviderBalanceQueryConfig,
        V2RequestPatchOperation, V2RequestPatchPlacement, V2ScheduleWindow, V2ScheduledPricing,
        V2UsageMeter,
    },
    provider::balance::{ProviderBalanceAuthType, ProviderBalanceQueryConfig},
    request_patch::{RequestPatchRuleInput, RequestPatchRulesPayload},
    usage::UsageMeter,
};
use thiserror::Error;

use crate::service::{
    admin::provider::secret_mask_parts,
    secret_encryption::{SecretDomain, SecretEncryptionService, SensitiveSecret},
};

use super::{PortableConfigPlan, PortableConfigPlannerError};

#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum PortableConfigApplyPlanError {
    #[error("portable config apply time is invalid")]
    InvalidApplyTime,
    #[error("portable config target identity allocation failed")]
    IdAllocation,
    #[error("portable config target secret encryption is unavailable")]
    SecretUnavailable,
    #[error("portable config apply graph is invalid")]
    GraphInvalid,
    #[error("portable config apply graph contains invalid JSON")]
    JsonInvalid,
    #[error("portable config target state changed")]
    TargetChanged,
}

impl From<PortableConfigPlannerError> for PortableConfigApplyPlanError {
    fn from(_: PortableConfigPlannerError) -> Self {
        Self::GraphInvalid
    }
}

pub(crate) fn build_apply_graph(
    plan: PortableConfigPlan,
    target: &ConfigurationEligibilitySnapshot,
    secret_encryption: &SecretEncryptionService,
    id_generator: &IdGenerator,
    apply_now: i64,
) -> Result<PortableConfigApplyGraph, PortableConfigApplyPlanError> {
    if !valid_timestamp(apply_now) {
        return Err(PortableConfigApplyPlanError::InvalidApplyTime);
    }
    if !target.is_clean() {
        return Err(PortableConfigApplyPlanError::TargetChanged);
    }

    let package_digest = plan.package_digest().to_string();
    let source_resource_schema_version = 2;
    let source_module_summary = plan.safe_projection().modules.clone();
    let skipped_expired = plan.safe_projection().key_plan.skipped_expired;
    let manifest = plan.into_manifest();
    let manifest_id = manifest.manifest_id.clone();
    let exported_at = manifest.exported_at;

    let mut ids = FreshIds::new(id_generator);
    let mut provider_ids = BTreeMap::new();
    let mut provider_version_ids = BTreeMap::new();
    let mut source_ids = BTreeMap::new();
    let mut source_version_ids = BTreeMap::new();
    let mut model_ids = BTreeMap::new();
    let mut model_version_ids = BTreeMap::new();
    let mut rate_card_ids = BTreeMap::new();

    for provider in &manifest.modules.provider_connectivity.providers {
        insert_ref(&mut provider_ids, &provider.provider_ref, ids.next()?)?;
        insert_ref(
            &mut provider_version_ids,
            &provider.provider_ref,
            ids.next()?,
        )?;
        for source in &provider.sources {
            insert_ref(&mut source_ids, &source.source_ref, ids.next()?)?;
            insert_ref(&mut source_version_ids, &source.source_ref, ids.next()?)?;
        }
    }
    for card in &manifest.modules.cost_configuration.rate_cards {
        insert_ref(&mut rate_card_ids, &card.rate_card_ref, ids.next()?)?;
    }
    for model in &manifest.modules.physical_model.physical_models {
        insert_ref(&mut model_ids, &model.model_ref, ids.next()?)?;
        insert_ref(&mut model_version_ids, &model.model_ref, ids.next()?)?;
    }

    let providers = build_providers(
        &manifest,
        &provider_ids,
        &provider_version_ids,
        &source_ids,
        apply_now,
    )?;
    let (sources, provider_credentials) = build_provider_children(
        &manifest,
        &provider_ids,
        &source_ids,
        &source_version_ids,
        &mut ids,
        secret_encryption,
        apply_now,
    )?;
    let (rate_cards, rate_versions) =
        build_rate_cards(&manifest, &rate_card_ids, &mut ids, apply_now)?;
    let (physical_models, source_bindings) = build_physical_models(
        &manifest,
        &provider_ids,
        &source_ids,
        &model_ids,
        &model_version_ids,
        &rate_card_ids,
        apply_now,
    )?;
    let logical_models = build_logical_models(&manifest, &model_ids, &mut ids, apply_now)?;
    let patch_variants =
        build_patch_variants(&manifest, &source_ids, &model_ids, &mut ids, apply_now)?;
    let pricing_adjustments =
        build_pricing_adjustments(&manifest, &model_ids, &mut ids, apply_now)?;
    let (api_keys, skipped_existing) =
        build_api_keys(&manifest, target, &mut ids, secret_encryption, apply_now)?;

    let pricing_counts = embedded_pricing_counts(&manifest);
    let patch_rule_count = patch_variants.iter().map(|row| row.rule_count).sum();
    let counts = SafeInsertSummary {
        providers: count(providers.len())?,
        sources: count(sources.len())?,
        provider_credentials: count(provider_credentials.len())?,
        physical_models: count(physical_models.len())?,
        source_bindings: count(source_bindings.len())?,
        logical_models: count(logical_models.len())?,
        patch_variants: count(patch_variants.len())?,
        patch_rules: patch_rule_count,
        rate_cards: count(rate_cards.len())?,
        rate_versions: count(rate_versions.len())?,
        price_bands: pricing_counts.0,
        price_items: pricing_counts.1,
        time_windows: pricing_counts.2,
        model_rate_card_bindings: physical_models
            .iter()
            .filter(|model| model.current_rate_card_id.is_some())
            .count() as u64,
        pricing_adjustments: count(pricing_adjustments.len())?,
        api_keys: count(api_keys.len())?,
        skipped_existing,
        skipped_expired,
    };
    let graph = PortableConfigApplyGraph {
        manifest_id,
        package_digest,
        source_resource_schema_version,
        exported_at,
        apply_now,
        providers,
        provider_credentials,
        sources,
        physical_models,
        source_bindings,
        logical_models,
        patch_variants,
        rate_cards,
        rate_versions,
        pricing_adjustments,
        api_keys,
        target_configuration_tables: target
            .tables
            .iter()
            .map(|table| (table.table.clone(), table.count))
            .collect(),
        target_key_verifiers: target.key_verifiers.clone(),
        counts,
        source_module_summary,
    };
    validate_graph(&graph)?;
    Ok(graph)
}

fn build_providers(
    manifest: &V2Manifest,
    provider_ids: &BTreeMap<String, i64>,
    provider_version_ids: &BTreeMap<String, i64>,
    source_ids: &BTreeMap<String, i64>,
    now: i64,
) -> Result<Vec<PortableConfigApplyProvider>, PortableConfigApplyPlanError> {
    manifest
        .modules
        .provider_connectivity
        .providers
        .iter()
        .map(|provider| {
            Ok(PortableConfigApplyProvider {
                id: lookup(provider_ids, &provider.provider_ref)?,
                version_id: lookup(provider_version_ids, &provider.provider_ref)?,
                provider_key: provider.provider_key.clone(),
                name: provider.name.clone(),
                is_enabled: provider.is_enabled,
                credential_selection_mode: enum_name(&provider.credential_selection_mode)?,
                default_source_id: provider
                    .default_source_ref
                    .as_deref()
                    .map(|reference| lookup(source_ids, reference))
                    .transpose()?,
                balance_query_config_json: provider
                    .balance_query_config
                    .as_ref()
                    .map(serialize_provider_balance_query_config)
                    .transpose()?,
                created_at: now,
            })
        })
        .collect()
}

fn serialize_provider_balance_query_config(
    config: &V2ProviderBalanceQueryConfig,
) -> Result<String, PortableConfigApplyPlanError> {
    let config = ProviderBalanceQueryConfig {
        url: config.url.clone(),
        auth_type: match config.auth_type {
            V2ProviderBalanceAuthType::BearerApiKey => ProviderBalanceAuthType::BearerApiKey,
            V2ProviderBalanceAuthType::AnthropicApiKey => ProviderBalanceAuthType::AnthropicApiKey,
            V2ProviderBalanceAuthType::GeminiApiKey => ProviderBalanceAuthType::GeminiApiKey,
            V2ProviderBalanceAuthType::VertexOauth => ProviderBalanceAuthType::VertexOauth,
        },
        currency: CurrencyCode::parse(&config.currency)
            .map_err(|_| PortableConfigApplyPlanError::GraphInvalid)?,
        use_proxy: config.use_proxy,
        expression: config.expression.clone(),
    };
    config
        .validate()
        .map_err(|_| PortableConfigApplyPlanError::GraphInvalid)?;
    serde_json::to_string(&config).map_err(|_| PortableConfigApplyPlanError::JsonInvalid)
}

#[allow(clippy::too_many_arguments)]
fn build_provider_children(
    manifest: &V2Manifest,
    provider_ids: &BTreeMap<String, i64>,
    source_ids: &BTreeMap<String, i64>,
    source_version_ids: &BTreeMap<String, i64>,
    ids: &mut FreshIds<'_>,
    encryption: &SecretEncryptionService,
    now: i64,
) -> Result<
    (
        Vec<PortableConfigApplySource>,
        Vec<PortableConfigApplyProviderCredential>,
    ),
    PortableConfigApplyPlanError,
> {
    let mut sources = Vec::new();
    let mut credentials = Vec::new();
    for provider in &manifest.modules.provider_connectivity.providers {
        let provider_id = lookup(provider_ids, &provider.provider_ref)?;
        for source in &provider.sources {
            sources.push(PortableConfigApplySource {
                id: lookup(source_ids, &source.source_ref)?,
                provider_id,
                version_id: lookup(source_version_ids, &source.source_ref)?,
                wire_family: enum_name(&source.wire_family)?,
                profile_type: enum_name(&source.profile_type)?,
                reported_cost_profile: enum_name(&source.reported_cost_profile)?,
                base_url: source.base_url.clone(),
                use_proxy: source.use_proxy,
                chat_completions_enabled: source.chat_completions_enabled,
                chat_completions_path_override: source.chat_completions_path_override.clone(),
                embeddings_enabled: source.embeddings_enabled,
                embeddings_path_override: source.embeddings_path_override.clone(),
                rerank_enabled: source.rerank_enabled,
                rerank_path_override: source.rerank_path_override.clone(),
                is_enabled: source.is_enabled,
                created_at: now,
            });
        }
        for credential in &provider.credentials {
            let id = ids.next()?;
            let plaintext = SensitiveSecret::new(credential.secret.as_str().to_string());
            let encrypted = encryption
                .encrypt_current(SecretDomain::ProviderApiKey(id), &plaintext)
                .map_err(|_| PortableConfigApplyPlanError::SecretUnavailable)?;
            let hmac = encryption
                .provider_secret_fingerprint(provider_id, &plaintext)
                .map_err(|_| PortableConfigApplyPlanError::SecretUnavailable)?;
            let (key_prefix, key_last4) = secret_mask_parts(plaintext.expose());
            credentials.push(PortableConfigApplyProviderCredential {
                id,
                provider_id,
                description: credential.description.clone(),
                key_prefix,
                key_last4,
                encrypted_secret: encrypted.to_stored_envelope(),
                secret_hmac: hmac.as_str().to_string(),
                is_enabled: credential.is_enabled,
                created_at: now,
            });
        }
    }
    Ok((sources, credentials))
}

fn build_rate_cards(
    manifest: &V2Manifest,
    rate_card_ids: &BTreeMap<String, i64>,
    ids: &mut FreshIds<'_>,
    now: i64,
) -> Result<
    (
        Vec<PortableConfigApplyRateCard>,
        Vec<PortableConfigApplyRateVersion>,
    ),
    PortableConfigApplyPlanError,
> {
    let mut cards = Vec::new();
    let mut versions = Vec::new();
    for card in &manifest.modules.cost_configuration.rate_cards {
        let card_id = lookup(rate_card_ids, &card.rate_card_ref)?;
        let model_kind = map_model_kind(card.model_kind);
        cards.push(PortableConfigApplyRateCard {
            id: card_id,
            name_key: card.name_key.clone(),
            name: card.name.clone(),
            description: card.description.clone(),
            model_kind: enum_name(&card.model_kind)?,
            currency_code: enum_name(&card.currency_code)?,
            archived_at: card.archived.then_some(now),
            created_at: now,
        });
        for (index, version) in card.versions.iter().enumerate() {
            let current = map_pricing_payload(&version.pricing);
            let current = ValidatedPricingPayloadV1::try_new(model_kind, current)
                .map_err(|_| PortableConfigApplyPlanError::GraphInvalid)?;
            versions.push(PortableConfigApplyRateVersion {
                id: ids.next()?,
                rate_card_id: card_id,
                version_no: i64::try_from(index + 1)
                    .map_err(|_| PortableConfigApplyPlanError::GraphInvalid)?,
                effective_from: version.effective_from,
                pricing_schema_version: 1,
                pricing_payload: current.canonical().to_string(),
                payload_hash: *current.digest().as_bytes(),
                created_at: now.min(version.effective_from),
            });
        }
    }
    Ok((cards, versions))
}

#[allow(clippy::too_many_arguments)]
fn build_physical_models(
    manifest: &V2Manifest,
    provider_ids: &BTreeMap<String, i64>,
    source_ids: &BTreeMap<String, i64>,
    model_ids: &BTreeMap<String, i64>,
    model_version_ids: &BTreeMap<String, i64>,
    rate_card_ids: &BTreeMap<String, i64>,
    now: i64,
) -> Result<
    (
        Vec<PortableConfigApplyPhysicalModel>,
        Vec<PortableConfigApplySourceBinding>,
    ),
    PortableConfigApplyPlanError,
> {
    let mut models = Vec::new();
    let mut bindings = Vec::new();
    for model in &manifest.modules.physical_model.physical_models {
        let provider_id = lookup(provider_ids, &model.provider_ref)?;
        let version_id = lookup(model_version_ids, &model.model_ref)?;
        models.push(PortableConfigApplyPhysicalModel {
            id: lookup(model_ids, &model.model_ref)?,
            provider_id,
            version_id,
            public_name: model.public_name.clone(),
            upstream_model_name: model.upstream_model_name.clone(),
            model_kind: enum_name(&model.model_kind)?,
            source_selection_mode: enum_name(&model.source_selection_mode)?,
            billing_mode: enum_name(&model.billing_mode)?,
            current_rate_card_id: model
                .current_rate_card_ref
                .as_deref()
                .map(|reference| lookup(rate_card_ids, reference))
                .transpose()?,
            is_enabled: model.is_enabled,
            direct_access_enabled: model.direct_access_enabled,
            created_at: now,
        });
        for binding in &model.source_bindings {
            bindings.push(PortableConfigApplySourceBinding {
                model_version_id: version_id,
                provider_id,
                source_id: lookup(source_ids, &binding.source_ref)?,
                is_default: binding.is_default,
            });
        }
    }
    Ok((models, bindings))
}

fn build_logical_models(
    manifest: &V2Manifest,
    model_ids: &BTreeMap<String, i64>,
    ids: &mut FreshIds<'_>,
    now: i64,
) -> Result<Vec<PortableConfigApplyLogicalModel>, PortableConfigApplyPlanError> {
    manifest
        .modules
        .logical_model
        .logical_models
        .iter()
        .map(|logical| {
            Ok(PortableConfigApplyLogicalModel {
                id: ids.next()?,
                version_id: ids.next()?,
                public_name: logical.public_name.clone(),
                description: logical.description.clone(),
                model_kind: enum_name(&logical.model_kind)?,
                target_model_id: lookup(model_ids, &logical.target_model_ref)?,
                is_enabled: logical.is_enabled,
                created_at: now,
            })
        })
        .collect()
}

fn build_patch_variants(
    manifest: &V2Manifest,
    source_ids: &BTreeMap<String, i64>,
    model_ids: &BTreeMap<String, i64>,
    ids: &mut FreshIds<'_>,
    now: i64,
) -> Result<Vec<PortableConfigApplyPatchVariant>, PortableConfigApplyPlanError> {
    manifest
        .modules
        .request_patch
        .variants
        .iter()
        .map(|variant| {
            let inputs = variant
                .rules
                .iter()
                .map(|rule| {
                    Ok(RequestPatchRuleInput {
                        placement: match rule.placement {
                            V2RequestPatchPlacement::Header => RequestPatchPlacement::Header,
                            V2RequestPatchPlacement::Query => RequestPatchPlacement::Query,
                            V2RequestPatchPlacement::Body => RequestPatchPlacement::Body,
                        },
                        target: rule.target.clone(),
                        operation: match rule.operation {
                            V2RequestPatchOperation::Set => RequestPatchOperation::Set,
                            V2RequestPatchOperation::Remove => RequestPatchOperation::Remove,
                        },
                        value_json: match &rule.value_json {
                            None => None,
                            Some(None) => Some(None),
                            Some(Some(value)) => Some(Some(
                                value
                                    .to_value()
                                    .map_err(|_| PortableConfigApplyPlanError::JsonInvalid)?,
                            )),
                        },
                        description: rule.description.clone(),
                    })
                })
                .collect::<Result<Vec<_>, PortableConfigApplyPlanError>>()?;
            let payload = RequestPatchRulesPayload::from_inputs(&inputs)
                .map_err(|_| PortableConfigApplyPlanError::GraphInvalid)?;
            Ok(PortableConfigApplyPatchVariant {
                id: ids.next()?,
                version_id: ids.next()?,
                source_id: lookup(source_ids, &variant.source_ref)?,
                model_id: variant
                    .model_ref
                    .as_deref()
                    .map(|reference| lookup(model_ids, reference))
                    .transpose()?,
                suffix: variant.suffix.clone(),
                is_enabled: variant.is_enabled,
                expose_in_models: variant.expose_in_models,
                rules_schema_version: 1,
                rules_payload: payload.canonical().to_string(),
                payload_hash: *payload.digest().as_bytes(),
                rule_count: payload.rules().len() as u64,
                created_at: now,
            })
        })
        .collect()
}

fn build_pricing_adjustments(
    manifest: &V2Manifest,
    model_ids: &BTreeMap<String, i64>,
    ids: &mut FreshIds<'_>,
    now: i64,
) -> Result<Vec<PortableConfigApplyPricingAdjustment>, PortableConfigApplyPlanError> {
    manifest
        .modules
        .cost_configuration
        .pricing_adjustments
        .iter()
        .map(|adjustment| {
            Ok(PortableConfigApplyPricingAdjustment {
                id: ids.next()?,
                model_id: lookup(model_ids, &adjustment.model_ref)?,
                name: adjustment.name.clone(),
                description: adjustment.description.clone(),
                factor_ppm: adjustment.factor_ppm,
                starts_at: adjustment.starts_at,
                ends_at: adjustment.ends_at,
                stopped_at: adjustment.stopped_at,
                created_at: now.min(adjustment.starts_at),
            })
        })
        .collect()
}

fn build_api_keys(
    manifest: &V2Manifest,
    target: &ConfigurationEligibilitySnapshot,
    ids: &mut FreshIds<'_>,
    encryption: &SecretEncryptionService,
    now: i64,
) -> Result<(Vec<PortableConfigApplyApiKey>, u64), PortableConfigApplyPlanError> {
    let mut keys = Vec::new();
    let mut skipped_existing = 0_u64;
    for key in &manifest.modules.downstream_api_key.api_keys {
        let digest = match &key.credential {
            V2DownstreamCredential::PlaintextSecret { secret } => hash_api_key(secret.as_str()),
            V2DownstreamCredential::Sha256VerifierV1 { digest_hex, .. } => {
                digest_hex.as_str().to_string()
            }
        };
        if target.key_verifiers.contains(&digest) {
            skipped_existing = skipped_existing
                .checked_add(1)
                .ok_or(PortableConfigApplyPlanError::GraphInvalid)?;
            continue;
        }
        let id = ids.next()?;
        let version_id = ids.next()?;
        let credential_id = ids.next()?;
        let (key_prefix, key_last4, secret) = match &key.credential {
            V2DownstreamCredential::PlaintextSecret { secret } => {
                let plaintext = SensitiveSecret::new(secret.as_str().to_string());
                let (prefix, last4) = secret_mask_parts(plaintext.expose());
                let encrypted = encryption
                    .encrypt_current(SecretDomain::DownstreamApiKey(id), &plaintext)
                    .map_err(|_| PortableConfigApplyPlanError::SecretUnavailable)?;
                (prefix, last4, Some(encrypted.to_stored_envelope()))
            }
            V2DownstreamCredential::Sha256VerifierV1 {
                key_prefix,
                key_last4,
                ..
            } => (key_prefix.clone(), key_last4.clone(), None),
        };
        keys.push(PortableConfigApplyApiKey {
            id,
            version_id,
            credential_id,
            api_key_hash: digest,
            key_prefix,
            key_last4,
            name: key.name.clone(),
            description: key.description.clone(),
            expires_at: key.expires_at,
            secret,
            created_at: now,
            credit_account: PortableConfigApplyCreditAccount {
                id: ids.next()?,
                api_key_id: id,
                currency: match key.account_currency {
                    V2AccountCurrency::Cny => AccountCurrency::Cny,
                    V2AccountCurrency::Usd => AccountCurrency::Usd,
                },
                created_at: now,
            },
        });
    }
    Ok((keys, skipped_existing))
}

fn validate_graph(graph: &PortableConfigApplyGraph) -> Result<(), PortableConfigApplyPlanError> {
    if !valid_timestamp(graph.exported_at)
        || graph.apply_now < graph.exported_at
        || graph.source_resource_schema_version != 2
        || !is_lower_hex_64(&graph.package_digest)
        || graph.target_configuration_tables.len() != CONFIGURATION_REGISTRY_TABLES.len()
        || graph
            .target_configuration_tables
            .iter()
            .zip(CONFIGURATION_REGISTRY_TABLES)
            .any(|((table, count), expected)| table != expected || *count != 0)
        || graph
            .counts
            .api_keys
            .checked_add(graph.counts.skipped_existing)
            .and_then(|count| count.checked_add(graph.counts.skipped_expired))
            != Some(graph.source_module_summary.api_keys)
    {
        return Err(PortableConfigApplyPlanError::GraphInvalid);
    }
    let mut all_ids = BTreeSet::new();
    for id in graph
        .providers
        .iter()
        .flat_map(|row| [row.id, row.version_id])
        .chain(graph.provider_credentials.iter().map(|row| row.id))
        .chain(
            graph
                .sources
                .iter()
                .flat_map(|row| [row.id, row.version_id]),
        )
        .chain(
            graph
                .physical_models
                .iter()
                .flat_map(|row| [row.id, row.version_id]),
        )
        .chain(
            graph
                .logical_models
                .iter()
                .flat_map(|row| [row.id, row.version_id]),
        )
        .chain(
            graph
                .patch_variants
                .iter()
                .flat_map(|row| [row.id, row.version_id]),
        )
        .chain(graph.rate_cards.iter().map(|row| row.id))
        .chain(graph.rate_versions.iter().map(|row| row.id))
        .chain(graph.pricing_adjustments.iter().map(|row| row.id))
        .chain(graph.api_keys.iter().flat_map(|row| {
            [
                row.id,
                row.version_id,
                row.credential_id,
                row.credit_account.id,
            ]
        }))
    {
        if id <= 0 || !all_ids.insert(id) {
            return Err(PortableConfigApplyPlanError::GraphInvalid);
        }
    }
    if graph
        .providers
        .iter()
        .filter_map(|row| row.balance_query_config_json.as_deref())
        .any(
            |value| match serde_json::from_str::<ProviderBalanceQueryConfig>(value) {
                Ok(config) => config.validate().is_err(),
                Err(_) => true,
            },
        )
        || graph.provider_credentials.iter().any(|row| {
            row.encrypted_secret.nonce().len() != 24
                || row.encrypted_secret.format_version() != 1
                || !is_lower_hex_64(row.encrypted_secret.key_fingerprint())
                || !is_lower_hex_64(&row.secret_hmac)
        })
        || graph.api_keys.iter().any(|row| {
            !is_lower_hex_64(&row.api_key_hash)
                || row.credit_account.api_key_id != row.id
                || row
                    .expires_at
                    .is_some_and(|expires_at| expires_at <= graph.apply_now)
                || row.secret.as_ref().is_some_and(|secret| {
                    secret.nonce().len() != 24
                        || secret.format_version() != 1
                        || !is_lower_hex_64(secret.key_fingerprint())
                })
        })
    {
        return Err(PortableConfigApplyPlanError::GraphInvalid);
    }
    Ok(())
}

fn map_pricing_payload(pricing: &V2PricingPayload) -> PricingPayloadV1 {
    PricingPayloadV1 {
        standard: pricing.standard.as_ref().map(map_price_profile),
        scheduled: pricing.scheduled.as_ref().map(map_scheduled_pricing),
    }
}

fn map_scheduled_pricing(pricing: &V2ScheduledPricing) -> ScheduledPricingV1 {
    ScheduledPricingV1 {
        default_profile: map_price_profile(&pricing.default_profile),
        alternate_profile: map_price_profile(&pricing.alternate_profile),
        timezone: pricing.timezone.clone(),
        windows: pricing.windows.iter().map(map_schedule_window).collect(),
    }
}

fn map_price_profile(profile: &V2PriceProfile) -> PriceProfileV1 {
    PriceProfileV1 {
        base: map_price_band(&profile.base),
        tiers: profile.tiers.iter().map(map_price_band).collect(),
    }
}

fn map_price_band(band: &V2PriceBand) -> PriceBandV1 {
    PriceBandV1 {
        min_total_input_tokens: band.min_total_input_tokens,
        items: band.items.iter().map(map_price_item).collect(),
    }
}

fn map_price_item(item: &V2PriceItem) -> PriceItemV1 {
    PriceItemV1 {
        meter: match item.meter {
            V2UsageMeter::TokenUncachedInput => UsageMeter::TokenUncachedInput,
            V2UsageMeter::TokenCacheWrite => UsageMeter::TokenCacheWrite,
            V2UsageMeter::TokenCacheRead => UsageMeter::TokenCacheRead,
            V2UsageMeter::TokenOutput => UsageMeter::TokenOutput,
            V2UsageMeter::RequestCount => UsageMeter::RequestCount,
            V2UsageMeter::ImageInputCount => UsageMeter::ImageInputCount,
            V2UsageMeter::ImageOutputCount => UsageMeter::ImageOutputCount,
        },
        amount_picos: item.amount_picos,
        pricing_quantity: item.pricing_quantity,
        charge_trigger: item.charge_trigger.map(|trigger| match trigger {
            V2ChargeTrigger::UpstreamSuccess => ChargeTrigger::UpstreamSuccess,
            V2ChargeTrigger::UpstreamDispatched => ChargeTrigger::UpstreamDispatched,
        }),
    }
}

fn map_schedule_window(window: &V2ScheduleWindow) -> ScheduleWindowV1 {
    ScheduleWindowV1 {
        day_selector: match &window.day_selector {
            V2DaySelector::EveryDay => DaySelectorV1::EveryDay,
            V2DaySelector::Weekdays => DaySelectorV1::Weekdays,
            V2DaySelector::Weekends => DaySelectorV1::Weekends,
            V2DaySelector::ExplicitDays { weekdays } => DaySelectorV1::ExplicitDays {
                weekdays: weekdays.clone(),
            },
        },
        start_minute: window.start_minute,
        end_minute: window.end_minute,
    }
}

fn embedded_pricing_counts(manifest: &V2Manifest) -> (u64, u64, u64) {
    let mut bands = 0;
    let mut items = 0;
    let mut windows = 0;
    for card in &manifest.modules.cost_configuration.rate_cards {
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
                bands += 1 + profile.tiers.len() as u64;
                items += profile.base.items.len() as u64
                    + profile
                        .tiers
                        .iter()
                        .map(|tier| tier.items.len() as u64)
                        .sum::<u64>();
            }
            windows += version
                .pricing
                .scheduled
                .as_ref()
                .map_or(0, |scheduled| scheduled.windows.len() as u64);
        }
    }
    (bands, items, windows)
}

fn map_model_kind(value: V2ModelKind) -> ModelKind {
    match value {
        V2ModelKind::Chat => ModelKind::Chat,
        V2ModelKind::Embedding => ModelKind::Embedding,
        V2ModelKind::Rerank => ModelKind::Rerank,
    }
}

fn enum_name(value: &impl serde::Serialize) -> Result<String, PortableConfigApplyPlanError> {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .ok_or(PortableConfigApplyPlanError::GraphInvalid)
}

struct FreshIds<'a> {
    generator: &'a IdGenerator,
    allocated: BTreeSet<i64>,
}

impl<'a> FreshIds<'a> {
    fn new(generator: &'a IdGenerator) -> Self {
        Self {
            generator,
            allocated: BTreeSet::new(),
        }
    }

    fn next(&mut self) -> Result<i64, PortableConfigApplyPlanError> {
        let id = self.generator.generate_id();
        if id <= 0 || !self.allocated.insert(id) {
            return Err(PortableConfigApplyPlanError::IdAllocation);
        }
        Ok(id)
    }
}

fn insert_ref(
    values: &mut BTreeMap<String, i64>,
    reference: &str,
    id: i64,
) -> Result<(), PortableConfigApplyPlanError> {
    if values.insert(reference.to_string(), id).is_some() {
        Err(PortableConfigApplyPlanError::GraphInvalid)
    } else {
        Ok(())
    }
}

fn lookup(
    values: &BTreeMap<String, i64>,
    reference: &str,
) -> Result<i64, PortableConfigApplyPlanError> {
    values
        .get(reference)
        .copied()
        .ok_or(PortableConfigApplyPlanError::GraphInvalid)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use cyder_database::portable_config::{
        CONFIGURATION_REGISTRY_TABLES, ConfigurationEligibilitySnapshot, ConfigurationTableCount,
    };
    use cyder_domain::{
        id::IdGenerator,
        portable_config::{
            V2DownstreamCredential, V2Manifest, V2ProviderBalanceAuthType,
            V2ProviderBalanceQueryConfig,
        },
        provider::balance::{ProviderBalanceAuthType, ProviderBalanceQueryConfig},
    };

    use crate::{
        config::SecretEncryptionConfig,
        service::{
            admin::portable_config::{PortableConfigDecoded, PortableConfigPlanner},
            secret_encryption::{EncryptedSecret, SecretDomain, SecretEncryptionService},
        },
    };

    use super::{PortableConfigApplyPlanError, build_apply_graph, validate_graph};

    const NOW: i64 = 1_700_000_000_000;

    fn encryption() -> SecretEncryptionService {
        let config: SecretEncryptionConfig = serde_yaml::from_str(
            "downstream_mode: recoverable\nencryption_key: '000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f'\n",
        )
        .unwrap();
        SecretEncryptionService::from_config(&config)
    }

    fn eligibility() -> ConfigurationEligibilitySnapshot {
        ConfigurationEligibilitySnapshot {
            tables: CONFIGURATION_REGISTRY_TABLES
                .iter()
                .map(|table| ConfigurationTableCount {
                    table: (*table).to_string(),
                    count: 0,
                })
                .collect(),
            key_verifiers: BTreeSet::new(),
        }
    }

    fn v2_plan() -> (
        crate::service::admin::portable_config::PortableConfigPlan,
        V2Manifest,
    ) {
        let mut manifest: V2Manifest = serde_json::from_str(include_str!(
            "../../../../../crates/domain/src/portable_config/v2/fixtures/r9_9_v2_manifest.json"
        ))
        .unwrap();
        manifest.modules.provider_connectivity.providers[0].balance_query_config =
            Some(V2ProviderBalanceQueryConfig {
                url: "https://balance.example.test/account?scope=current".to_string(),
                auth_type: V2ProviderBalanceAuthType::GeminiApiKey,
                currency: "AUD".to_string(),
                use_proxy: false,
                expression: "num(\"/balance\")".to_string(),
            });
        let plan = PortableConfigPlanner::plan_at(
            PortableConfigDecoded {
                manifest: manifest.clone(),
                package_digest: "11".repeat(32),
                transport_digest: [0x22; 32],
            },
            NOW,
        )
        .unwrap();
        (plan, manifest)
    }

    #[test]
    fn v2_graph_allocates_fresh_owned_ids_and_rebinds_secret_aad_and_hmac() {
        let (plan, manifest) = v2_plan();
        let encryption = encryption();
        let graph = build_apply_graph(plan, &eligibility(), &encryption, &IdGenerator::new(1), NOW)
            .unwrap();
        assert_eq!(graph.source_resource_schema_version, 2);

        let mut resource_v1_graph = graph.clone();
        resource_v1_graph.source_resource_schema_version = 1;
        assert_eq!(
            validate_graph(&resource_v1_graph),
            Err(PortableConfigApplyPlanError::GraphInvalid),
            "the service apply graph must not retain a Resource V1 defense-in-depth path"
        );

        let provider = &graph.providers[0];
        let balance_config = serde_json::from_str::<ProviderBalanceQueryConfig>(
            provider.balance_query_config_json.as_deref().unwrap(),
        )
        .unwrap();
        assert_eq!(
            balance_config.auth_type,
            ProviderBalanceAuthType::GeminiApiKey
        );
        assert_eq!(balance_config.currency.as_str(), "AUD");
        assert_eq!(
            balance_config.url,
            "https://balance.example.test/account?scope=current"
        );
        let provider_credential = &graph.provider_credentials[0];
        assert_eq!(provider_credential.provider_id, provider.id);
        let encrypted =
            EncryptedSecret::from_stored_envelope(provider_credential.encrypted_secret.clone())
                .unwrap();
        let plaintext = encryption
            .decrypt_current(
                SecretDomain::ProviderApiKey(provider_credential.id),
                &encrypted,
            )
            .unwrap();
        assert_eq!(
            plaintext.expose(),
            manifest.modules.provider_connectivity.providers[0].credentials[0]
                .secret
                .as_str()
        );
        assert_eq!(
            encryption
                .provider_secret_fingerprint(provider.id, &plaintext)
                .unwrap()
                .as_str(),
            provider_credential.secret_hmac
        );
        assert!(
            encryption
                .decrypt_current(SecretDomain::ProviderApiKey(provider.id), &encrypted)
                .is_err()
        );

        let key = &graph.api_keys[0];
        assert_eq!(key.credit_account.api_key_id, key.id);
        assert!(key.secret.is_none());
        let V2DownstreamCredential::Sha256VerifierV1 { digest_hex, .. } =
            &manifest.modules.downstream_api_key.api_keys[0].credential
        else {
            panic!("V2 fixture should exercise verifier-only downstream recovery");
        };
        assert_eq!(
            key.api_key_hash,
            digest_hex.as_str(),
            "verifier-only recovery must retain the authentication digest"
        );
        assert_eq!(
            graph
                .rate_versions
                .iter()
                .map(|version| version.effective_from)
                .collect::<Vec<_>>(),
            manifest.modules.cost_configuration.rate_cards[0]
                .versions
                .iter()
                .map(|version| version.effective_from)
                .collect::<Vec<_>>()
        );
        assert_eq!(
            graph.pricing_adjustments[0].starts_at,
            manifest.modules.cost_configuration.pricing_adjustments[0].starts_at
        );
        assert_eq!(
            graph.pricing_adjustments[0].ends_at,
            manifest.modules.cost_configuration.pricing_adjustments[0].ends_at
        );
    }
}

fn count(value: usize) -> Result<u64, PortableConfigApplyPlanError> {
    u64::try_from(value).map_err(|_| PortableConfigApplyPlanError::GraphInvalid)
}

fn valid_timestamp(value: i64) -> bool {
    value >= 0 && chrono::DateTime::<chrono::Utc>::from_timestamp_millis(value).is_some()
}

fn is_lower_hex_64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}
