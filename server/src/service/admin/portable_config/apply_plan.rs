//! Target-identity Apply Graph construction.
//!
//! This is the only boundary that turns a database-independent V1 plan into
//! persistence inputs.  It allocates fresh target IDs, re-encrypts secrets
//! with target domains, and applies the import-time key policy.  It has no
//! transaction or HTTP behavior; the database repository consumes the graph
//! in the following task.

use std::collections::{BTreeMap, BTreeSet};

use cyder_database::portable_config::{
    CONFIGURATION_REGISTRY_TABLES, ConfigurationEligibilitySnapshot, PortableConfigApplyApiKey,
    PortableConfigApplyCreditAccount, PortableConfigApplyGraph, PortableConfigApplyLogicalModel,
    PortableConfigApplyModelBinding, PortableConfigApplyPatchRule, PortableConfigApplyPatchVariant,
    PortableConfigApplyPhysicalModel, PortableConfigApplyPriceBand, PortableConfigApplyPriceItem,
    PortableConfigApplyPromotion, PortableConfigApplyProvider,
    PortableConfigApplyProviderCredential, PortableConfigApplyRateCard,
    PortableConfigApplyRateVersion, PortableConfigApplySource, PortableConfigApplySourceSelection,
    PortableConfigApplyTimeWindow,
};
use cyder_domain::{
    api_key::hash_api_key,
    credit::AccountCurrency,
    id::IdGenerator,
    portable_config::{SafeInsertSummary, SafeModuleSummary, v1::*},
};
use thiserror::Error;

use crate::service::secret_encryption::{SecretDomain, SecretEncryptionService, SensitiveSecret};

use super::{PortableConfigPlan, PortableConfigPlannerError};
use crate::service::admin::provider::secret_mask_parts;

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

