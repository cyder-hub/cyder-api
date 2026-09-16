use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use thiserror::Error;
use url::Url;
use uuid::{Variant, Version};

use crate::{
    canonical::{CanonicalJsonBytes, CanonicalJsonCodec, CanonicalJsonError},
    cost::rate_card::CurrencyCode,
    enums::{RequestPatchOperation, RequestPatchPlacement},
    payload::PayloadKind,
    provider::balance::{ProviderBalanceAuthType, ProviderBalanceQueryConfig},
    request_patch::{
        RequestPatchRuleInput, RequestPatchVariantInput, normalize_variant_input_for_replace,
    },
};

use super::*;

const MAX_NAME_CHARS: usize = 255;
const MAX_DESCRIPTION_CHARS: usize = 1_000;
const MAX_REFERENCE_BYTES: usize = 128;
const MAX_URL_BYTES: usize = 4_096;
const MAX_PATH_BYTES: usize = 2_048;
const MAX_TIERS: usize = 32;
const MAX_WINDOWS: usize = 64;
const MAX_ADJUSTMENT_FACTOR_PPM: i64 = 10_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum V2ValidationError {
    #[error("Portable V2 canonical JSON is invalid")]
    InvalidEncoding,
    #[error("Portable V2 container or resource version is unsupported")]
    UnsupportedVersion,
    #[error("Portable V2 module version is unsupported")]
    UnsupportedModuleVersion,
    #[error("Portable V2 manifest identity is invalid")]
    InvalidManifestIdentity,
    #[error("Portable V2 timestamp is invalid")]
    InvalidTimestamp,
    #[error("Portable V2 reference syntax or uniqueness is invalid")]
    InvalidReference,
    #[error("Portable V2 contains a broken or cross-owner reference")]
    BrokenReference,
    #[error("Portable V2 provider or Source structure is invalid")]
    InvalidProvider,
    #[error("Portable V2 Model or Logical Model structure is invalid")]
    InvalidModel,
    #[error("Portable V2 Request Patch structure is invalid")]
    InvalidPatch,
    #[error("Portable V2 pricing or Adjustment structure is invalid")]
    InvalidPricing,
    #[error("Portable V2 downstream API Key structure is invalid")]
    InvalidApiKey,
    #[error("Portable V2 resource exceeds its collection or byte budget")]
    ResourceTooLarge,
}

impl From<CanonicalJsonError> for V2ValidationError {
    fn from(_value: CanonicalJsonError) -> Self {
        Self::InvalidEncoding
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ValidatedV2Manifest(V2Manifest);

impl ValidatedV2Manifest {
    pub fn decode(input: &[u8]) -> Result<Self, V2ValidationError> {
        let manifest = CanonicalJsonCodec::try_new(MAX_RESOURCE_BYTES, 32)?.decode(input)?;
        Self::try_new(manifest)
    }

    pub fn try_new(mut manifest: V2Manifest) -> Result<Self, V2ValidationError> {
        validate_manifest(&manifest)?;
        canonicalize_manifest(&mut manifest);
        Ok(Self(manifest))
    }

    pub fn as_manifest(&self) -> &V2Manifest {
        &self.0
    }

    pub fn into_manifest(self) -> V2Manifest {
        self.0
    }

    pub fn canonical_bytes(&self) -> Result<CanonicalJsonBytes, V2ValidationError> {
        CanonicalJsonCodec::try_new(MAX_RESOURCE_BYTES, 32)?
            .encode(&self.0)
            .map_err(Into::into)
    }
}

pub fn validate_manifest(manifest: &V2Manifest) -> Result<(), V2ValidationError> {
    if manifest.container_version != CONTAINER_VERSION
        || manifest.resource_schema_version != RESOURCE_SCHEMA_VERSION
    {
        return Err(V2ValidationError::UnsupportedVersion);
    }
    validate_uuid_v4(&manifest.manifest_id)?;
    validate_timestamp(manifest.exported_at)?;
    validate_module_versions(&manifest.modules)?;
    validate_count(total_resource_count(&manifest.modules)?)?;

    let graph = validate_providers(&manifest.modules.provider_connectivity)?;
    let models = validate_models(&manifest.modules.physical_model, &graph)?;
    validate_logical_models(&manifest.modules.logical_model, &models)?;
    validate_patch(&manifest.modules.request_patch, &graph, &models)?;
    validate_public_name_registry(&manifest.modules, &graph, &models)?;
    let cards = validate_cost(
        &manifest.modules.cost_configuration,
        &models,
        manifest.exported_at,
    )?;
    validate_model_rate_card_bindings(&manifest.modules.physical_model, &models, &cards)?;
    validate_api_keys(&manifest.modules.downstream_api_key, manifest.exported_at)?;

    CanonicalJsonCodec::try_new(MAX_RESOURCE_BYTES, 32)?.encode(manifest)?;
    Ok(())
}

fn validate_module_versions(modules: &V2ManifestModules) -> Result<(), V2ValidationError> {
    let versions = [
        modules.provider_connectivity.schema_version,
        modules.physical_model.schema_version,
        modules.logical_model.schema_version,
        modules.request_patch.schema_version,
        modules.cost_configuration.schema_version,
        modules.downstream_api_key.schema_version,
    ];
    if versions
        .into_iter()
        .any(|version| version != MODULE_SCHEMA_VERSION)
    {
        return Err(V2ValidationError::UnsupportedModuleVersion);
    }
    Ok(())
}

fn total_resource_count(modules: &V2ManifestModules) -> Result<usize, V2ValidationError> {
    let mut total = 0_usize;
    let mut add = |count: usize| {
        total = total
            .checked_add(count)
            .ok_or(V2ValidationError::ResourceTooLarge)?;
        Ok::<(), V2ValidationError>(())
    };
    add(modules.provider_connectivity.providers.len())?;
    for provider in &modules.provider_connectivity.providers {
        add(provider.sources.len())?;
        add(provider.credentials.len())?;
    }
    add(modules.physical_model.physical_models.len())?;
    add(modules.logical_model.logical_models.len())?;
    add(modules.request_patch.variants.len())?;
    for variant in &modules.request_patch.variants {
        add(variant.rules.len())?;
    }
    add(modules.cost_configuration.rate_cards.len())?;
    add(modules.cost_configuration.pricing_adjustments.len())?;
    for card in &modules.cost_configuration.rate_cards {
        add(card.versions.len())?;
    }
    add(modules.downstream_api_key.api_keys.len())?;
    Ok(total)
}

fn validate_count(count: usize) -> Result<(), V2ValidationError> {
    if count > MAX_RESOURCE_ITEMS {
        Err(V2ValidationError::ResourceTooLarge)
    } else {
        Ok(())
    }
}

struct ProviderGraph<'a> {
    provider_by_ref: BTreeMap<&'a str, &'a V2ProviderResource>,
    source_owner: BTreeMap<&'a str, &'a str>,
}

fn validate_providers(
    module: &V2ProviderConnectivityModule,
) -> Result<ProviderGraph<'_>, V2ValidationError> {
    let mut provider_by_ref = BTreeMap::new();
    let mut source_owner = BTreeMap::new();
    let mut credential_refs = BTreeSet::new();
    let mut provider_keys = BTreeSet::new();
    let mut credential_secrets = BTreeSet::new();

    for provider in &module.providers {
        validate_ref(&provider.provider_ref, "provider")?;
        validate_text(
            &provider.provider_key,
            120,
            V2ValidationError::InvalidProvider,
        )?;
        validate_text(&provider.name, 120, V2ValidationError::InvalidProvider)?;
        if provider_by_ref
            .insert(provider.provider_ref.as_str(), provider)
            .is_some()
            || !provider_keys.insert(provider.provider_key.as_str())
        {
            return Err(V2ValidationError::InvalidReference);
        }
        if let Some(config) = &provider.balance_query_config {
            validate_provider_balance_query(config)?;
        }
        let mut family_set = BTreeSet::new();
        let mut local_sources = BTreeSet::new();
        for source in &provider.sources {
            validate_ref(&source.source_ref, "source")?;
            validate_source(source)?;
            if !local_sources.insert(source.source_ref.as_str())
                || source_owner
                    .insert(source.source_ref.as_str(), provider.provider_ref.as_str())
                    .is_some()
                || !family_set.insert(source.wire_family)
            {
                return Err(V2ValidationError::InvalidProvider);
            }
        }
        if provider
            .default_source_ref
            .as_ref()
            .is_some_and(|source_ref| !local_sources.contains(source_ref.as_str()))
        {
            return Err(V2ValidationError::BrokenReference);
        }
        for credential in &provider.credentials {
            validate_ref(&credential.credential_ref, "provider_credential")?;
            validate_optional_text(
                credential.description.as_deref(),
                500,
                V2ValidationError::InvalidProvider,
            )?;
            validate_text(
                &credential.key_prefix,
                64,
                V2ValidationError::InvalidProvider,
            )?;
            if credential.key_last4.is_empty()
                || credential.key_last4.chars().count() > 4
                || credential.secret.as_str().trim().is_empty()
                || !credential_refs.insert(credential.credential_ref.as_str())
                || !credential_secrets.insert(credential.secret.as_str())
            {
                return Err(V2ValidationError::InvalidProvider);
            }
        }
    }
    Ok(ProviderGraph {
        provider_by_ref,
        source_owner,
    })
}