/// Build a target-only graph from a fully deep-parsed plan.
pub(crate) fn build_apply_graph(
    plan: PortableConfigPlan,
    target: &ConfigurationEligibilitySnapshot,
    secret_encryption: &SecretEncryptionService,
    id_generator: &IdGenerator,
    apply_now: i64,
) -> Result<PortableConfigApplyGraph, PortableConfigApplyPlanError> {
    if apply_now < 0 {
        return Err(PortableConfigApplyPlanError::InvalidApplyTime);
    }
    if !target.is_clean() {
        return Err(PortableConfigApplyPlanError::TargetChanged);
    }

    let package_digest = plan.package_digest().to_string();
    let source_module_summary = plan.safe_projection().modules.clone();
    let manifest = plan.into_manifest();
    let manifest_id = manifest.manifest_id.clone();
    let exported_at = manifest.exported_at;
    let modules = manifest.modules;

    let mut allocated_ids = BTreeSet::new();
    let mut provider_ids = BTreeMap::<String, i64>::new();
    let mut credential_ids = BTreeMap::<String, i64>::new();
    let mut source_ids = BTreeMap::<String, i64>::new();
    let mut model_ids = BTreeMap::<String, i64>::new();
    let mut logical_model_ids = BTreeMap::<String, i64>::new();
    let mut patch_variant_ids = BTreeMap::<String, i64>::new();
    let mut rate_card_ids = BTreeMap::<String, i64>::new();
    let mut rate_version_ids = BTreeMap::<String, i64>::new();

    let mut providers = Vec::new();
    let mut provider_credentials = Vec::new();
    let mut sources = Vec::new();
    for provider in modules.provider_connectivity.providers {
        let provider_id = fresh_id(id_generator, &mut allocated_ids)?;
        insert_ref(&mut provider_ids, provider.provider_ref, provider_id)?;
        providers.push(PortableConfigApplyProvider {
            id: provider_id,
            provider_key: provider.provider_key,
            name: provider.name,
            is_enabled: provider.is_enabled,
            provider_api_key_mode: provider_api_key_mode(provider.provider_api_key_mode)
                .to_string(),
            created_at: apply_now,
            updated_at: apply_now,
        });

        for credential in provider.credentials {
            let credential_id = fresh_id(id_generator, &mut allocated_ids)?;
            insert_ref(
                &mut credential_ids,
                credential.credential_ref,
                credential_id,
            )?;
            let secret = SensitiveSecret::new(credential.secret.into_inner());
            let encrypted = secret_encryption
                .encrypt_current(SecretDomain::ProviderApiKey(credential_id), &secret)
                .map_err(|_| PortableConfigApplyPlanError::SecretUnavailable)?;
            let hmac = secret_encryption
                .provider_secret_fingerprint(provider_id, &secret)
                .map_err(|_| PortableConfigApplyPlanError::SecretUnavailable)?;
            let (key_prefix, key_last4) = secret_mask_parts(secret.expose());
            provider_credentials.push(PortableConfigApplyProviderCredential {
                id: credential_id,
                provider_id,
                description: credential.description,
                key_prefix,
                key_last4,
                encrypted_secret: encrypted.to_stored_envelope(),
                secret_hmac: hmac.as_str().to_string(),
                is_enabled: credential.is_enabled,
                created_at: apply_now,
                updated_at: apply_now,
            });
        }

        for source in provider.sources {
            let source_id = fresh_id(id_generator, &mut allocated_ids)?;
            insert_ref(&mut source_ids, source.source_ref, source_id)?;
            let credential_id = source
                .credential_ref
                .as_deref()
                .map(|reference| lookup(&credential_ids, reference))
                .transpose()?;
            sources.push(PortableConfigApplySource {
                id: source_id,
                provider_id,
                profile_type: upstream_profile_type(source.profile_type).to_string(),
                reported_cost_profile: reported_cost_profile(source.reported_cost_profile)
                    .to_string(),
                base_url: source.base_url,
                use_proxy: source.use_proxy,
                chat_completions_enabled: source.chat_completions_enabled,
                chat_completions_path_override: source.chat_completions_path_override,
                embeddings_enabled: source.embeddings_enabled,
                embeddings_path_override: source.embeddings_path_override,
                rerank_enabled: source.rerank_enabled,
                rerank_path_override: source.rerank_path_override,
                is_enabled: source.is_enabled,
                is_default: source.is_default,
                created_at: apply_now,
                updated_at: apply_now,
                credential_id,
            });
        }
    }

    let mut physical_models = Vec::new();
    for model in &modules.physical_model.physical_models {
        let model_id = fresh_id(id_generator, &mut allocated_ids)?;
        insert_ref(&mut model_ids, model.model_ref.clone(), model_id)?;
        physical_models.push(PortableConfigApplyPhysicalModel {
            id: model_id,
            provider_id: lookup(&provider_ids, &model.provider_ref)?,
            model_name: model.model_name.clone(),
            real_model_name: model.real_model_name.clone(),
            model_kind: model_kind(model.model_kind).to_string(),
            source_selection_mode: source_selection_mode(model.source_selection_mode).to_string(),
            billing_mode: billing_mode(model.billing_mode).to_string(),
            is_enabled: model.is_enabled,
            is_direct_access_enabled: model.is_direct_access_enabled,
            created_at: apply_now,
            updated_at: apply_now,
        });
    }

    let mut source_selections = Vec::new();
    for model in &modules.physical_model.physical_models {
        let model_id = lookup(&model_ids, &model.model_ref)?;
        for selection in &model.source_selections {
            source_selections.push(PortableConfigApplySourceSelection {
                model_id,
                source_id: lookup(&source_ids, &selection.source_ref)?,
                is_default: selection.is_default,
                created_at: apply_now,
                updated_at: apply_now,
            });
        }
    }

    let mut logical_models = Vec::new();
    for logical in modules.logical_model.logical_models {
        let logical_id = fresh_id(id_generator, &mut allocated_ids)?;
        insert_ref(
            &mut logical_model_ids,
            logical.logical_model_ref,
            logical_id,
        )?;
        logical_models.push(PortableConfigApplyLogicalModel {
            id: logical_id,
            name: logical.name,
            description: logical.description,
            model_kind: model_kind(logical.model_kind).to_string(),
            target_model_id: lookup(&model_ids, &logical.target_model_ref)?,
            is_enabled: logical.is_enabled,
            revision: 0,
            created_at: apply_now,
            updated_at: apply_now,
        });
    }

    let mut patch_variants = Vec::new();
    let mut patch_rules = Vec::new();
    for variant in modules.request_patch.variants {
        let variant_id = fresh_id(id_generator, &mut allocated_ids)?;
        insert_ref(&mut patch_variant_ids, variant.variant_ref, variant_id)?;
        patch_variants.push(PortableConfigApplyPatchVariant {
            id: variant_id,
            source_id: lookup(&source_ids, &variant.source_ref)?,
            model_id: variant
                .model_ref
                .as_deref()
                .map(|reference| lookup(&model_ids, reference))
                .transpose()?,
            suffix: variant.suffix,
            is_enabled: variant.is_enabled,
            expose_in_models: variant.expose_in_models,
            created_at: apply_now,
            updated_at: apply_now,
        });
        for rule in variant.rules {
            patch_rules.push(PortableConfigApplyPatchRule {
                id: fresh_id(id_generator, &mut allocated_ids)?,
                variant_id,
                placement: patch_placement(rule.placement).to_string(),
                target: rule.target,
                operation: patch_operation(rule.operation).to_string(),
                value_json: match (rule.operation, rule.value_json) {
                    (V1RequestPatchOperation::Set, Some(Some(value))) => Some(
                        serde_json::to_string(&value)
                            .map_err(|_| PortableConfigApplyPlanError::JsonInvalid)?,
                    ),
                    (V1RequestPatchOperation::Set, Some(None)) => Some("null".to_string()),
                    (V1RequestPatchOperation::Remove, Some(None)) => None,
                    _ => return Err(PortableConfigApplyPlanError::GraphInvalid),
                },
                description: rule.description,
                created_at: apply_now,
                updated_at: apply_now,
            });
        }
    }

    let mut rate_cards = Vec::new();
    let mut rate_versions = Vec::new();
    let mut price_bands = Vec::new();
    let mut price_items = Vec::new();
    let mut time_windows = Vec::new();
    for card in modules.cost_configuration.rate_cards {
        let rate_card_id = fresh_id(id_generator, &mut allocated_ids)?;
        insert_ref(&mut rate_card_ids, card.rate_card_ref, rate_card_id)?;
        rate_cards.push(PortableConfigApplyRateCard {
            id: rate_card_id,
            name: card.name,
            name_key: card.name_key,
            description: card.description,
            model_kind: model_kind(card.model_kind).to_string(),
            currency_code: card.currency_code,
            state: rate_card_state(card.state).to_string(),
            revision: 0,
            created_at: apply_now,
            updated_at: apply_now,
        });
        for version in card.versions {
            let version_id = fresh_id(id_generator, &mut allocated_ids)?;
            insert_ref(&mut rate_version_ids, version.version_ref, version_id)?;
            rate_versions.push(PortableConfigApplyRateVersion {
                id: version_id,
                rate_card_id,
                version_number: version.version_number,
                state: rate_version_state(version.state).to_string(),
                revision: 0,
                effective_from: version.effective_from,
                created_at: apply_now,
                updated_at: apply_now,
            });
            let mut bands = Vec::new();
            if let Some(base) = version.base {
                bands.push(base);
            }
            bands.extend(version.tiers);
            for band in bands {
                let band_id = fresh_id(id_generator, &mut allocated_ids)?;
                price_bands.push(PortableConfigApplyPriceBand {
                    id: band_id,
                    version_id,
                    min_total_input_tokens: band.min_total_input_tokens,
                    created_at: apply_now,
                    updated_at: apply_now,
                });
                for item in band.items {
                    // The current rate-card persistence invariant only permits
                    // a charge trigger for request.count.  V1 keeps the field
                    // on every price item for wire stability, so the adapter
                    // maps the non-request form to the current token-meter
                    // semantics instead of sending an impossible row to SQL.
                    let charge_trigger = (item.meter == "request.count")
                        .then_some(item.charge_trigger)
                        .flatten();
                    price_items.push(PortableConfigApplyPriceItem {
                        id: fresh_id(id_generator, &mut allocated_ids)?,
                        price_band_id: band_id,
                        meter: item.meter,
                        amount_picos: item.amount_picos,
                        pricing_quantity: item.pricing_quantity,
                        charge_trigger,
                        created_at: apply_now,
                        updated_at: apply_now,
                    });
                }
            }
            for window in version.time_windows {
                time_windows.push(PortableConfigApplyTimeWindow {
                    id: fresh_id(id_generator, &mut allocated_ids)?,
                    version_id,
                    weekday: window.weekday,
                    start_minute: window.start_minute,
                    end_minute: window.end_minute,
                    multiplier_ppm: window.multiplier_ppm,
                    created_at: apply_now,
                    updated_at: apply_now,
                });
            }
        }
    }

    let model_bindings = modules
        .cost_configuration
        .model_bindings
        .into_iter()
        .map(|binding| {
            Ok(PortableConfigApplyModelBinding {
                model_id: lookup(&model_ids, &binding.model_ref)?,
                rate_card_id: lookup(&rate_card_ids, &binding.rate_card_ref)?,
                revision: 0,
                created_at: apply_now,
                updated_at: apply_now,
            })
        })
        .collect::<Result<Vec<_>, PortableConfigApplyPlanError>>()?;

    let promotions = modules
        .cost_configuration
        .promotions
        .into_iter()
        .map(|promotion| {
            let (provider_id, model_id) = match promotion.scope {
                V1PromotionScope::Provider => {
                    (Some(lookup(&provider_ids, &promotion.target_ref)?), None)
                }
                V1PromotionScope::Model => (None, Some(lookup(&model_ids, &promotion.target_ref)?)),
            };
            Ok(PortableConfigApplyPromotion {
                id: fresh_id(id_generator, &mut allocated_ids)?,
                name: promotion.name,
                description: promotion.description,
                scope: promotion_scope(promotion.scope).to_string(),
                provider_id,
                model_id,
                multiplier_ppm: promotion.multiplier_ppm,
                starts_at: promotion.starts_at,
                ends_at: promotion.ends_at,
                revision: 0,
                cancelled_at: promotion.cancelled_at,
                terminated_at: promotion.terminated_at,
                created_at: apply_now,
                updated_at: apply_now,
            })
        })
        .collect::<Result<Vec<_>, PortableConfigApplyPlanError>>()?;

    let mut api_keys = Vec::new();
    let mut skipped_existing = 0_u64;
    let mut skipped_expired = 0_u64;
    for key in modules.downstream_api_key.api_keys {
        if key
            .expires_at
            .is_some_and(|expires_at| expires_at <= apply_now)
        {
            skipped_expired = skipped_expired
                .checked_add(1)
                .ok_or(PortableConfigApplyPlanError::GraphInvalid)?;
            continue;
        }

        let digest = match &key.credential {
            V1SecretCredential::PlaintextSecret { secret } => hash_api_key(secret.as_str()),
            V1SecretCredential::Sha256VerifierV1 { digest_hex, .. } => {
                digest_hex.as_str().to_string()
            }
        };
        if target.key_verifiers.contains(&digest) {
            skipped_existing = skipped_existing
                .checked_add(1)
                .ok_or(PortableConfigApplyPlanError::GraphInvalid)?;
            continue;
        }

        let key_id = fresh_id(id_generator, &mut allocated_ids)?;
        let (key_prefix, key_last4, secret, can_reveal) = match key.credential {
            V1SecretCredential::PlaintextSecret { secret } => {
                let plaintext = SensitiveSecret::new(secret.into_inner());
                let (key_prefix, key_last4) = secret_mask_parts(plaintext.expose());
                let encrypted = secret_encryption
                    .encrypt_current(SecretDomain::DownstreamApiKey(key_id), &plaintext)
                    .map_err(|_| PortableConfigApplyPlanError::SecretUnavailable)?;
                (
                    key_prefix,
                    key_last4,
                    Some(encrypted.to_stored_envelope()),
                    true,
                )
            }
            V1SecretCredential::Sha256VerifierV1 {
                key_prefix,
                key_last4,
                ..
            } => (key_prefix, key_last4, None, false),
        };
        let credit_account_id = fresh_id(id_generator, &mut allocated_ids)?;
        let currency = account_currency(key.account_currency);
        api_keys.push(PortableConfigApplyApiKey {
            id: key_id,
            api_key_hash: digest,
            key_prefix,
            key_last4,
            name: key.name,
            description: key.description,
            expires_at: key.expires_at,
            secret,
            can_reveal,
            created_at: apply_now,
            updated_at: apply_now,
            credit_account: PortableConfigApplyCreditAccount {
                id: credit_account_id,
                api_key_id: key_id,
                currency,
                revision: 0,
                created_at: apply_now,
                updated_at: apply_now,
            },
        });
    }

    let counts = SafeInsertSummary {
        providers: count(providers.len())?,
        sources: count(sources.len())?,
        provider_credentials: count(provider_credentials.len())?,
        physical_models: count(physical_models.len())?,
        source_selections: count(source_selections.len())?,
        logical_models: count(logical_models.len())?,
        patch_variants: count(patch_variants.len())?,
        patch_rules: count(patch_rules.len())?,
        rate_cards: count(rate_cards.len())?,
        rate_versions: count(rate_versions.len())?,
        price_bands: count(price_bands.len())?,
        price_items: count(price_items.len())?,
        time_windows: count(time_windows.len())?,
        model_bindings: count(model_bindings.len())?,
        promotions: count(promotions.len())?,
        api_keys: count(api_keys.len())?,
        skipped_existing,
        skipped_expired,
    };

    let graph = PortableConfigApplyGraph {
        manifest_id,
        package_digest,
        exported_at,
        apply_now,
        providers,
        provider_credentials,
        sources,
        physical_models,
        source_selections,
        logical_models,
        patch_variants,
        patch_rules,
        rate_cards,
        rate_versions,
        price_bands,
        price_items,
        time_windows,
        model_bindings,
        promotions,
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

fn validate_graph(graph: &PortableConfigApplyGraph) -> Result<(), PortableConfigApplyPlanError> {
    if !valid_timestamp(graph.apply_now)
        || !valid_timestamp(graph.exported_at)
        || graph.package_digest.len() != 64
        || !is_lower_hex_64(&graph.package_digest)
        || graph.target_configuration_tables.len() != CONFIGURATION_REGISTRY_TABLES.len()
        || graph
            .target_configuration_tables
            .iter()
            .zip(CONFIGURATION_REGISTRY_TABLES)
            .any(|((table, count), expected)| table != expected || *count != 0)
    {
        return Err(PortableConfigApplyPlanError::GraphInvalid);
    }
    let mut ids = BTreeSet::new();
    for id in graph
        .providers
        .iter()
        .map(|row| row.id)
        .chain(graph.provider_credentials.iter().map(|row| row.id))
        .chain(graph.sources.iter().map(|row| row.id))
        .chain(graph.physical_models.iter().map(|row| row.id))
        .chain(graph.logical_models.iter().map(|row| row.id))
        .chain(graph.patch_variants.iter().map(|row| row.id))
        .chain(graph.patch_rules.iter().map(|row| row.id))
        .chain(graph.rate_cards.iter().map(|row| row.id))
        .chain(graph.rate_versions.iter().map(|row| row.id))
        .chain(graph.price_bands.iter().map(|row| row.id))
        .chain(graph.price_items.iter().map(|row| row.id))
        .chain(graph.time_windows.iter().map(|row| row.id))
        .chain(graph.promotions.iter().map(|row| row.id))
        .chain(graph.api_keys.iter().map(|row| row.id))
        .chain(graph.api_keys.iter().map(|row| row.credit_account.id))
    {
        if id <= 0 || !ids.insert(id) {
            return Err(PortableConfigApplyPlanError::GraphInvalid);
        }
    }

    let providers = graph
        .providers
        .iter()
        .map(|row| row.id)
        .collect::<BTreeSet<_>>();
    let credentials = graph
        .provider_credentials
        .iter()
        .map(|row| (row.id, row.provider_id))
        .collect::<BTreeMap<_, _>>();
    let sources = graph
        .sources
        .iter()
        .map(|row| (row.id, row.provider_id))
        .collect::<BTreeMap<_, _>>();
    let models = graph
        .physical_models
        .iter()
        .map(|row| (row.id, row.provider_id))
        .collect::<BTreeMap<_, _>>();
    let variants = graph
        .patch_variants
        .iter()
        .map(|row| (row.id, row.source_id))
        .collect::<BTreeMap<_, _>>();
    let cards = graph
        .rate_cards
        .iter()
        .map(|row| row.id)
        .collect::<BTreeSet<_>>();
    let versions = graph
        .rate_versions
        .iter()
        .map(|row| (row.id, row.rate_card_id))
        .collect::<BTreeMap<_, _>>();
    let bands = graph
        .price_bands
        .iter()
        .map(|row| (row.id, row.version_id))
        .collect::<BTreeMap<_, _>>();
    let api_keys = graph
        .api_keys
        .iter()
        .map(|row| row.id)
        .collect::<BTreeSet<_>>();

    let expected_counts = SafeInsertSummary {
        providers: count(graph.providers.len())?,
        sources: count(graph.sources.len())?,
        provider_credentials: count(graph.provider_credentials.len())?,
        physical_models: count(graph.physical_models.len())?,
        source_selections: count(graph.source_selections.len())?,
        logical_models: count(graph.logical_models.len())?,
        patch_variants: count(graph.patch_variants.len())?,
        patch_rules: count(graph.patch_rules.len())?,
        rate_cards: count(graph.rate_cards.len())?,
        rate_versions: count(graph.rate_versions.len())?,
        price_bands: count(graph.price_bands.len())?,
        price_items: count(graph.price_items.len())?,
        time_windows: count(graph.time_windows.len())?,
        model_bindings: count(graph.model_bindings.len())?,
        promotions: count(graph.promotions.len())?,
        api_keys: count(graph.api_keys.len())?,
        skipped_existing: graph.counts.skipped_existing,
        skipped_expired: graph.counts.skipped_expired,
    };
    let expected_module_summary = SafeModuleSummary {
        providers: count(graph.providers.len())?,
        sources: count(graph.sources.len())?,
        provider_credentials: count(graph.provider_credentials.len())?,
        physical_models: count(graph.physical_models.len())?,
        source_selections: count(graph.source_selections.len())?,
        logical_models: count(graph.logical_models.len())?,
        patch_variants: count(graph.patch_variants.len())?,
        patch_rules: count(graph.patch_rules.len())?,
        rate_cards: count(graph.rate_cards.len())?,
        rate_versions: count(graph.rate_versions.len())?,
        price_bands: count(graph.price_bands.len())?,
        price_items: count(graph.price_items.len())?,
        time_windows: count(graph.time_windows.len())?,
        model_bindings: count(graph.model_bindings.len())?,
        promotions: count(graph.promotions.len())?,
        api_keys: graph.source_module_summary.api_keys,
    };
    if graph.counts != expected_counts
        || graph.source_module_summary != expected_module_summary
        || graph
            .counts
            .api_keys
            .checked_add(graph.counts.skipped_existing)
            .and_then(|value| value.checked_add(graph.counts.skipped_expired))
            != Some(graph.source_module_summary.api_keys)
    {
        return Err(PortableConfigApplyPlanError::GraphInvalid);
    }

    if graph
        .providers
        .iter()
        .any(|row| !fresh_timestamps(row.created_at, row.updated_at, graph.apply_now))
        || graph.provider_credentials.iter().any(|row| {
            !providers.contains(&row.provider_id)
                || row.encrypted_secret.ciphertext().is_empty()
                || row.encrypted_secret.nonce().is_empty()
                || row.encrypted_secret.format_version() != 1
                || row.encrypted_secret.key_fingerprint().len() != 64
                || !is_lower_hex_64(row.encrypted_secret.key_fingerprint())
                || !is_lower_hex_64(&row.secret_hmac)
                || !fresh_timestamps(row.created_at, row.updated_at, graph.apply_now)
        })
        || graph.sources.iter().any(|row| {
            !providers.contains(&row.provider_id)
                || row.credential_id.is_some_and(|credential_id| {
                    credentials.get(&credential_id) != Some(&row.provider_id)
                })
                || !fresh_timestamps(row.created_at, row.updated_at, graph.apply_now)
        })
        || graph.physical_models.iter().any(|row| {
            models.get(&row.id) != Some(&row.provider_id)
                || !fresh_timestamps(row.created_at, row.updated_at, graph.apply_now)
        })
    {
        return Err(PortableConfigApplyPlanError::GraphInvalid);
    }
    let mut source_selection_keys = BTreeSet::new();
    if graph.source_selections.iter().any(|row| {
        !models.contains_key(&row.model_id)
            || !sources.contains_key(&row.source_id)
            || !source_selection_keys.insert((row.model_id, row.source_id))
            || !fresh_timestamps(row.created_at, row.updated_at, graph.apply_now)
    }) || graph.logical_models.iter().any(|row| {
        !models.contains_key(&row.target_model_id)
            || row.revision != 0
            || !fresh_timestamps(row.created_at, row.updated_at, graph.apply_now)
    }) || graph.patch_variants.iter().any(|row| {
        !sources.contains_key(&row.source_id)
            || row
                .model_id
                .is_some_and(|model_id| !models.contains_key(&model_id))
            || !fresh_timestamps(row.created_at, row.updated_at, graph.apply_now)
    }) || graph.patch_rules.iter().any(|row| {
        !variants.contains_key(&row.variant_id)
            || !fresh_timestamps(row.created_at, row.updated_at, graph.apply_now)
    }) {
        return Err(PortableConfigApplyPlanError::GraphInvalid);
    }
    if graph.rate_cards.iter().any(|row| {
        row.revision != 0 || !fresh_timestamps(row.created_at, row.updated_at, graph.apply_now)
    }) || graph.rate_versions.iter().any(|row| {
        versions.get(&row.id) != Some(&row.rate_card_id)
            || row.revision != 0
            || !fresh_timestamps(row.created_at, row.updated_at, graph.apply_now)
    }) || graph.price_bands.iter().any(|row| {
        bands.get(&row.id) != Some(&row.version_id)
            || !fresh_timestamps(row.created_at, row.updated_at, graph.apply_now)
    }) || graph.price_items.iter().any(|row| {
        !bands.contains_key(&row.price_band_id)
            || !fresh_timestamps(row.created_at, row.updated_at, graph.apply_now)
    }) || graph.time_windows.iter().any(|row| {
        !versions.contains_key(&row.version_id)
            || !fresh_timestamps(row.created_at, row.updated_at, graph.apply_now)
    }) || {
        let mut binding_keys = BTreeSet::new();
        graph.model_bindings.iter().any(|row| {
            !models.contains_key(&row.model_id)
                || !cards.contains(&row.rate_card_id)
                || row.revision != 0
                || !binding_keys.insert((row.model_id, row.rate_card_id))
                || !fresh_timestamps(row.created_at, row.updated_at, graph.apply_now)
        })
    } || graph.promotions.iter().any(|row| {
        (row.scope != "PROVIDER" && row.scope != "MODEL")
            || (row.scope == "PROVIDER" && (row.provider_id.is_none() || row.model_id.is_some()))
            || (row.scope == "MODEL" && (row.model_id.is_none() || row.provider_id.is_some()))
            || row
                .provider_id
                .is_some_and(|provider_id| !providers.contains(&provider_id))
            || row
                .model_id
                .is_some_and(|model_id| !models.contains_key(&model_id))
            || row.revision != 0
            || !fresh_timestamps(row.created_at, row.updated_at, graph.apply_now)
            || !valid_timestamp(row.starts_at)
            || row.ends_at.is_some_and(|value| !valid_timestamp(value))
            || row
                .cancelled_at
                .is_some_and(|value| !valid_timestamp(value))
            || row
                .terminated_at
                .is_some_and(|value| !valid_timestamp(value))
    }) {
        return Err(PortableConfigApplyPlanError::GraphInvalid);
    }
    if graph.api_keys.iter().any(|row| {
        row.credit_account.api_key_id != row.id
            || !api_keys.contains(&row.id)
            || row.credit_account.revision != 0
            || !fresh_timestamps(row.created_at, row.updated_at, graph.apply_now)
            || !fresh_timestamps(
                row.credit_account.created_at,
                row.credit_account.updated_at,
                graph.apply_now,
            )
            || row
                .expires_at
                .is_some_and(|expires_at| expires_at <= graph.apply_now)
            || row
                .expires_at
                .is_some_and(|expires_at| !valid_timestamp(expires_at))
            || (row.can_reveal != row.secret.is_some())
            || row
                .secret
                .as_ref()
                .is_some_and(|secret| !valid_encrypted_secret(secret))
            || !is_lower_hex_64(&row.api_key_hash)
    }) {
        return Err(PortableConfigApplyPlanError::GraphInvalid);
    }
    Ok(())
}

fn valid_timestamp(value: i64) -> bool {
    value >= 0 && chrono::DateTime::<chrono::Utc>::from_timestamp_millis(value).is_some()
}

fn fresh_timestamps(created_at: i64, updated_at: i64, apply_now: i64) -> bool {
    created_at == apply_now && updated_at == apply_now
}

fn is_lower_hex_64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn valid_encrypted_secret(secret: &cyder_database::StoredSecretEnvelope) -> bool {
    !secret.ciphertext().is_empty()
        && !secret.nonce().is_empty()
        && secret.format_version() == 1
        && is_lower_hex_64(secret.key_fingerprint())
}

fn fresh_id(
    generator: &IdGenerator,
    allocated_ids: &mut BTreeSet<i64>,
) -> Result<i64, PortableConfigApplyPlanError> {
    let id = generator.generate_id();
    if id <= 0 || !allocated_ids.insert(id) {
        return Err(PortableConfigApplyPlanError::IdAllocation);
    }
    Ok(id)
}

fn insert_ref(
    map: &mut BTreeMap<String, i64>,
    reference: String,
    id: i64,
) -> Result<(), PortableConfigApplyPlanError> {
    if map.insert(reference, id).is_some() {
        return Err(PortableConfigApplyPlanError::GraphInvalid);
    }
    Ok(())
}

fn lookup(
    map: &BTreeMap<String, i64>,
    reference: &str,
) -> Result<i64, PortableConfigApplyPlanError> {
    map.get(reference)
        .copied()
        .ok_or(PortableConfigApplyPlanError::GraphInvalid)
}

fn count(value: usize) -> Result<u64, PortableConfigApplyPlanError> {
    u64::try_from(value).map_err(|_| PortableConfigApplyPlanError::GraphInvalid)
}

fn provider_api_key_mode(value: V1ProviderApiKeyMode) -> &'static str {
    match value {
        V1ProviderApiKeyMode::Queue => "QUEUE",
        V1ProviderApiKeyMode::Random => "RANDOM",
    }
}

fn upstream_profile_type(value: V1UpstreamProfileType) -> &'static str {
    match value {
        V1UpstreamProfileType::Openai => "OPENAI",
        V1UpstreamProfileType::OpenaiCompatible => "OPENAI_COMPATIBLE",
        V1UpstreamProfileType::Gemini => "GEMINI",
        V1UpstreamProfileType::Vertex => "VERTEX",
        V1UpstreamProfileType::Anthropic => "ANTHROPIC",
        V1UpstreamProfileType::Responses => "RESPONSES",
        V1UpstreamProfileType::GeminiOpenai => "GEMINI_OPENAI",
    }
}

fn reported_cost_profile(value: V1ReportedCostProfile) -> &'static str {
    match value {
        V1ReportedCostProfile::None => "NONE",
        V1ReportedCostProfile::OpenrouterUsageCostUsd => "OPENROUTER_USAGE_COST_USD",
    }
}

fn model_kind(value: V1ModelKind) -> &'static str {
    match value {
        V1ModelKind::Chat => "CHAT",
        V1ModelKind::Embedding => "EMBEDDING",
        V1ModelKind::Rerank => "RERANK",
    }
}

fn source_selection_mode(value: V1SourceSelectionMode) -> &'static str {
    match value {
        V1SourceSelectionMode::InheritAll => "INHERIT_ALL",
        V1SourceSelectionMode::Explicit => "EXPLICIT",
    }
}

fn billing_mode(value: V1BillingMode) -> &'static str {
    match value {
        V1BillingMode::Free => "FREE",
        V1BillingMode::Metered => "METERED",
    }
}

fn patch_placement(value: V1RequestPatchPlacement) -> &'static str {
    match value {
        V1RequestPatchPlacement::Header => "HEADER",
        V1RequestPatchPlacement::Query => "QUERY",
        V1RequestPatchPlacement::Body => "BODY",
    }
}

fn patch_operation(value: V1RequestPatchOperation) -> &'static str {
    match value {
        V1RequestPatchOperation::Set => "SET",
        V1RequestPatchOperation::Remove => "REMOVE",
    }
}