fn validate_provider_balance_query(
    config: &V2ProviderBalanceQueryConfig,
) -> Result<(), V2ValidationError> {
    let currency =
        CurrencyCode::parse(&config.currency).map_err(|_| V2ValidationError::InvalidProvider)?;
    ProviderBalanceQueryConfig {
        url: config.url.clone(),
        auth_type: match config.auth_type {
            V2ProviderBalanceAuthType::BearerApiKey => ProviderBalanceAuthType::BearerApiKey,
            V2ProviderBalanceAuthType::AnthropicApiKey => ProviderBalanceAuthType::AnthropicApiKey,
            V2ProviderBalanceAuthType::GeminiApiKey => ProviderBalanceAuthType::GeminiApiKey,
            V2ProviderBalanceAuthType::VertexOauth => ProviderBalanceAuthType::VertexOauth,
        },
        currency,
        use_proxy: config.use_proxy,
        expression: config.expression.clone(),
    }
    .validate()
    .map_err(|_| V2ValidationError::InvalidProvider)
}

fn validate_source(source: &V2SourceResource) -> Result<(), V2ValidationError> {
    validate_text(
        &source.base_url,
        MAX_URL_BYTES,
        V2ValidationError::InvalidProvider,
    )?;
    let url = Url::parse(&source.base_url).map_err(|_| V2ValidationError::InvalidProvider)?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(V2ValidationError::InvalidProvider);
    }
    let expected_wire = match source.profile_type {
        V2UpstreamProfileType::Openai
        | V2UpstreamProfileType::OpenaiCompatible
        | V2UpstreamProfileType::GeminiOpenai => V2WireFamily::Openai,
        V2UpstreamProfileType::Responses => V2WireFamily::Responses,
        V2UpstreamProfileType::Anthropic => V2WireFamily::Anthropic,
        V2UpstreamProfileType::Gemini | V2UpstreamProfileType::Vertex => V2WireFamily::Gemini,
    };
    if source.wire_family != expected_wire
        || (source.reported_cost_profile == V2ReportedCostProfile::OpenrouterUsageCostUsd
            && source.profile_type != V2UpstreamProfileType::OpenaiCompatible)
    {
        return Err(V2ValidationError::InvalidProvider);
    }
    let openai_shape = matches!(
        source.profile_type,
        V2UpstreamProfileType::Openai
            | V2UpstreamProfileType::OpenaiCompatible
            | V2UpstreamProfileType::GeminiOpenai
    );
    let operations = [
        (
            source.chat_completions_enabled,
            source.chat_completions_path_override.as_deref(),
        ),
        (
            source.embeddings_enabled,
            source.embeddings_path_override.as_deref(),
        ),
        (
            source.rerank_enabled,
            source.rerank_path_override.as_deref(),
        ),
    ];
    for (_, path) in operations {
        validate_operation_path(path)?;
    }
    if (openai_shape && operations.iter().any(|(enabled, _)| enabled.is_none()))
        || (!openai_shape
            && operations
                .iter()
                .any(|(enabled, path)| enabled.is_some() || path.is_some()))
        || (!matches!(source.profile_type, V2UpstreamProfileType::OpenaiCompatible)
            && openai_shape
            && (source.rerank_enabled != Some(false) || source.rerank_path_override.is_some()))
    {
        return Err(V2ValidationError::InvalidProvider);
    }
    Ok(())
}

struct ModelGraph<'a> {
    by_ref: BTreeMap<&'a str, &'a V2PhysicalModelResource>,
}

fn validate_models<'a>(
    module: &'a V2PhysicalModelModule,
    providers: &ProviderGraph<'_>,
) -> Result<ModelGraph<'a>, V2ValidationError> {
    let mut by_ref = BTreeMap::new();
    let mut public_names = BTreeSet::new();
    for model in &module.physical_models {
        validate_ref(&model.model_ref, "physical_model")?;
        validate_text(
            &model.public_name,
            MAX_NAME_CHARS,
            V2ValidationError::InvalidModel,
        )?;
        validate_text(
            &model.upstream_model_name,
            1_024,
            V2ValidationError::InvalidModel,
        )?;
        if by_ref.insert(model.model_ref.as_str(), model).is_some()
            || !public_names.insert((model.provider_ref.as_str(), model.public_name.as_str()))
            || !providers
                .provider_by_ref
                .contains_key(model.provider_ref.as_str())
        {
            return Err(V2ValidationError::InvalidModel);
        }
        let mut bindings = BTreeSet::new();
        let mut defaults = 0;
        for binding in &model.source_bindings {
            validate_ref(&binding.source_ref, "source")?;
            if !bindings.insert(binding.source_ref.as_str())
                || providers
                    .source_owner
                    .get(binding.source_ref.as_str())
                    .copied()
                    != Some(model.provider_ref.as_str())
            {
                return Err(V2ValidationError::BrokenReference);
            }
            defaults += usize::from(binding.is_default);
        }
        if defaults > 1
            || (model.source_selection_mode == V2SourceSelectionMode::InheritAll
                && !model.source_bindings.is_empty())
            || (model.source_selection_mode == V2SourceSelectionMode::Explicit
                && model.source_bindings.is_empty())
        {
            return Err(V2ValidationError::InvalidModel);
        }
    }
    Ok(ModelGraph { by_ref })
}