fn rate_card_state(value: V1RateCardState) -> &'static str {
    match value {
        V1RateCardState::Active => "ACTIVE",
        V1RateCardState::Archived => "ARCHIVED",
    }
}

fn rate_version_state(value: V1RateVersionState) -> &'static str {
    match value {
        V1RateVersionState::Draft => "DRAFT",
        V1RateVersionState::Published => "PUBLISHED",
        V1RateVersionState::Cancelled => "CANCELLED",
    }
}

fn promotion_scope(value: V1PromotionScope) -> &'static str {
    match value {
        V1PromotionScope::Provider => "PROVIDER",
        V1PromotionScope::Model => "MODEL",
    }
}

fn account_currency(value: V1AccountCurrency) -> AccountCurrency {
    match value {
        V1AccountCurrency::Cny => AccountCurrency::Cny,
        V1AccountCurrency::Usd => AccountCurrency::Usd,
    }
}

#[cfg(test)]
mod tests {
    use cyder_domain::{id::IdGenerator, portable_config::v1::V1Manifest};

    use crate::service::{
        admin::portable_config::{PortableConfigCrypto, PortableConfigPlanner},
        secret_encryption::SecretEncryptionService,
    };

    use super::*;

    const PASSPHRASE: &str = "correct horse battery staple";
    const APPLY_NOW: i64 = 1_700_000_005_000;
    const TEST_SECRET_ENCRYPTION_KEY: &str =
        "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