fn validate_logical_models(
    module: &V2LogicalModelModule,
    models: &ModelGraph<'_>,
) -> Result<(), V2ValidationError> {
    let mut refs = BTreeSet::new();
    let mut names = BTreeSet::new();
    for logical in &module.logical_models {
        validate_ref(&logical.logical_model_ref, "logical_model")?;
        validate_text(
            &logical.public_name,
            MAX_NAME_CHARS,
            V2ValidationError::InvalidModel,
        )?;
        validate_optional_text(
            logical.description.as_deref(),
            500,
            V2ValidationError::InvalidModel,
        )?;
        let target = models
            .by_ref
            .get(logical.target_model_ref.as_str())
            .ok_or(V2ValidationError::BrokenReference)?;
        if !refs.insert(logical.logical_model_ref.as_str())
            || !names.insert(logical.public_name.as_str())
            || logical.model_kind != target.model_kind
        {
            return Err(V2ValidationError::InvalidModel);
        }
    }
    Ok(())
}

fn validate_patch(
    module: &V2RequestPatchModule,
    providers: &ProviderGraph<'_>,
    models: &ModelGraph<'_>,
) -> Result<(), V2ValidationError> {
    let mut refs = BTreeSet::new();
    let mut identities = BTreeSet::new();
    for variant in &module.variants {
        validate_ref(&variant.variant_ref, "patch_variant")?;
        let source_owner = providers
            .source_owner
            .get(variant.source_ref.as_str())
            .ok_or(V2ValidationError::BrokenReference)?;
        if let Some(model_ref) = &variant.model_ref {
            let model = models
                .by_ref
                .get(model_ref.as_str())
                .ok_or(V2ValidationError::BrokenReference)?;
            if model.provider_ref.as_str() != *source_owner {
                return Err(V2ValidationError::BrokenReference);
            }
        }
        if !refs.insert(variant.variant_ref.as_str())
            || !identities.insert((
                variant.source_ref.as_str(),
                variant.model_ref.as_deref(),
                variant.suffix.as_deref(),
            ))
        {
            return Err(V2ValidationError::InvalidPatch);
        }
        validate_patch_variant_shape(variant)?;
    }
    Ok(())
}

fn validate_public_name_registry(
    modules: &V2ManifestModules,
    providers: &ProviderGraph<'_>,
    models: &ModelGraph<'_>,
) -> Result<(), V2ValidationError> {
    let mut names = BTreeMap::<String, &str>::new();
    for logical in &modules.logical_model.logical_models {
        insert_public_name(
            &mut names,
            logical.public_name.clone(),
            &logical.logical_model_ref,
        )?;
        let model = models
            .by_ref
            .get(logical.target_model_ref.as_str())
            .ok_or(V2ValidationError::BrokenReference)?;
        let source_refs = match model.source_selection_mode {
            V2SourceSelectionMode::InheritAll => providers
                .provider_by_ref
                .get(model.provider_ref.as_str())
                .ok_or(V2ValidationError::BrokenReference)?
                .sources
                .iter()
                .map(|source| source.source_ref.as_str())
                .collect::<BTreeSet<_>>(),
            V2SourceSelectionMode::Explicit => model
                .source_bindings
                .iter()
                .map(|binding| binding.source_ref.as_str())
                .collect::<BTreeSet<_>>(),
        };
        for source_ref in source_refs {
            let suffixes = modules
                .request_patch
                .variants
                .iter()
                .filter(|variant| {
                    variant.source_ref == source_ref
                        && variant
                            .model_ref
                            .as_deref()
                            .is_none_or(|model_ref| model_ref == model.model_ref)
                })
                .filter_map(|variant| variant.suffix.as_deref())
                .collect::<BTreeSet<_>>();
            for suffix in suffixes {
                let source_variant = modules.request_patch.variants.iter().find(|variant| {
                    variant.source_ref == source_ref
                        && variant.model_ref.is_none()
                        && variant.suffix.as_deref() == Some(suffix)
                });
                let model_variant = modules.request_patch.variants.iter().find(|variant| {
                    variant.source_ref == source_ref
                        && variant.model_ref.as_deref() == Some(model.model_ref.as_str())
                        && variant.suffix.as_deref() == Some(suffix)
                });
                let effective = model_variant.or(source_variant);
                if effective.is_some_and(|variant| variant.is_enabled && variant.expose_in_models) {
                    insert_public_name(
                        &mut names,
                        format!("{}-{suffix}", logical.public_name),
                        &logical.logical_model_ref,
                    )?;
                }
            }
        }
    }
    Ok(())
}

fn insert_public_name<'a>(
    registry: &mut BTreeMap<String, &'a str>,
    public_name: String,
    owner_ref: &'a str,
) -> Result<(), V2ValidationError> {
    crate::logical_model::validate_logical_public_name(&public_name)
        .map_err(|_| V2ValidationError::InvalidModel)?;
    if registry
        .insert(public_name, owner_ref)
        .is_some_and(|existing| existing != owner_ref)
    {
        return Err(V2ValidationError::InvalidModel);
    }
    Ok(())
}

pub(super) fn validate_patch_variant_shape(
    variant: &V2PatchVariantResource,
) -> Result<(), V2ValidationError> {
    validate_ref(&variant.variant_ref, "patch_variant")?;
    let rules = variant
        .rules
        .iter()
        .map(v2_patch_rule_input)
        .collect::<Result<Vec<_>, _>>()?;
    let input = RequestPatchVariantInput {
        source_id: 1,
        model_id: variant.model_ref.as_ref().map(|_| 2),
        suffix: variant.suffix.clone(),
        enabled: variant.is_enabled,
        expose_in_models: variant.expose_in_models,
        rules,
    };
    normalize_variant_input_for_replace(&input).map_err(|_| V2ValidationError::InvalidPatch)?;
    Ok(())
}

fn v2_patch_rule_input(
    rule: &V2PatchRuleResource,
) -> Result<RequestPatchRuleInput, V2ValidationError> {
    let placement = match rule.placement {
        V2RequestPatchPlacement::Header => RequestPatchPlacement::Header,
        V2RequestPatchPlacement::Query => RequestPatchPlacement::Query,
        V2RequestPatchPlacement::Body => RequestPatchPlacement::Body,
    };
    let operation = match rule.operation {
        V2RequestPatchOperation::Set => RequestPatchOperation::Set,
        V2RequestPatchOperation::Remove => RequestPatchOperation::Remove,
    };
    let value_json = match &rule.value_json {
        None => None,
        Some(None) => Some(None),
        Some(Some(value)) => Some(Some(
            value
                .to_value()
                .map_err(|_| V2ValidationError::InvalidPatch)?,
        )),
    };
    Ok(RequestPatchRuleInput {
        placement,
        target: rule.target.clone(),
        operation,
        value_json,
        description: rule.description.clone(),
    })
}

struct CardGraph<'a> {
    by_ref: BTreeMap<&'a str, &'a V2RateCardResource>,
}

fn validate_cost<'a>(
    module: &'a V2CostConfigurationModule,
    models: &ModelGraph<'_>,
    exported_at: i64,
) -> Result<CardGraph<'a>, V2ValidationError> {
    let mut by_ref = BTreeMap::new();
    let mut name_keys = BTreeSet::new();
    let mut version_refs = BTreeSet::new();
    for card in &module.rate_cards {
        validate_ref(&card.rate_card_ref, "rate_card")?;
        validate_text(&card.name_key, 120, V2ValidationError::InvalidPricing)?;
        validate_text(&card.name, 120, V2ValidationError::InvalidPricing)?;
        validate_optional_text(
            card.description.as_deref(),
            MAX_DESCRIPTION_CHARS,
            V2ValidationError::InvalidPricing,
        )?;
        if by_ref.insert(card.rate_card_ref.as_str(), card).is_some()
            || !name_keys.insert(card.name_key.as_str())
            || card.versions.len() > 2
        {
            return Err(V2ValidationError::InvalidPricing);
        }
        let mut current = 0;
        let mut future = 0;
        let mut effective = BTreeSet::new();
        for version in &card.versions {
            validate_ref(&version.version_ref, "rate_card_version")?;
            validate_timestamp(version.effective_from)?;
            if !version_refs.insert(version.version_ref.as_str())
                || !effective.insert(version.effective_from)
            {
                return Err(V2ValidationError::InvalidPricing);
            }
            if version.effective_from <= exported_at {
                current += 1;
            } else {
                future += 1;
            }
            validate_pricing_payload(card.model_kind, &version.pricing)?;
        }
        if current > 1 || future > 1 {
            return Err(V2ValidationError::InvalidPricing);
        }
    }

    let mut adjustment_refs = BTreeSet::new();
    let mut windows: BTreeMap<&str, Vec<(i64, i64)>> = BTreeMap::new();
    for adjustment in &module.pricing_adjustments {
        validate_ref(&adjustment.adjustment_ref, "pricing_adjustment")?;
        validate_text(&adjustment.name, 120, V2ValidationError::InvalidPricing)?;
        validate_optional_text(
            adjustment.description.as_deref(),
            MAX_DESCRIPTION_CHARS,
            V2ValidationError::InvalidPricing,
        )?;
        validate_timestamp(adjustment.starts_at)?;
        validate_timestamp(adjustment.ends_at)?;
        if let Some(stopped_at) = adjustment.stopped_at {
            validate_timestamp(stopped_at)?;
        }
        if !adjustment_refs.insert(adjustment.adjustment_ref.as_str())
            || !models.by_ref.contains_key(adjustment.model_ref.as_str())
            || !(0..=MAX_ADJUSTMENT_FACTOR_PPM).contains(&adjustment.factor_ppm)
            || adjustment.starts_at < 0
            || adjustment.starts_at >= adjustment.ends_at
            || adjustment.stopped_at.is_some_and(|stopped| {
                stopped < adjustment.starts_at || stopped >= adjustment.ends_at
            })
        {
            return Err(V2ValidationError::InvalidPricing);
        }
        let effective_end = adjustment.stopped_at.unwrap_or(adjustment.ends_at);
        if effective_end <= exported_at {
            return Err(V2ValidationError::InvalidPricing);
        }
        let model_windows = windows.entry(adjustment.model_ref.as_str()).or_default();
        if model_windows
            .iter()
            .any(|(starts, ends)| adjustment.starts_at < *ends && *starts < effective_end)
        {
            return Err(V2ValidationError::InvalidPricing);
        }
        model_windows.push((adjustment.starts_at, effective_end));
    }
    Ok(CardGraph { by_ref })
}