    fn fixture_manifest() -> V1Manifest {
        serde_json::from_str(include_str!(
            "../../../../../crates/domain/src/portable_config/v1/fixtures/r9_4_v1_manifest.json"
        ))
        .expect("portable config manifest fixture should parse")
    }

    fn fixture_package() -> Vec<u8> {
        include_str!("fixtures/r9_4_v1_package.hex")
            .trim()
            .as_bytes()
            .chunks_exact(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect()
    }

    async fn fixture_plan() -> PortableConfigPlan {
        PortableConfigPlanner::decrypt_and_plan(
            &PortableConfigCrypto::new(),
            PASSPHRASE,
            &fixture_package(),
        )
        .await
        .expect("fixture should produce a portable config plan")
    }

    fn clean_target() -> ConfigurationEligibilitySnapshot {
        ConfigurationEligibilitySnapshot {
            tables: cyder_database::portable_config::CONFIGURATION_REGISTRY_TABLES
                .iter()
                .map(
                    |table| cyder_database::portable_config::ConfigurationTableCount {
                        table: (*table).to_string(),
                        count: 0,
                    },
                )
                .collect(),
            key_verifiers: BTreeSet::new(),
        }
    }

    fn secret_encryption() -> SecretEncryptionService {
        let config: crate::config::SecretEncryptionConfig = serde_yaml::from_str(&format!(
            "downstream_mode: recoverable\nencryption_key: '{TEST_SECRET_ENCRYPTION_KEY}'\n"
        ))
        .expect("test secret encryption config should parse");
        SecretEncryptionService::from_config(&config)
    }

    #[tokio::test]
    async fn apply_graph_allocates_fresh_ids_and_rebuilds_credentials_and_credit() {
        let graph = build_apply_graph(
            fixture_plan().await,
            &clean_target(),
            &secret_encryption(),
            &IdGenerator::new(17),
            APPLY_NOW,
        )
        .expect("fixture should build an apply graph");
        assert_eq!(graph.counts.providers, 1);
        assert_eq!(graph.counts.api_keys, 2);
        assert_eq!(graph.counts.skipped_existing, 0);
        assert_eq!(graph.counts.skipped_expired, 0);
        assert!(
            graph.providers.iter().all(
                |provider| provider.created_at == APPLY_NOW && provider.updated_at == APPLY_NOW
            )
        );
        assert!(
            graph
                .logical_models
                .iter()
                .all(|model| model.revision == 0 && model.created_at == APPLY_NOW)
        );
        assert!(
            graph
                .api_keys
                .iter()
                .any(|key| key.can_reveal && key.secret.is_some())
        );
        assert!(
            graph
                .api_keys
                .iter()
                .any(|key| !key.can_reveal && key.secret.is_none())
        );
        assert!(graph.api_keys.iter().all(|key| {
            key.credit_account.currency == AccountCurrency::Cny
                || key.credit_account.currency == AccountCurrency::Usd
        }));
        assert!(graph.api_keys.iter().all(|key| {
            key.expires_at
                .is_none_or(|expires_at| expires_at > APPLY_NOW)
        }));
        assert_ne!(graph.providers[0].id, 1);
        let debug = format!("{:?}", graph.provider_credentials);
        assert!(!debug.contains("provider-secret"));
        assert!(!debug.contains("cyder-plain-fixture"));
    }

    #[tokio::test]
    async fn apply_graph_self_check_rejects_count_time_and_target_snapshot_tampering() {
        let graph = build_apply_graph(
            fixture_plan().await,
            &clean_target(),
            &secret_encryption(),
            &IdGenerator::new(20),
            APPLY_NOW,
        )
        .expect("fixture should build an apply graph");

        let mut invalid = graph.clone();
        invalid.counts.providers -= 1;
        assert_eq!(
            validate_graph(&invalid),
            Err(PortableConfigApplyPlanError::GraphInvalid)
        );

        let mut invalid = graph.clone();
        invalid.providers[0].created_at += 1;
        assert_eq!(
            validate_graph(&invalid),
            Err(PortableConfigApplyPlanError::GraphInvalid)
        );

        let mut invalid = graph;
        invalid.target_configuration_tables[0].1 = 1;
        assert_eq!(
            validate_graph(&invalid),
            Err(PortableConfigApplyPlanError::GraphInvalid)
        );
    }

    #[tokio::test]
    async fn apply_graph_skips_existing_and_apply_time_expired_keys_without_allocating_them() {
        let plan = fixture_plan().await;
        let plain_digest = hash_api_key("cyder-plain-fixture");
        let mut target = clean_target();
        target.key_verifiers.insert(plain_digest);
        let graph = build_apply_graph(
            plan,
            &target,
            &secret_encryption(),
            &IdGenerator::new(18),
            1_700_000_100_000,
        )
        .expect("key filtering should still produce a valid graph");
        assert_eq!(graph.counts.api_keys, 0);
        assert_eq!(graph.counts.skipped_existing, 1);
        assert_eq!(graph.counts.skipped_expired, 1);
        assert!(graph.api_keys.is_empty());
    }

    #[tokio::test]
    async fn apply_graph_rejects_nonempty_target_before_allocating_or_encrypting() {
        let mut target = clean_target();
        target.tables[0].count = 1;
        assert!(matches!(
            build_apply_graph(
                fixture_plan().await,
                &target,
                &secret_encryption(),
                &IdGenerator::new(19),
                APPLY_NOW,
            ),
            Err(PortableConfigApplyPlanError::TargetChanged)
        ));
    }

    #[test]
    fn fixture_manifest_is_not_part_of_target_identity_graph() {
        let manifest = fixture_manifest();
        assert_eq!(
            manifest.modules.provider_connectivity.providers[0].provider_ref,
            "provider:00000001"
        );
        assert_eq!(
            manifest.modules.physical_model.physical_models[0].model_ref,
            "physical_model:00000001"
        );
    }
}