fn validate_model_rate_card_bindings(
    module: &V2PhysicalModelModule,
    models: &ModelGraph<'_>,
    cards: &CardGraph<'_>,
) -> Result<(), V2ValidationError> {
    for model in &module.physical_models {
        if let Some(card_ref) = &model.current_rate_card_ref {
            let card = cards
                .by_ref
                .get(card_ref.as_str())
                .ok_or(V2ValidationError::BrokenReference)?;
            if card.model_kind != model.model_kind {
                return Err(V2ValidationError::InvalidPricing);
            }
        }
    }
    if models.by_ref.len() != module.physical_models.len() {
        return Err(V2ValidationError::InvalidPricing);
    }
    Ok(())
}

fn validate_pricing_payload(
    model_kind: V2ModelKind,
    pricing: &V2PricingPayload,
) -> Result<(), V2ValidationError> {
    match (&pricing.standard, &pricing.scheduled) {
        (Some(profile), None) => validate_profile(model_kind, profile)?,
        (None, Some(scheduled)) => {
            validate_profile(model_kind, &scheduled.default_profile)?;
            validate_profile(model_kind, &scheduled.alternate_profile)?;
            if profile_shape(&scheduled.default_profile)
                != profile_shape(&scheduled.alternate_profile)
                || scheduled.timezone.parse::<Tz>().is_err()
                || scheduled.windows.is_empty()
                || scheduled.windows.len() > MAX_WINDOWS
            {
                return Err(V2ValidationError::InvalidPricing);
            }
            validate_schedule(&scheduled.windows)?;
        }
        _ => return Err(V2ValidationError::InvalidPricing),
    }
    crate::payload::BoundedPayload::try_encode(PayloadKind::Pricing, pricing)
        .map_err(|_| V2ValidationError::InvalidPricing)?;
    Ok(())
}

fn validate_profile(
    model_kind: V2ModelKind,
    profile: &V2PriceProfile,
) -> Result<(), V2ValidationError> {
    if profile.base.min_total_input_tokens != 0 || profile.tiers.len() > MAX_TIERS {
        return Err(V2ValidationError::InvalidPricing);
    }
    validate_band(model_kind, &profile.base)?;
    let base_meters = meter_shape(&profile.base);
    let mut last = 0;
    for tier in &profile.tiers {
        if tier.min_total_input_tokens <= last || meter_shape(tier) != base_meters {
            return Err(V2ValidationError::InvalidPricing);
        }
        validate_band(model_kind, tier)?;
        last = tier.min_total_input_tokens;
    }
    Ok(())
}

fn validate_band(model_kind: V2ModelKind, band: &V2PriceBand) -> Result<(), V2ValidationError> {
    if band.items.is_empty() || band.items.len() > 7 {
        return Err(V2ValidationError::InvalidPricing);
    }
    let mut meters = BTreeSet::new();
    for item in &band.items {
        let meter_allowed = match model_kind {
            V2ModelKind::Chat => true,
            V2ModelKind::Embedding | V2ModelKind::Rerank => matches!(
                item.meter,
                V2UsageMeter::TokenUncachedInput
                    | V2UsageMeter::RequestCount
                    | V2UsageMeter::ImageInputCount
            ),
        };
        if !meters.insert(item.meter)
            || !meter_allowed
            || item.amount_picos < 0
            || item.pricing_quantity <= 0
            || (item.meter == V2UsageMeter::RequestCount) != item.charge_trigger.is_some()
        {
            return Err(V2ValidationError::InvalidPricing);
        }
    }
    Ok(())
}

fn meter_shape(band: &V2PriceBand) -> Vec<(V2UsageMeter, i64, Option<V2ChargeTrigger>)> {
    let mut shape = band
        .items
        .iter()
        .map(|item| (item.meter, item.pricing_quantity, item.charge_trigger))
        .collect::<Vec<_>>();
    shape.sort_unstable();
    shape
}

fn profile_shape(
    profile: &V2PriceProfile,
) -> Vec<(i64, Vec<(V2UsageMeter, i64, Option<V2ChargeTrigger>)>)> {
    std::iter::once(&profile.base)
        .chain(&profile.tiers)
        .map(|band| (band.min_total_input_tokens, meter_shape(band)))
        .collect()
}

fn validate_schedule(windows: &[V2ScheduleWindow]) -> Result<(), V2ValidationError> {
    let mut expanded = Vec::new();
    for window in windows {
        if !(0..=1_440).contains(&window.start_minute)
            || !(0..=1_440).contains(&window.end_minute)
            || window.start_minute >= window.end_minute
        {
            return Err(V2ValidationError::InvalidPricing);
        }
        let days = selector_days(&window.day_selector)?;
        for day in days {
            if expanded.iter().any(|(existing_day, start, end)| {
                *existing_day == day && window.start_minute < *end && *start < window.end_minute
            }) {
                return Err(V2ValidationError::InvalidPricing);
            }
            expanded.push((day, window.start_minute, window.end_minute));
        }
    }
    Ok(())
}

fn selector_days(selector: &V2DaySelector) -> Result<Vec<i16>, V2ValidationError> {
    let days = match selector {
        V2DaySelector::EveryDay => (1..=7).collect(),
        V2DaySelector::Weekdays => (1..=5).collect(),
        V2DaySelector::Weekends => vec![6, 7],
        V2DaySelector::ExplicitDays { weekdays } => {
            let unique = weekdays.iter().copied().collect::<BTreeSet<_>>();
            if weekdays.is_empty()
                || unique.len() != weekdays.len()
                || unique.iter().any(|day| !(1..=7).contains(day))
            {
                return Err(V2ValidationError::InvalidPricing);
            }
            unique.into_iter().collect()
        }
    };
    Ok(days)
}

fn validate_api_keys(
    module: &V2DownstreamApiKeyModule,
    exported_at: i64,
) -> Result<(), V2ValidationError> {
    let mut refs = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut verifier_digests = BTreeSet::new();
    let mut plaintext_secrets = BTreeSet::new();
    for key in &module.api_keys {
        validate_ref(&key.api_key_ref, "api_key")?;
        validate_text(&key.name, 120, V2ValidationError::InvalidApiKey)?;
        validate_optional_text(
            key.description.as_deref(),
            500,
            V2ValidationError::InvalidApiKey,
        )?;
        if let Some(expires_at) = key.expires_at {
            validate_timestamp(expires_at).map_err(|_| V2ValidationError::InvalidApiKey)?;
        }
        if !refs.insert(key.api_key_ref.as_str())
            || !names.insert(key.name.as_str())
            || key.expires_at.is_some_and(|expires| expires <= exported_at)
        {
            return Err(V2ValidationError::InvalidApiKey);
        }
        match &key.credential {
            V2DownstreamCredential::PlaintextSecret { secret } => {
                if secret.as_str().trim().is_empty() || !plaintext_secrets.insert(secret.as_str()) {
                    return Err(V2ValidationError::InvalidApiKey);
                }
            }
            V2DownstreamCredential::Sha256VerifierV1 {
                digest_hex,
                key_prefix,
                key_last4,
            } => {
                validate_text(key_prefix, 64, V2ValidationError::InvalidApiKey)?;
                if key_last4.is_empty()
                    || key_last4.chars().count() > 4
                    || !verifier_digests.insert(digest_hex.as_str())
                {
                    return Err(V2ValidationError::InvalidApiKey);
                }
            }
        }
    }
    Ok(())
}

fn validate_ref(value: &str, prefix: &str) -> Result<(), V2ValidationError> {
    let Some(suffix) = value
        .strip_prefix(prefix)
        .and_then(|value| value.strip_prefix(':'))
    else {
        return Err(V2ValidationError::InvalidReference);
    };
    if value.len() > MAX_REFERENCE_BYTES
        || suffix.is_empty()
        || !suffix
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        return Err(V2ValidationError::InvalidReference);
    }
    Ok(())
}

fn validate_text(
    value: &str,
    max_chars: usize,
    error: V2ValidationError,
) -> Result<(), V2ValidationError> {
    if value.trim().is_empty()
        || value.trim() != value
        || value.chars().count() > max_chars
        || value.chars().any(char::is_control)
    {
        Err(error)
    } else {
        Ok(())
    }
}

fn validate_optional_text(
    value: Option<&str>,
    max_chars: usize,
    error: V2ValidationError,
) -> Result<(), V2ValidationError> {
    match value {
        Some(value) => validate_text(value, max_chars, error),
        None => Ok(()),
    }
}

fn validate_operation_path(value: Option<&str>) -> Result<(), V2ValidationError> {
    let Some(value) = value else {
        return Ok(());
    };
    let trimmed = value.trim();
    if trimmed.is_empty()
        || value.len() > MAX_PATH_BYTES
        || value.chars().any(char::is_control)
        || trimmed.starts_with('/')
        || trimmed.starts_with("//")
        || trimmed.contains("://")
        || trimmed.contains('?')
        || trimmed.contains('#')
        || trimmed.contains('\\')
        || trimmed.trim_end_matches('/').split('/').any(is_dot_segment)
    {
        Err(V2ValidationError::InvalidProvider)
    } else {
        Ok(())
    }
}

fn is_dot_segment(segment: &str) -> bool {
    let mut rest = segment;
    let mut dot_count = 0_usize;
    while !rest.is_empty() {
        if let Some(tail) = rest.strip_prefix('.') {
            dot_count += 1;
            rest = tail;
        } else if rest
            .get(..3)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("%2e"))
        {
            dot_count += 1;
            rest = &rest[3..];
        } else {
            return false;
        }
    }
    matches!(dot_count, 1 | 2)
}

fn validate_timestamp(value: i64) -> Result<(), V2ValidationError> {
    if value < 0 || DateTime::<Utc>::from_timestamp_millis(value).is_none() {
        Err(V2ValidationError::InvalidTimestamp)
    } else {
        Ok(())
    }
}

fn validate_uuid_v4(value: &str) -> Result<(), V2ValidationError> {
    let uuid =
        uuid::Uuid::parse_str(value).map_err(|_| V2ValidationError::InvalidManifestIdentity)?;
    if uuid.to_string() != value
        || uuid.get_variant() != Variant::RFC4122
        || uuid.get_version() != Some(Version::Random)
    {
        return Err(V2ValidationError::InvalidManifestIdentity);
    }
    Ok(())
}

fn canonicalize_manifest(manifest: &mut V2Manifest) {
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
            .source_bindings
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
    modules
        .cost_configuration
        .rate_cards
        .sort_unstable_by(|left, right| left.rate_card_ref.cmp(&right.rate_card_ref));
    for card in &mut modules.cost_configuration.rate_cards {
        card.versions
            .sort_unstable_by_key(|version| version.effective_from);
        for version in &mut card.versions {
            canonicalize_pricing(&mut version.pricing);
        }
    }
    modules
        .cost_configuration
        .pricing_adjustments
        .sort_unstable_by(|left, right| left.adjustment_ref.cmp(&right.adjustment_ref));
    modules
        .downstream_api_key
        .api_keys
        .sort_unstable_by(|left, right| left.api_key_ref.cmp(&right.api_key_ref));
}

fn canonicalize_pricing(pricing: &mut V2PricingPayload) {
    let canonicalize_profile = |profile: &mut V2PriceProfile| {
        profile.base.items.sort_unstable_by_key(|item| item.meter);
        profile
            .tiers
            .sort_unstable_by_key(|tier| tier.min_total_input_tokens);
        for tier in &mut profile.tiers {
            tier.items.sort_unstable_by_key(|item| item.meter);
        }
    };
    if let Some(profile) = &mut pricing.standard {
        canonicalize_profile(profile);
    }
    if let Some(scheduled) = &mut pricing.scheduled {
        canonicalize_profile(&mut scheduled.default_profile);
        canonicalize_profile(&mut scheduled.alternate_profile);
        for window in &mut scheduled.windows {
            if let V2DaySelector::ExplicitDays { weekdays } = &mut window.day_selector {
                weekdays.sort_unstable();
            }
        }
        scheduled
            .windows
            .sort_unstable_by(|left, right| schedule_key(left).cmp(&schedule_key(right)));
    }
}

fn schedule_key(window: &V2ScheduleWindow) -> (Vec<i16>, i16, i16) {
    (
        selector_days(&window.day_selector).unwrap_or_default(),
        window.start_minute,
        window.end_minute,
    )
}
