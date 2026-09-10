use std::collections::{BTreeMap, BTreeSet};

use http::header::{HeaderName, HeaderValue};
use serde_json::Value;
use url::Url;

use crate::api_key::hash_api_key;

use super::*;

const V1_MAX_CURRENCY_CODE_CHARS: usize = 3;
// These limits are part of the frozen V1 semantic contract.  Keep them local
// to this module instead of borrowing mutable current-domain constants: a
// later Schema/domain change must not change which historical V1 packages are
// legal.
const V1_MAX_LOGICAL_MODEL_NAME_BYTES: usize = 128;
const V1_MAX_LOGICAL_MODEL_DESCRIPTION_CHARS: usize = 500;
const V1_MAX_PATCH_SUFFIX_BYTES: usize = 64;
const V1_MAX_RATE_TIERS: usize = 32;
const V1_MAX_RATE_ITEMS: usize = 7;
const V1_MAX_RATE_TOU_WINDOWS: usize = 64;
const V1_MAX_TOU_MULTIPLIER_PPM: i64 = 10_000_000;
const V1_MAX_PROMOTION_MULTIPLIER_PPM: i64 = 1_000_000;
const V1_MAX_PATCH_VALUE_BYTES: usize = 64 * 1024;

const V1_HARD_FORBIDDEN_HEADERS: &[&str] = &[
    "authorization",
    "proxy-authorization",
    "api-key",
    "x-api-key",
    "x-goog-api-key",
    "anthropic-version",
    "cookie",
    "host",
    "content-length",
    "transfer-encoding",
    "accept-encoding",
    "x-request-id",
    "x-client-request-id",
];
const V1_UNSUPPORTED_OBSERVABILITY_HEADERS: &[&str] = &["traceparent", "tracestate", "baggage"];
const V1_HARD_FORBIDDEN_BODY_TARGETS: &[&str] = &[
    "/model",
    "/stream",
    "/stream_options/include_usage",
    "/store",
    "/previous_response_id",
    "/conversation",
    "/background",
    "/generationConfig/candidateCount",
];
const V1_HARD_FORBIDDEN_QUERY_TARGETS: &[&str] = &["key", "alt"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum V1ValidationCategory {
    Manifest,
    Dependency,
    Domain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum V1ValidationStage {
    Manifest,
    ProviderConnectivity,
    PhysicalModel,
    LogicalModel,
    RequestPatch,
    CostConfiguration,
    DownstreamApiKey,
    Dependencies,
}

impl V1ValidationStage {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Manifest => "manifest",
            Self::ProviderConnectivity => "provider_connectivity",
            Self::PhysicalModel => "physical_model",
            Self::LogicalModel => "logical_model",
            Self::RequestPatch => "request_patch",
            Self::CostConfiguration => "cost_configuration",
            Self::DownstreamApiKey => "downstream_api_key",
            Self::Dependencies => "dependencies",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct V1ValidationFailure {
    pub stage: V1ValidationStage,
    pub error: V1ValidationError,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum V1ValidationError {
    #[error("manifest identity is invalid")]
    InvalidIdentity,
    #[error("manifest version is unsupported")]
    UnsupportedVersion,
    #[error("manifest exported_at is invalid")]
    InvalidExportedAt,
    #[error("manifest module contract is invalid")]
    InvalidModuleContract,
    #[error("manifest resource count is invalid")]
    InvalidCount,
    #[error("manifest package reference is invalid")]
    InvalidReference,
    #[error("manifest reference graph is invalid")]
    InvalidDependency,
    #[error("manifest business value is invalid")]
    InvalidDomain,
}

impl V1ValidationError {
    pub const fn category(&self) -> V1ValidationCategory {
        match self {
            Self::InvalidIdentity
            | Self::UnsupportedVersion
            | Self::InvalidExportedAt
            | Self::InvalidModuleContract
            | Self::InvalidCount => V1ValidationCategory::Manifest,
            Self::InvalidReference | Self::InvalidDependency => V1ValidationCategory::Dependency,
            Self::InvalidDomain => V1ValidationCategory::Domain,
        }
    }
}

pub fn validate_manifest(manifest: &V1Manifest) -> Result<(), V1ValidationError> {
    validate_manifest_detailed(manifest).map_err(|failure| failure.error)
}

pub fn validate_manifest_detailed(manifest: &V1Manifest) -> Result<(), V1ValidationFailure> {
    if manifest.container_version != CONTAINER_VERSION
        || manifest.resource_schema_version != RESOURCE_SCHEMA_VERSION
    {
        return Err(V1ValidationFailure {
            stage: V1ValidationStage::Manifest,
            error: V1ValidationError::UnsupportedVersion,
        });
    }
    if !is_lowercase_uuid_v4(&manifest.manifest_id) {
        return Err(V1ValidationFailure {
            stage: V1ValidationStage::Manifest,
            error: V1ValidationError::InvalidIdentity,
        });
    }
    validate_timestamp(manifest.exported_at).map_err(|_| V1ValidationFailure {
        stage: V1ValidationStage::Manifest,
        error: V1ValidationError::InvalidExportedAt,
    })?;
    validate_provider_module(&manifest.modules.provider_connectivity).map_err(|error| {
        V1ValidationFailure {
            stage: V1ValidationStage::ProviderConnectivity,
            error,
        }
    })?;
    validate_physical_module(&manifest.modules.physical_model).map_err(|error| {
        V1ValidationFailure {
            stage: V1ValidationStage::PhysicalModel,
            error,
        }
    })?;
    validate_logical_module(&manifest.modules.logical_model).map_err(|error| {
        V1ValidationFailure {
            stage: V1ValidationStage::LogicalModel,
            error,
        }
    })?;
    validate_patch_module(&manifest.modules.request_patch).map_err(|error| {
        V1ValidationFailure {
            stage: V1ValidationStage::RequestPatch,
            error,
        }
    })?;
    validate_cost_module(&manifest.modules.cost_configuration).map_err(|error| {
        V1ValidationFailure {
            stage: V1ValidationStage::CostConfiguration,
            error,
        }
    })?;
    validate_key_module(&manifest.modules.downstream_api_key).map_err(|error| {
        V1ValidationFailure {
            stage: V1ValidationStage::DownstreamApiKey,
            error,
        }
    })?;
    validate_dependencies(manifest).map_err(|error| V1ValidationFailure {
        stage: V1ValidationStage::Dependencies,
        error,
    })
}

fn validate_module_version(version: u16) -> Result<(), V1ValidationError> {
    if version == RESOURCE_SCHEMA_VERSION {
        Ok(())
    } else {
        Err(V1ValidationError::UnsupportedVersion)
    }
}

fn ensure_count(count: usize) -> Result<(), V1ValidationError> {
    (count <= MAX_MANIFEST_COUNT)
        .then_some(())
        .ok_or(V1ValidationError::InvalidCount)
}

fn validate_provider_module(
    module: &V1ProviderConnectivityModule,
) -> Result<(), V1ValidationError> {
    validate_module_version(module.schema_version)?;
    ensure_count(module.providers.len())?;
    let mut refs = BTreeSet::new();
    let mut enabled_provider_keys = BTreeSet::new();
    for provider in &module.providers {
        validate_ref(&provider.provider_ref, "provider")?;
        if !refs.insert(provider.provider_ref.clone()) {
            return Err(V1ValidationError::InvalidReference);
        }
        if provider.is_enabled && !enabled_provider_keys.insert(&provider.provider_key) {
            return Err(V1ValidationError::InvalidDomain);
        }
        validate_text(&provider.provider_key, 256)?;
        validate_text(&provider.name, 256)?;
        ensure_count(provider.sources.len())?;
        ensure_count(provider.credentials.len())?;
        let mut source_refs = BTreeSet::new();
        let mut source_families = BTreeSet::new();
        let mut default_count = 0;
        for source in &provider.sources {
            validate_ref(&source.source_ref, "source")?;
            if !source_refs.insert(source.source_ref.clone()) {
                return Err(V1ValidationError::InvalidReference);
            }
            validate_source_contract(source)?;
            if source.is_default {
                default_count += 1;
            }
            if !source_families.insert(source_wire_family(source.profile_type)) {
                return Err(V1ValidationError::InvalidDomain);
            }
            validate_url(&source.base_url)?;
            validate_optional_path(source.chat_completions_path_override.as_deref())?;
            validate_optional_path(source.embeddings_path_override.as_deref())?;
            validate_optional_path(source.rerank_path_override.as_deref())?;
            if let Some(credential_ref) = &source.credential_ref {
                validate_ref(credential_ref, "provider_credential")?;
            }
        }
        if default_count > 1 {
            return Err(V1ValidationError::InvalidDomain);
        }
        let mut credential_refs = BTreeSet::new();
        let mut credential_secrets = BTreeSet::new();
        for credential in &provider.credentials {
            validate_ref(&credential.credential_ref, "provider_credential")?;
            if !credential_refs.insert(credential.credential_ref.clone()) {
                return Err(V1ValidationError::InvalidReference);
            }
            validate_provider_hint(&credential.key_prefix, &credential.key_last4)?;
            validate_optional_text(credential.description.as_deref(), 1_000)?;
            if credential.secret.as_str().trim().is_empty()
                || !credential_secrets.insert(credential.secret.as_str())
            {
                return Err(V1ValidationError::InvalidDomain);
            }
        }
    }
    Ok(())
}

fn validate_physical_module(module: &V1PhysicalModelModule) -> Result<(), V1ValidationError> {
    validate_module_version(module.schema_version)?;
    ensure_count(module.physical_models.len())?;
    let mut refs = BTreeSet::new();
    let mut enabled_model_keys = BTreeSet::new();
    for model in &module.physical_models {
        validate_ref(&model.model_ref, "physical_model")?;
        if !refs.insert(model.model_ref.clone()) {
            return Err(V1ValidationError::InvalidReference);
        }
        validate_ref(&model.provider_ref, "provider")?;
        validate_text(&model.model_name, 512)?;
        validate_optional_text(model.real_model_name.as_deref(), 512)?;
        if model.is_enabled && !enabled_model_keys.insert((&model.provider_ref, &model.model_name))
        {
            return Err(V1ValidationError::InvalidDomain);
        }
        if matches!(
            model.source_selection_mode,
            V1SourceSelectionMode::InheritAll
        ) && !model.source_selections.is_empty()
        {
            return Err(V1ValidationError::InvalidDomain);
        }
        let mut source_refs = BTreeSet::new();
        let mut default_count = 0;
        for selection in &model.source_selections {
            validate_ref(&selection.source_ref, "source")?;
            if !source_refs.insert(selection.source_ref.clone()) {
                return Err(V1ValidationError::InvalidReference);
            }
            default_count += usize::from(selection.is_default);
        }
        if default_count > 1 {
            return Err(V1ValidationError::InvalidDomain);
        }
    }
    Ok(())
}

fn validate_source_contract(source: &V1SourceResource) -> Result<(), V1ValidationError> {
    use V1UpstreamProfileType::{
        Anthropic, Gemini, GeminiOpenai, Openai, OpenaiCompatible, Responses, Vertex,
    };

    let openai_compatible_shape = matches!(
        source.profile_type,
        Openai | OpenaiCompatible | GeminiOpenai
    );
    let operation_flags = [
        source.chat_completions_enabled,
        source.embeddings_enabled,
        source.rerank_enabled,
    ];
    let operation_paths = [
        source.chat_completions_path_override.as_ref(),
        source.embeddings_path_override.as_ref(),
        source.rerank_path_override.as_ref(),
    ];

    if openai_compatible_shape {
        if operation_flags.iter().any(Option::is_none) {
            return Err(V1ValidationError::InvalidDomain);
        }
        if !matches!(source.profile_type, OpenaiCompatible)
            && (source.rerank_enabled != Some(false) || source.rerank_path_override.is_some())
        {
            return Err(V1ValidationError::InvalidDomain);
        }
    } else if operation_flags.iter().any(Option::is_some)
        || operation_paths.iter().any(Option::is_some)
    {
        return Err(V1ValidationError::InvalidDomain);
    }

    if matches!(
        source.reported_cost_profile,
        V1ReportedCostProfile::OpenrouterUsageCostUsd
    ) && !matches!(source.profile_type, OpenaiCompatible)
    {
        return Err(V1ValidationError::InvalidDomain);
    }
    if source.is_default && !source.is_enabled {
        return Err(V1ValidationError::InvalidDomain);
    }

    // Keep the exhaustive match close to the V1 enum so adding a profile to
    // the current runtime cannot silently change the frozen wire behavior.
    let _ = match source.profile_type {
        Openai | OpenaiCompatible | Gemini | Vertex | Anthropic | Responses | GeminiOpenai => (),
    };
    Ok(())
}

fn source_wire_family(profile: V1UpstreamProfileType) -> &'static str {
    match profile {
        V1UpstreamProfileType::Openai
        | V1UpstreamProfileType::OpenaiCompatible
        | V1UpstreamProfileType::GeminiOpenai => "OPENAI",
        V1UpstreamProfileType::Responses => "RESPONSES",
        V1UpstreamProfileType::Anthropic => "ANTHROPIC",
        V1UpstreamProfileType::Gemini | V1UpstreamProfileType::Vertex => "GEMINI",
    }
}

fn validate_logical_module(module: &V1LogicalModelModule) -> Result<(), V1ValidationError> {
    validate_module_version(module.schema_version)?;
    ensure_count(module.logical_models.len())?;
    let mut refs = BTreeSet::new();
    let mut names = BTreeSet::new();
    for model in &module.logical_models {
        validate_ref(&model.logical_model_ref, "logical_model")?;
        if !refs.insert(model.logical_model_ref.clone()) {
            return Err(V1ValidationError::InvalidReference);
        }
        validate_logical_model_name(&model.name)?;
        if !names.insert(&model.name) {
            return Err(V1ValidationError::InvalidDomain);
        }
        validate_optional_text(
            model.description.as_deref(),
            V1_MAX_LOGICAL_MODEL_DESCRIPTION_CHARS,
        )?;
        validate_ref(&model.target_model_ref, "physical_model")?;
    }
    Ok(())
}

fn validate_logical_model_name(value: &str) -> Result<(), V1ValidationError> {
    if value.is_empty() {
        return Err(V1ValidationError::InvalidDomain);
    }
    if value.len() > V1_MAX_LOGICAL_MODEL_NAME_BYTES
        || !value.is_ascii()
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        || !value
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        || !value
            .as_bytes()
            .last()
            .is_some_and(u8::is_ascii_alphanumeric)
    {
        return Err(V1ValidationError::InvalidDomain);
    }
    Ok(())
}

fn validate_patch_module(module: &V1RequestPatchModule) -> Result<(), V1ValidationError> {
    validate_module_version(module.schema_version)?;
    ensure_count(module.variants.len())?;
    let mut refs = BTreeSet::new();
    let mut variant_keys = BTreeSet::new();
    let mut all_rule_refs = BTreeSet::new();
    for variant in &module.variants {
        validate_ref(&variant.variant_ref, "patch_variant")?;
        if !refs.insert(variant.variant_ref.clone()) {
            return Err(V1ValidationError::InvalidReference);
        }
        validate_ref(&variant.source_ref, "source")?;
        if let Some(model_ref) = &variant.model_ref {
            validate_ref(model_ref, "physical_model")?;
        }
        validate_patch_suffix(variant.suffix.as_deref())?;
        if variant.expose_in_models && (variant.suffix.is_none() || !variant.is_enabled) {
            return Err(V1ValidationError::InvalidDomain);
        }
        if !variant_keys.insert((
            &variant.source_ref,
            variant.model_ref.as_deref(),
            variant.suffix.as_deref(),
        )) {
            return Err(V1ValidationError::InvalidDomain);
        }
        ensure_count(variant.rules.len())?;
        if variant.suffix.is_none() && variant.rules.is_empty() {
            return Err(V1ValidationError::InvalidDomain);
        }
        if variant.suffix.is_some()
            && variant.model_ref.is_none()
            && variant.is_enabled
            && variant.rules.is_empty()
        {
            return Err(V1ValidationError::InvalidDomain);
        }
        if variant.suffix.is_some() && variant.model_ref.is_some() && !variant.is_enabled {
            // A disabled model-specific suffix is a persisted no-op and may
            // intentionally have no rules in the current domain.
        } else if variant.suffix.is_some()
            && variant.model_ref.is_some()
            && variant.is_enabled
            && variant.rules.is_empty()
        {
            let inherits_source_rules = module.variants.iter().any(|candidate| {
                candidate.source_ref == variant.source_ref
                    && candidate.model_ref.is_none()
                    && candidate.suffix == variant.suffix
                    && candidate.is_enabled
                    && !candidate.rules.is_empty()
            });
            if !inherits_source_rules {
                return Err(V1ValidationError::InvalidDomain);
            }
        } else if variant.rules.is_empty() {
            return Err(V1ValidationError::InvalidDomain);
        }
        let mut rule_refs = BTreeSet::new();
        let mut rule_identities = BTreeSet::new();
        let mut body_targets: Vec<String> = Vec::new();
        for rule in &variant.rules {
            validate_ref(&rule.rule_ref, "patch_rule")?;
            if !rule_refs.insert(rule.rule_ref.clone()) || !all_rule_refs.insert(&rule.rule_ref) {
                return Err(V1ValidationError::InvalidReference);
            }
            validate_text(&rule.target, 512)?;
            let target = validate_patch_target(rule.placement, &rule.target)?;
            validate_optional_text(rule.description.as_deref(), 1_000)?;
            if !rule_identities.insert((patch_placement_key(rule.placement), target.clone())) {
                return Err(V1ValidationError::InvalidDomain);
            }
            if rule.placement == V1RequestPatchPlacement::Body {
                if body_targets
                    .iter()
                    .any(|other| is_body_ancestor_or_descendant(&target, other))
                {
                    return Err(V1ValidationError::InvalidDomain);
                }
                body_targets.push(target);
            }
            validate_patch_value(rule.placement, rule.operation, &rule.value_json)?;
        }
    }
    for (index, lower) in module.variants.iter().enumerate() {
        for higher in module.variants.iter().skip(index + 1) {
            if patch_variants_can_compose(lower, higher)
                && lower.rules.iter().any(|lower_rule| {
                    lower_rule.placement == V1RequestPatchPlacement::Body
                        && higher.rules.iter().any(|higher_rule| {
                            higher_rule.placement == V1RequestPatchPlacement::Body
                                && is_body_ancestor_or_descendant(
                                    &lower_rule.target,
                                    &higher_rule.target,
                                )
                        })
                })
            {
                return Err(V1ValidationError::InvalidDomain);
            }
        }
    }
    Ok(())
}

fn patch_variants_can_compose(
    left: &V1PatchVariantResource,
    right: &V1PatchVariantResource,
) -> bool {
    left.is_enabled
        && right.is_enabled
        && left.source_ref == right.source_ref
        && (left.model_ref.is_none()
            || right.model_ref.is_none()
            || left.model_ref == right.model_ref)
        && (left.suffix.is_none() || right.suffix.is_none() || left.suffix == right.suffix)
}

fn validate_patch_target(
    placement: V1RequestPatchPlacement,
    target: &str,
) -> Result<String, V1ValidationError> {
    if target.is_empty() || target.trim().is_empty() || target.trim() != target {
        return Err(V1ValidationError::InvalidDomain);
    }
    match placement {
        V1RequestPatchPlacement::Header => {
            let normalized = target.to_ascii_lowercase();
            if normalized != target
                || HeaderName::from_bytes(target.as_bytes()).is_err()
                || V1_HARD_FORBIDDEN_HEADERS.contains(&target)
                || is_request_id_header(target)
                || V1_UNSUPPORTED_OBSERVABILITY_HEADERS.contains(&target)
            {
                return Err(V1ValidationError::InvalidDomain);
            }
        }
        V1RequestPatchPlacement::Query => {
            if target.chars().any(|character| {
                character.is_control()
                    || character.is_whitespace()
                    || matches!(character, '&' | '=' | '#' | '?')
            }) || V1_HARD_FORBIDDEN_QUERY_TARGETS
                .iter()
                .any(|reserved| target.eq_ignore_ascii_case(reserved))
            {
                return Err(V1ValidationError::InvalidDomain);
            }
        }
        V1RequestPatchPlacement::Body => {
            validate_json_pointer(target)?;
            if V1_HARD_FORBIDDEN_BODY_TARGETS
                .iter()
                .any(|reserved| body_path_overlaps(target, reserved))
            {
                return Err(V1ValidationError::InvalidDomain);
            }
        }
    }
    Ok(target.to_string())
}

fn validate_patch_value(
    placement: V1RequestPatchPlacement,
    operation: V1RequestPatchOperation,
    value_json: &Option<Option<Value>>,
) -> Result<(), V1ValidationError> {
    match operation {
        V1RequestPatchOperation::Remove => {
            if !matches!(value_json, Some(None)) {
                return Err(V1ValidationError::InvalidDomain);
            }
        }
        V1RequestPatchOperation::Set => {
            let value = match value_json {
                Some(Some(value)) => value,
                Some(None) => &Value::Null,
                None => return Err(V1ValidationError::InvalidDomain),
            };
            if matches!(placement, V1RequestPatchPlacement::Header) {
                let rendered = json_scalar_to_string(value)?;
                HeaderValue::from_str(&rendered).map_err(|_| V1ValidationError::InvalidDomain)?;
            } else if matches!(placement, V1RequestPatchPlacement::Query) {
                json_scalar_to_string(value)?;
            }
            validate_json_value(value)?;
        }
    }
    Ok(())
}

fn json_scalar_to_string(value: &Value) -> Result<String, V1ValidationError> {
    match value {
        Value::Null => Ok("null".to_string()),
        Value::Bool(value) => Ok(value.to_string()),
        Value::Number(value) => Ok(value.to_string()),
        Value::String(value) => Ok(value.clone()),
        Value::Array(_) | Value::Object(_) => Err(V1ValidationError::InvalidDomain),
    }
}

fn validate_json_pointer(target: &str) -> Result<(), V1ValidationError> {
    if !target.starts_with('/') {
        return Err(V1ValidationError::InvalidDomain);
    }
    for segment in target.split('/').skip(1) {
        let mut characters = segment.chars();
        while let Some(character) = characters.next() {
            if character == '~' && !matches!(characters.next(), Some('0') | Some('1')) {
                return Err(V1ValidationError::InvalidDomain);
            }
        }
    }
    Ok(())
}

fn is_request_id_header(target: &str) -> bool {
    target == "request-id"
        || target.ends_with("-request-id")
        || matches!(target, "x-amzn-requestid" | "x-amz-request-id")
}

fn body_path_overlaps(left: &str, right: &str) -> bool {
    left == right
        || left
            .strip_prefix(right)
            .is_some_and(|suffix| suffix.starts_with('/'))
        || right
            .strip_prefix(left)
            .is_some_and(|suffix| suffix.starts_with('/'))
}

fn is_body_ancestor_or_descendant(left: &str, right: &str) -> bool {
    left != right
        && (left
            .strip_prefix(right)
            .is_some_and(|suffix| suffix.starts_with('/'))
            || right
                .strip_prefix(left)
                .is_some_and(|suffix| suffix.starts_with('/')))
}

fn validate_patch_suffix(suffix: Option<&str>) -> Result<(), V1ValidationError> {
    let Some(suffix) = suffix else {
        return Ok(());
    };
    if suffix.is_empty()
        || suffix.len() > V1_MAX_PATCH_SUFFIX_BYTES
        || suffix.starts_with('-')
        || suffix.ends_with('-')
        || suffix.contains("--")
        || suffix
            .bytes()
            .any(|byte| !byte.is_ascii_lowercase() && !byte.is_ascii_digit() && byte != b'-')
    {
        return Err(V1ValidationError::InvalidDomain);
    }
    Ok(())
}

const fn patch_placement_key(placement: V1RequestPatchPlacement) -> &'static str {
    match placement {
        V1RequestPatchPlacement::Header => "HEADER",
        V1RequestPatchPlacement::Query => "QUERY",
        V1RequestPatchPlacement::Body => "BODY",
    }
}

fn validate_cost_module(module: &V1CostConfigurationModule) -> Result<(), V1ValidationError> {
    validate_module_version(module.schema_version)?;
    ensure_count(module.rate_cards.len())?;
    ensure_count(module.model_bindings.len())?;
    ensure_count(module.promotions.len())?;
    let mut card_refs = BTreeSet::new();
    let mut card_name_keys = BTreeSet::new();
    let mut version_refs = BTreeSet::new();
    for card in &module.rate_cards {
        validate_ref(&card.rate_card_ref, "rate_card")?;
        if !card_refs.insert(card.rate_card_ref.clone()) {
            return Err(V1ValidationError::InvalidReference);
        }
        if card.name.trim().is_empty() {
            return Err(V1ValidationError::InvalidDomain);
        }
        validate_text(&card.name, 120)?;
        validate_text(&card.name_key, 256)?;
        if !card_name_keys.insert(&card.name_key) {
            return Err(V1ValidationError::InvalidDomain);
        }
        validate_optional_text(card.description.as_deref(), 1_000)?;
        if card.currency_code.len() != V1_MAX_CURRENCY_CODE_CHARS
            || !card
                .currency_code
                .bytes()
                .all(|byte| byte.is_ascii_uppercase())
        {
            return Err(V1ValidationError::InvalidDomain);
        }
        ensure_count(card.versions.len())?;
        let mut version_numbers = BTreeSet::new();
        let mut draft_count = 0;
        let mut published_effective_from = BTreeSet::new();
        for version in &card.versions {
            validate_ref(&version.version_ref, "rate_version")?;
            if !version_refs.insert(&version.version_ref) {
                return Err(V1ValidationError::InvalidReference);
            }
            if version.version_number <= 0 || !version_numbers.insert(version.version_number) {
                return Err(V1ValidationError::InvalidDomain);
            }
            if let Some(effective_from) = version.effective_from {
                validate_timestamp(effective_from)?;
            }
            match version.state {
                V1RateVersionState::Draft => {
                    draft_count += 1;
                }
                V1RateVersionState::Published | V1RateVersionState::Cancelled => {
                    if version.effective_from.is_none() || version.base.is_none() {
                        return Err(V1ValidationError::InvalidDomain);
                    }
                }
            }
            if version.state == V1RateVersionState::Published
                && version
                    .base
                    .as_ref()
                    .is_none_or(|base| base.items.is_empty())
            {
                return Err(V1ValidationError::InvalidDomain);
            }
            if version.state == V1RateVersionState::Published
                && !published_effective_from.insert(version.effective_from)
            {
                return Err(V1ValidationError::InvalidDomain);
            }
            validate_price_band(version.base.as_ref(), card.model_kind, true)?;
            if version.base.is_none() && !version.tiers.is_empty() {
                return Err(V1ValidationError::InvalidDomain);
            }
            if version.tiers.len() > V1_MAX_RATE_TIERS {
                return Err(V1ValidationError::InvalidCount);
            }
            let mut last_threshold = 0;
            for band in &version.tiers {
                if band.min_total_input_tokens <= 0 || band.min_total_input_tokens <= last_threshold
                {
                    return Err(V1ValidationError::InvalidDomain);
                }
                last_threshold = band.min_total_input_tokens;
                validate_price_band(Some(band), card.model_kind, false)?;
            }
            if let Some(base) = &version.base {
                for tier in &version.tiers {
                    if !price_band_shape_matches(base, tier) {
                        return Err(V1ValidationError::InvalidDomain);
                    }
                }
            }
            if version.time_windows.len() > V1_MAX_RATE_TOU_WINDOWS {
                return Err(V1ValidationError::InvalidCount);
            }
            for (index, window) in version.time_windows.iter().enumerate() {
                if !(1..=7).contains(&window.weekday)
                    || !(0..=1_440).contains(&window.start_minute)
                    || !(0..=1_440).contains(&window.end_minute)
                    || window.start_minute >= window.end_minute
                    || !(0..=V1_MAX_TOU_MULTIPLIER_PPM).contains(&window.multiplier_ppm)
                {
                    return Err(V1ValidationError::InvalidDomain);
                }
                if version.time_windows.iter().take(index).any(|other| {
                    other.weekday == window.weekday
                        && window.start_minute < other.end_minute
                        && other.start_minute < window.end_minute
                }) {
                    return Err(V1ValidationError::InvalidDomain);
                }
            }
        }
        if draft_count > 1 {
            return Err(V1ValidationError::InvalidDomain);
        }
    }
    let mut bound_models = BTreeSet::new();
    for binding in &module.model_bindings {
        validate_ref(&binding.model_ref, "physical_model")?;
        validate_ref(&binding.rate_card_ref, "rate_card")?;
        if !bound_models.insert(&binding.model_ref) {
            return Err(V1ValidationError::InvalidDomain);
        }
    }
    let mut promotion_refs = BTreeSet::new();
    for promotion in &module.promotions {
        validate_ref(&promotion.promotion_ref, "promotion")?;
        if !promotion_refs.insert(promotion.promotion_ref.clone()) {
            return Err(V1ValidationError::InvalidReference);
        }
        validate_text(&promotion.name, 120)?;
        if promotion.name.trim().is_empty() {
            return Err(V1ValidationError::InvalidDomain);
        }
        validate_optional_text(promotion.description.as_deref(), 1_000)?;
        validate_ref(
            &promotion.target_ref,
            match promotion.scope {
                V1PromotionScope::Provider => "provider",
                V1PromotionScope::Model => "physical_model",
            },
        )?;
        if !(0..=V1_MAX_PROMOTION_MULTIPLIER_PPM).contains(&promotion.multiplier_ppm) {
            return Err(V1ValidationError::InvalidDomain);
        }
        validate_timestamp(promotion.starts_at)?;
        if let Some(ends_at) = promotion.ends_at {
            validate_timestamp(ends_at)?;
            if ends_at <= promotion.starts_at {
                return Err(V1ValidationError::InvalidDomain);
            }
        }
        if promotion.cancelled_at.is_some() && promotion.terminated_at.is_some() {
            return Err(V1ValidationError::InvalidDomain);
        }
        if let Some(cancelled_at) = promotion.cancelled_at {
            validate_timestamp(cancelled_at)?;
            if cancelled_at >= promotion.starts_at {
                return Err(V1ValidationError::InvalidDomain);
            }
        }
        if let Some(terminated_at) = promotion.terminated_at {
            validate_timestamp(terminated_at)?;
            if promotion.ends_at != Some(terminated_at) {
                return Err(V1ValidationError::InvalidDomain);
            }
        }
    }
    for (index, left) in module.promotions.iter().enumerate() {
        for right in module.promotions.iter().skip(index + 1) {
            if left.cancelled_at.is_none()
                && right.cancelled_at.is_none()
                && left.scope == right.scope
                && left.target_ref == right.target_ref
                && promotion_intervals_overlap(left, right)
            {
                return Err(V1ValidationError::InvalidDomain);
            }
        }
    }
    Ok(())
}

fn promotion_intervals_overlap(left: &V1PromotionResource, right: &V1PromotionResource) -> bool {
    right.ends_at.is_none_or(|end| left.starts_at < end)
        && left.ends_at.is_none_or(|end| right.starts_at < end)
}

fn validate_price_band(
    band: Option<&V1PriceBandResource>,
    model_kind: V1ModelKind,
    base: bool,
) -> Result<(), V1ValidationError> {
    let Some(band) = band else { return Ok(()) };
    if band.min_total_input_tokens < 0 || (base && band.min_total_input_tokens != 0) {
        return Err(V1ValidationError::InvalidDomain);
    }
    if band.items.len() > V1_MAX_RATE_ITEMS {
        return Err(V1ValidationError::InvalidCount);
    }
    let mut meters = BTreeSet::new();
    for item in &band.items {
        validate_text(&item.meter, 128)?;
        if !meters.insert(&item.meter) || !is_known_meter(&item.meter) {
            return Err(V1ValidationError::InvalidDomain);
        }
        if !is_meter_applicable(model_kind, &item.meter) {
            return Err(V1ValidationError::InvalidDomain);
        }
        if item.pricing_quantity <= 0 || item.amount_picos < 0 {
            return Err(V1ValidationError::InvalidDomain);
        }
        if let Some(trigger) = &item.charge_trigger {
            if !matches!(trigger.as_str(), "UPSTREAM_SUCCESS" | "UPSTREAM_DISPATCHED") {
                return Err(V1ValidationError::InvalidDomain);
            }
        }
        if item.meter == "request.count" && item.charge_trigger.is_none() {
            return Err(V1ValidationError::InvalidDomain);
        }
    }
    Ok(())
}

fn is_known_meter(meter: &str) -> bool {
    matches!(
        meter,
        "token.uncached_input"
            | "token.cache_write"
            | "token.cache_read"
            | "token.output"
            | "request.count"
            | "image.input_count"
            | "image.output_count"
    )
}

fn is_meter_applicable(model_kind: V1ModelKind, meter: &str) -> bool {
    match model_kind {
        V1ModelKind::Chat => is_known_meter(meter),
        V1ModelKind::Embedding | V1ModelKind::Rerank => matches!(
            meter,
            "token.uncached_input" | "request.count" | "image.input_count"
        ),
    }
}

fn price_band_shape_matches(base: &V1PriceBandResource, tier: &V1PriceBandResource) -> bool {
    let base_meters = base
        .items
        .iter()
        .map(|item| (&item.meter, item.charge_trigger.as_deref()))
        .collect::<BTreeMap<_, _>>();
    let tier_meters = tier
        .items
        .iter()
        .map(|item| (&item.meter, item.charge_trigger.as_deref()))
        .collect::<BTreeMap<_, _>>();
    base_meters.keys().eq(tier_meters.keys())
        && request_charge_trigger(base) == request_charge_trigger(tier)
}

fn request_charge_trigger<'a>(band: &'a V1PriceBandResource) -> Option<Option<&'a str>> {
    band.items
        .iter()
        .find(|item| item.meter == "request.count")
        .map(|item| item.charge_trigger.as_deref())
}

fn validate_key_module(module: &V1DownstreamApiKeyModule) -> Result<(), V1ValidationError> {
    validate_module_version(module.schema_version)?;
    ensure_count(module.api_keys.len())?;
    let mut refs = BTreeSet::new();
    let mut verifiers = BTreeSet::new();
    for key in &module.api_keys {
        validate_ref(&key.api_key_ref, "downstream_api_key")?;
        if !refs.insert(key.api_key_ref.clone()) {
            return Err(V1ValidationError::InvalidReference);
        }
        validate_text(&key.name, 256)?;
        validate_optional_text(key.description.as_deref(), 1_000)?;
        if let Some(expires_at) = key.expires_at {
            validate_timestamp(expires_at)?;
        }
        let verifier = match &key.credential {
            V1SecretCredential::PlaintextSecret { secret }
                if secret.as_str().chars().count() < 3 =>
            {
                return Err(V1ValidationError::InvalidDomain);
            }
            V1SecretCredential::PlaintextSecret { secret } => hash_api_key(secret.as_str()),
            V1SecretCredential::Sha256VerifierV1 {
                digest_hex,
                key_prefix,
                key_last4,
            } => {
                if digest_hex.as_str().len() != 64
                    || !digest_hex
                        .as_str()
                        .bytes()
                        .all(|byte| byte.is_ascii_hexdigit())
                    || digest_hex.as_str() != digest_hex.as_str().to_ascii_lowercase()
                {
                    return Err(V1ValidationError::InvalidDomain);
                }
                validate_hint(key_prefix, key_last4)?;
                digest_hex.as_str().to_string()
            }
        };
        if !verifiers.insert(verifier) {
            return Err(V1ValidationError::InvalidDomain);
        }
    }
    Ok(())
}

fn validate_dependencies(manifest: &V1Manifest) -> Result<(), V1ValidationError> {
    let providers = manifest
        .modules
        .provider_connectivity
        .providers
        .iter()
        .map(|item| item.provider_ref.as_str())
        .collect::<BTreeSet<_>>();
    let mut sources = BTreeMap::new();
    for provider in &manifest.modules.provider_connectivity.providers {
        for source in &provider.sources {
            if sources
                .insert(source.source_ref.as_str(), provider.provider_ref.as_str())
                .is_some()
            {
                return Err(V1ValidationError::InvalidDependency);
            }
            if let Some(credential_ref) = &source.credential_ref {
                if !provider
                    .credentials
                    .iter()
                    .any(|item| item.credential_ref == *credential_ref)
                {
                    return Err(V1ValidationError::InvalidDependency);
                }
            }
        }
    }
    let physical = manifest
        .modules
        .physical_model
        .physical_models
        .iter()
        .map(|item| (item.model_ref.as_str(), item.model_kind))
        .collect::<BTreeMap<_, _>>();
    let rate_cards = manifest
        .modules
        .cost_configuration
        .rate_cards
        .iter()
        .map(|item| (item.rate_card_ref.as_str(), item.model_kind))
        .collect::<BTreeMap<_, _>>();
    for model in &manifest.modules.physical_model.physical_models {
        if !providers.contains(model.provider_ref.as_str()) {
            return Err(V1ValidationError::InvalidDependency);
        }
        for selection in &model.source_selections {
            if sources.get(selection.source_ref.as_str()) != Some(&model.provider_ref.as_str()) {
                return Err(V1ValidationError::InvalidDependency);
            }
        }
    }
    for logical in &manifest.modules.logical_model.logical_models {
        let Some(target_kind) = physical.get(logical.target_model_ref.as_str()) else {
            return Err(V1ValidationError::InvalidDependency);
        };
        if *target_kind != logical.model_kind {
            return Err(V1ValidationError::InvalidDomain);
        }
    }
    let variants = &manifest.modules.request_patch.variants;
    for variant in variants {
        let Some(provider_ref) = sources.get(variant.source_ref.as_str()) else {
            return Err(V1ValidationError::InvalidDependency);
        };
        if let Some(model_ref) = &variant.model_ref {
            let Some(model) = manifest
                .modules
                .physical_model
                .physical_models
                .iter()
                .find(|item| item.model_ref == *model_ref)
            else {
                return Err(V1ValidationError::InvalidDependency);
            };
            if model.provider_ref != *provider_ref {
                return Err(V1ValidationError::InvalidDependency);
            }
        }
    }
    for binding in &manifest.modules.cost_configuration.model_bindings {
        let Some(model_kind) = physical.get(binding.model_ref.as_str()) else {
            return Err(V1ValidationError::InvalidDependency);
        };
        let Some(rate_card_kind) = rate_cards.get(binding.rate_card_ref.as_str()) else {
            return Err(V1ValidationError::InvalidDependency);
        };
        if model_kind != rate_card_kind {
            return Err(V1ValidationError::InvalidDomain);
        }
    }
    for promotion in &manifest.modules.cost_configuration.promotions {
        let expected_kind = match promotion.scope {
            V1PromotionScope::Provider => "provider",
            V1PromotionScope::Model => "physical_model",
        };
        validate_ref(&promotion.target_ref, expected_kind)?;
        let target_exists = match promotion.scope {
            V1PromotionScope::Provider => providers.contains(promotion.target_ref.as_str()),
            V1PromotionScope::Model => physical.contains_key(promotion.target_ref.as_str()),
        };
        if !target_exists {
            return Err(V1ValidationError::InvalidDependency);
        }
    }
    validate_logical_public_name_registry(manifest)
}

fn validate_logical_public_name_registry(manifest: &V1Manifest) -> Result<(), V1ValidationError> {
    let providers = manifest
        .modules
        .provider_connectivity
        .providers
        .iter()
        .map(|provider| (provider.provider_ref.as_str(), provider))
        .collect::<BTreeMap<_, _>>();
    let physical_models = manifest
        .modules
        .physical_model
        .physical_models
        .iter()
        .map(|model| (model.model_ref.as_str(), model))
        .collect::<BTreeMap<_, _>>();
    let variants = &manifest.modules.request_patch.variants;
    let mut public_names = BTreeMap::<String, &str>::new();

    for logical in &manifest.modules.logical_model.logical_models {
        insert_public_name(
            &mut public_names,
            logical.name.clone(),
            &logical.logical_model_ref,
        )?;
        let target = physical_models
            .get(logical.target_model_ref.as_str())
            .ok_or(V1ValidationError::InvalidDependency)?;
        let provider = providers
            .get(target.provider_ref.as_str())
            .ok_or(V1ValidationError::InvalidDependency)?;
        let source_refs = match target.source_selection_mode {
            V1SourceSelectionMode::InheritAll => provider
                .sources
                .iter()
                .map(|source| source.source_ref.as_str())
                .collect::<BTreeSet<_>>(),
            V1SourceSelectionMode::Explicit => target
                .source_selections
                .iter()
                .map(|selection| selection.source_ref.as_str())
                .collect::<BTreeSet<_>>(),
        };

        for source_ref in source_refs {
            let suffixes = variants
                .iter()
                .filter(|variant| {
                    variant.source_ref == source_ref
                        && variant
                            .model_ref
                            .as_deref()
                            .is_none_or(|model_ref| model_ref == target.model_ref)
                })
                .filter_map(|variant| variant.suffix.as_deref())
                .collect::<BTreeSet<_>>();
            for suffix in suffixes {
                let source_variant = variants.iter().find(|variant| {
                    variant.source_ref == source_ref
                        && variant.model_ref.is_none()
                        && variant.suffix.as_deref() == Some(suffix)
                });
                let model_variant = variants.iter().find(|variant| {
                    variant.source_ref == source_ref
                        && variant.model_ref.as_deref() == Some(target.model_ref.as_str())
                        && variant.suffix.as_deref() == Some(suffix)
                });
                let suffix_is_active = match model_variant {
                    Some(model_variant) => model_variant.is_enabled,
                    None => source_variant.is_some_and(|variant| variant.is_enabled),
                };
                if suffix_is_active {
                    insert_public_name(
                        &mut public_names,
                        format!("{}-{suffix}", logical.name),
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
    logical_ref: &'a str,
) -> Result<(), V1ValidationError> {
    crate::logical_model::validate_logical_public_name(&public_name)
        .map_err(|_| V1ValidationError::InvalidDomain)?;
    if registry
        .insert(public_name, logical_ref)
        .is_some_and(|owner| owner != logical_ref)
    {
        return Err(V1ValidationError::InvalidDomain);
    }
    Ok(())
}

fn validate_ref(reference: &str, expected_kind: &str) -> Result<(), V1ValidationError> {
    let Some((kind, ordinal)) = reference.split_once(':') else {
        return Err(V1ValidationError::InvalidReference);
    };
    if kind != expected_kind
        || ordinal.len() != 8
        || ordinal.as_bytes().iter().any(|byte| !byte.is_ascii_digit())
        || ordinal == "00000000"
    {
        return Err(V1ValidationError::InvalidReference);
    }
    Ok(())
}

fn validate_hint(prefix: &str, last4: &str) -> Result<(), V1ValidationError> {
    if prefix.is_empty()
        || prefix.len() > 32
        || last4.len() != 4
        || prefix.chars().any(char::is_control)
        || last4.chars().any(char::is_control)
    {
        return Err(V1ValidationError::InvalidDomain);
    }
    Ok(())
}

fn validate_provider_hint(prefix: &str, last4: &str) -> Result<(), V1ValidationError> {
    if prefix.chars().count() > 32
        || last4.chars().count() > 4
        || prefix.chars().any(char::is_control)
        || last4.chars().any(char::is_control)
    {
        return Err(V1ValidationError::InvalidDomain);
    }
    Ok(())
}

fn validate_text(value: &str, max_chars: usize) -> Result<(), V1ValidationError> {
    if value.is_empty() || value.chars().count() > max_chars || value.chars().any(char::is_control)
    {
        Err(V1ValidationError::InvalidDomain)
    } else {
        Ok(())
    }
}

fn validate_optional_text(value: Option<&str>, max_chars: usize) -> Result<(), V1ValidationError> {
    value.map_or(Ok(()), |value| validate_text(value, max_chars))
}

fn validate_optional_path(value: Option<&str>) -> Result<(), V1ValidationError> {
    value.map_or(Ok(()), |value| {
        let trimmed = value.trim();
        if trimmed.is_empty()
            || value.len() > 512
            || value.chars().any(char::is_control)
            || trimmed.starts_with('/')
            || trimmed.starts_with("//")
            || trimmed.contains("://")
            || trimmed.contains('?')
            || trimmed.contains('#')
            || trimmed.contains('\\')
            || trimmed.trim_end_matches('/').split('/').any(is_dot_segment)
        {
            Err(V1ValidationError::InvalidDomain)
        } else {
            Ok(())
        }
    })
}

fn validate_url(value: &str) -> Result<(), V1ValidationError> {
    let url = Url::parse(value).map_err(|_| V1ValidationError::InvalidDomain)?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || value.len() > 4_096
    {
        return Err(V1ValidationError::InvalidDomain);
    }
    Ok(())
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

fn validate_timestamp(value: i64) -> Result<(), V1ValidationError> {
    if value < 0 || chrono::DateTime::<chrono::Utc>::from_timestamp_millis(value).is_none() {
        Err(V1ValidationError::InvalidDomain)
    } else {
        Ok(())
    }
}

fn validate_json_value(value: &Value) -> Result<(), V1ValidationError> {
    let encoded = serde_json::to_vec(value).map_err(|_| V1ValidationError::InvalidDomain)?;
    if encoded.len() > V1_MAX_PATCH_VALUE_BYTES {
        Err(V1ValidationError::InvalidDomain)
    } else {
        Ok(())
    }
}

fn is_lowercase_uuid_v4(value: &str) -> bool {
    let Ok(uuid) = uuid::Uuid::parse_str(value) else {
        return false;
    };
    uuid.get_variant() == uuid::Variant::RFC4122
        && uuid.get_version() == Some(uuid::Version::Random)
        && value.len() == 36
        && value == value.to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> V1Manifest {
        let provider_ref = "provider:00000001".to_string();
        let source_ref = "source:00000001".to_string();
        let model_ref = "physical_model:00000001".to_string();
        let modules = V1ManifestModules {
            provider_connectivity: V1ProviderConnectivityModule {
                schema_version: 1,
                providers: vec![V1ProviderResource {
                    provider_ref: provider_ref.clone(),
                    provider_key: "fixture".to_string(),
                    name: "Fixture".to_string(),
                    is_enabled: true,
                    provider_api_key_mode: V1ProviderApiKeyMode::Queue,
                    sources: vec![V1SourceResource {
                        source_ref: source_ref.clone(),
                        profile_type: V1UpstreamProfileType::Openai,
                        reported_cost_profile: V1ReportedCostProfile::None,
                        base_url: "https://example.test/v1".to_string(),
                        use_proxy: false,
                        chat_completions_enabled: Some(true),
                        chat_completions_path_override: None,
                        embeddings_enabled: Some(false),
                        embeddings_path_override: None,
                        rerank_enabled: Some(false),
                        rerank_path_override: None,
                        is_enabled: true,
                        is_default: true,
                        credential_ref: Some("provider_credential:00000001".to_string()),
                    }],
                    credentials: vec![V1SecretCredentialResource {
                        credential_ref: "provider_credential:00000001".to_string(),
                        description: None,
                        key_prefix: "sk-fixture".to_string(),
                        key_last4: "1234".to_string(),
                        secret: V1Secret::new("provider-secret"),
                        is_enabled: true,
                    }],
                }],
            },
            physical_model: V1PhysicalModelModule {
                schema_version: 1,
                physical_models: vec![V1PhysicalModelResource {
                    model_ref: model_ref.clone(),
                    provider_ref,
                    model_name: "gpt-fixture".to_string(),
                    real_model_name: None,
                    model_kind: V1ModelKind::Chat,
                    source_selection_mode: V1SourceSelectionMode::Explicit,
                    billing_mode: V1BillingMode::Free,
                    is_enabled: true,
                    is_direct_access_enabled: true,
                    source_selections: vec![V1SourceSelection {
                        source_ref,
                        is_default: true,
                    }],
                }],
            },
            logical_model: V1LogicalModelModule {
                schema_version: 1,
                logical_models: vec![V1LogicalModelResource {
                    logical_model_ref: "logical_model:00000001".to_string(),
                    name: "fixture-model".to_string(),
                    description: None,
                    model_kind: V1ModelKind::Chat,
                    target_model_ref: model_ref,
                    is_enabled: true,
                }],
            },
            request_patch: V1RequestPatchModule {
                schema_version: 1,
                variants: Vec::new(),
            },
            cost_configuration: V1CostConfigurationModule {
                schema_version: 1,
                rate_cards: Vec::new(),
                model_bindings: Vec::new(),
                promotions: Vec::new(),
            },
            downstream_api_key: V1DownstreamApiKeyModule {
                schema_version: 1,
                api_keys: vec![
                    V1DownstreamApiKeyResource {
                        api_key_ref: "downstream_api_key:00000001".to_string(),
                        name: "plain".to_string(),
                        description: None,
                        expires_at: None,
                        account_currency: V1AccountCurrency::Cny,
                        credential: V1SecretCredential::PlaintextSecret {
                            secret: V1Secret::new("cyder-plain-fixture"),
                        },
                    },
                    V1DownstreamApiKeyResource {
                        api_key_ref: "downstream_api_key:00000002".to_string(),
                        name: "verifier".to_string(),
                        description: None,
                        expires_at: None,
                        account_currency: V1AccountCurrency::Usd,
                        credential: V1SecretCredential::Sha256VerifierV1 {
                            digest_hex: V1VerifierDigest::new(
                                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                            ),
                            key_prefix: "cyder-".to_string(),
                            key_last4: "1234".to_string(),
                        },
                    },
                ],
            },
        };
        V1Manifest::new(
            "123e4567-e89b-42d3-a456-426614174000".to_string(),
            1,
            modules,
        )
    }

    #[test]
    fn frozen_manifest_accepts_both_downstream_credential_variants() {
        validate_manifest(&fixture()).unwrap();
    }

    #[test]
    fn detailed_validation_reports_safe_module_stage_without_values() {
        let mut value = fixture();
        value.modules.physical_model.physical_models[0].model_name = "".to_string();

        assert_eq!(
            validate_manifest_detailed(&value),
            Err(V1ValidationFailure {
                stage: V1ValidationStage::PhysicalModel,
                error: V1ValidationError::InvalidDomain,
            })
        );

        let mut value = fixture();
        value.modules.logical_model.logical_models[0].target_model_ref =
            "physical_model:00000002".to_string();
        assert_eq!(
            validate_manifest_detailed(&value),
            Err(V1ValidationFailure {
                stage: V1ValidationStage::Dependencies,
                error: V1ValidationError::InvalidDependency,
            })
        );
    }

    #[test]
    fn manifest_validation_rejects_orphan_and_wrong_kind_refs() {
        let mut value = fixture();
        value.modules.logical_model.logical_models[0].target_model_ref =
            "provider:00000001".to_string();
        assert_eq!(
            validate_manifest(&value),
            Err(V1ValidationError::InvalidReference)
        );
    }

    #[test]
    fn manifest_validation_rejects_orphan_promotion_targets() {
        let mut value = fixture();
        value
            .modules
            .cost_configuration
            .promotions
            .push(V1PromotionResource {
                promotion_ref: "promotion:00000001".to_string(),
                name: "orphan promotion".to_string(),
                description: None,
                scope: V1PromotionScope::Provider,
                target_ref: "provider:00000002".to_string(),
                multiplier_ppm: 1_000_000,
                starts_at: 1_700_000_000_000,
                ends_at: None,
                cancelled_at: None,
                terminated_at: None,
            });

        assert_eq!(
            validate_manifest(&value),
            Err(V1ValidationError::InvalidDependency)
        );
    }

    #[test]
    fn manifest_validation_rejects_invalid_promotion_terminal_timestamps() {
        let mut value = fixture();
        value
            .modules
            .cost_configuration
            .promotions
            .push(V1PromotionResource {
                promotion_ref: "promotion:00000001".to_string(),
                name: "terminated promotion".to_string(),
                description: None,
                scope: V1PromotionScope::Provider,
                target_ref: "provider:00000001".to_string(),
                multiplier_ppm: 1_000_000,
                starts_at: 1_700_000_000_000,
                ends_at: Some(1_700_000_001_000),
                cancelled_at: None,
                terminated_at: Some(1_700_000_002_000),
            });
        assert_eq!(
            validate_manifest(&value),
            Err(V1ValidationError::InvalidDomain)
        );

        value.modules.cost_configuration.promotions[0].terminated_at = Some(-1);
        assert_eq!(
            validate_manifest(&value),
            Err(V1ValidationError::InvalidDomain)
        );
    }

    fn valid_rate_card() -> V1RateCardResource {
        V1RateCardResource {
            rate_card_ref: "rate_card:00000001".to_string(),
            name: "Fixture rate".to_string(),
            name_key: "fixture-rate".to_string(),
            description: None,
            model_kind: V1ModelKind::Chat,
            currency_code: "USD".to_string(),
            state: V1RateCardState::Active,
            versions: vec![V1RateVersionResource {
                version_ref: "rate_version:00000001".to_string(),
                version_number: 1,
                state: V1RateVersionState::Published,
                effective_from: Some(1_700_000_000_000),
                base: Some(V1PriceBandResource {
                    min_total_input_tokens: 0,
                    items: vec![V1PriceItemResource {
                        meter: "token.output".to_string(),
                        amount_picos: 1,
                        pricing_quantity: 1,
                        charge_trigger: None,
                    }],
                }),
                tiers: Vec::new(),
                time_windows: Vec::new(),
            }],
        }
    }

    fn patch_rule(rule_ref: &str, target: &str) -> V1PatchRuleResource {
        V1PatchRuleResource {
            rule_ref: rule_ref.to_string(),
            placement: V1RequestPatchPlacement::Body,
            target: target.to_string(),
            operation: V1RequestPatchOperation::Set,
            value_json: Some(Some(serde_json::json!(true))),
            description: None,
        }
    }

    fn promotion(
        promotion_ref: &str,
        name: &str,
        starts_at: i64,
        ends_at: Option<i64>,
    ) -> V1PromotionResource {
        V1PromotionResource {
            promotion_ref: promotion_ref.to_string(),
            name: name.to_string(),
            description: None,
            scope: V1PromotionScope::Provider,
            target_ref: "provider:00000001".to_string(),
            multiplier_ppm: 900_000,
            starts_at,
            ends_at,
            cancelled_at: None,
            terminated_at: None,
        }
    }

    #[test]
    fn manifest_validation_rejects_current_source_shape_conflicts() {
        let mut value = fixture();
        value.modules.provider_connectivity.providers[0].sources[0].chat_completions_enabled = None;
        assert_eq!(
            validate_manifest(&value),
            Err(V1ValidationError::InvalidDomain)
        );

        let mut value = fixture();
        value.modules.provider_connectivity.providers[0].sources[0].rerank_enabled = Some(true);
        assert_eq!(
            validate_manifest(&value),
            Err(V1ValidationError::InvalidDomain)
        );

        let mut value = fixture();
        value.modules.provider_connectivity.providers[0].sources[0].profile_type =
            V1UpstreamProfileType::Anthropic;
        value.modules.provider_connectivity.providers[0].sources[0].chat_completions_enabled =
            Some(true);
        value.modules.provider_connectivity.providers[0].sources[0].embeddings_enabled = None;
        value.modules.provider_connectivity.providers[0].sources[0].rerank_enabled = None;
        assert_eq!(
            validate_manifest(&value),
            Err(V1ValidationError::InvalidDomain)
        );
    }

    #[test]
    fn manifest_validation_enforces_runtime_url_and_operation_path_contracts() {
        for base_url in [
            "https://user:secret@example.test/v1",
            "https://example.test/v1?tenant=one",
            "https://example.test/v1#fragment",
        ] {
            let mut value = fixture();
            value.modules.provider_connectivity.providers[0].sources[0].base_url =
                base_url.to_string();
            assert_eq!(
                validate_manifest(&value),
                Err(V1ValidationError::InvalidDomain),
                "base URL {base_url:?} must be rejected"
            );
        }

        for path in ["/chat", "../chat", "chat?x=1", "chat\\completions"] {
            let mut value = fixture();
            value.modules.provider_connectivity.providers[0].sources[0]
                .chat_completions_path_override = Some(path.to_string());
            assert_eq!(
                validate_manifest(&value),
                Err(V1ValidationError::InvalidDomain),
                "operation path {path:?} must be rejected"
            );
        }
    }

    #[test]
    fn manifest_validation_accepts_short_unicode_provider_masks_and_rejects_duplicate_secrets() {
        let mut short = fixture();
        let credential = &mut short.modules.provider_connectivity.providers[0].credentials[0];
        credential.secret = V1Secret::new("密");
        credential.key_prefix.clear();
        credential.key_last4.clear();
        validate_manifest(&short).expect("a valid one-character Provider secret must export");

        let mut duplicate = fixture();
        let mut second =
            duplicate.modules.provider_connectivity.providers[0].credentials[0].clone();
        second.credential_ref = "provider_credential:00000002".to_string();
        duplicate.modules.provider_connectivity.providers[0]
            .credentials
            .push(second);
        assert_eq!(
            validate_manifest(&duplicate),
            Err(V1ValidationError::InvalidDomain)
        );
    }

    #[test]
    fn manifest_validation_rejects_derived_public_name_conflicts() {
        let mut value = fixture();
        value
            .modules
            .request_patch
            .variants
            .push(V1PatchVariantResource {
                variant_ref: "patch_variant:00000001".to_string(),
                source_ref: "source:00000001".to_string(),
                model_ref: None,
                suffix: Some("fast".to_string()),
                is_enabled: true,
                expose_in_models: true,
                rules: vec![patch_rule("patch_rule:00000001", "/temperature")],
            });
        value
            .modules
            .logical_model
            .logical_models
            .push(V1LogicalModelResource {
                logical_model_ref: "logical_model:00000002".to_string(),
                name: "fixture-model-fast".to_string(),
                description: None,
                model_kind: V1ModelKind::Chat,
                target_model_ref: "physical_model:00000001".to_string(),
                is_enabled: true,
            });

        assert_eq!(
            validate_manifest(&value),
            Err(V1ValidationError::InvalidDomain)
        );
    }

    #[test]
    fn manifest_validation_requires_effective_inheritance_and_rejects_cross_layer_body_conflicts() {
        let model_suffix = V1PatchVariantResource {
            variant_ref: "patch_variant:00000002".to_string(),
            source_ref: "source:00000001".to_string(),
            model_ref: Some("physical_model:00000001".to_string()),
            suffix: Some("fast".to_string()),
            is_enabled: true,
            expose_in_models: true,
            rules: Vec::new(),
        };
        let mut missing_inheritance = fixture();
        missing_inheritance
            .modules
            .request_patch
            .variants
            .push(model_suffix.clone());
        assert_eq!(
            validate_manifest(&missing_inheritance),
            Err(V1ValidationError::InvalidDomain)
        );

        let mut inherited = fixture();
        inherited
            .modules
            .request_patch
            .variants
            .push(V1PatchVariantResource {
                variant_ref: "patch_variant:00000001".to_string(),
                source_ref: "source:00000001".to_string(),
                model_ref: None,
                suffix: Some("fast".to_string()),
                is_enabled: true,
                expose_in_models: true,
                rules: vec![patch_rule("patch_rule:00000001", "/temperature")],
            });
        inherited.modules.request_patch.variants.push(model_suffix);
        validate_manifest(&inherited)
            .expect("an empty Model suffix may inherit enabled Source suffix rules");

        let mut conflict = fixture();
        conflict.modules.request_patch.variants.extend([
            V1PatchVariantResource {
                variant_ref: "patch_variant:00000001".to_string(),
                source_ref: "source:00000001".to_string(),
                model_ref: None,
                suffix: None,
                is_enabled: true,
                expose_in_models: false,
                rules: vec![patch_rule("patch_rule:00000001", "/foo")],
            },
            V1PatchVariantResource {
                variant_ref: "patch_variant:00000002".to_string(),
                source_ref: "source:00000001".to_string(),
                model_ref: Some("physical_model:00000001".to_string()),
                suffix: None,
                is_enabled: true,
                expose_in_models: false,
                rules: vec![patch_rule("patch_rule:00000002", "/foo/bar")],
            },
        ]);
        assert_eq!(
            validate_manifest(&conflict),
            Err(V1ValidationError::InvalidDomain)
        );
    }

    #[test]
    fn manifest_validation_rejects_unpublishable_rates_and_ambiguous_promotions() {
        let mut empty_published = fixture();
        let mut card = valid_rate_card();
        card.versions[0].base.as_mut().unwrap().items.clear();
        empty_published
            .modules
            .cost_configuration
            .rate_cards
            .push(card);
        assert_eq!(
            validate_manifest(&empty_published),
            Err(V1ValidationError::InvalidDomain)
        );

        let mut blank_name = fixture();
        blank_name
            .modules
            .cost_configuration
            .promotions
            .push(promotion("promotion:00000001", "   ", 100, Some(200)));
        assert_eq!(
            validate_manifest(&blank_name),
            Err(V1ValidationError::InvalidDomain)
        );

        let mut overlap = fixture();
        overlap.modules.cost_configuration.promotions.extend([
            promotion("promotion:00000001", "first", 100, Some(200)),
            promotion("promotion:00000002", "second", 199, Some(300)),
        ]);
        assert_eq!(
            validate_manifest(&overlap),
            Err(V1ValidationError::InvalidDomain)
        );

        let mut adjacent = fixture();
        adjacent.modules.cost_configuration.promotions.extend([
            promotion("promotion:00000001", "first", 100, Some(200)),
            promotion("promotion:00000002", "second", 200, Some(300)),
        ]);
        validate_manifest(&adjacent).expect("half-open adjacent promotions must remain valid");
    }

    #[test]
    fn manifest_validation_rejects_short_or_duplicate_downstream_credentials() {
        for secret in ["x", "xy"] {
            let mut value = fixture();
            value.modules.downstream_api_key.api_keys[0].credential =
                V1SecretCredential::PlaintextSecret {
                    secret: V1Secret::new(secret),
                };
            assert_eq!(
                validate_manifest(&value),
                Err(V1ValidationError::InvalidDomain)
            );
        }

        let mut duplicate_plaintext = fixture();
        let mut second = duplicate_plaintext.modules.downstream_api_key.api_keys[0].clone();
        second.api_key_ref = "downstream_api_key:00000003".to_string();
        duplicate_plaintext
            .modules
            .downstream_api_key
            .api_keys
            .push(second);
        assert_eq!(
            validate_manifest(&duplicate_plaintext),
            Err(V1ValidationError::InvalidDomain)
        );

        let mut duplicate_verifier = fixture();
        let mut second = duplicate_verifier.modules.downstream_api_key.api_keys[1].clone();
        second.api_key_ref = "downstream_api_key:00000003".to_string();
        duplicate_verifier
            .modules
            .downstream_api_key
            .api_keys
            .push(second);
        assert_eq!(
            validate_manifest(&duplicate_verifier),
            Err(V1ValidationError::InvalidDomain)
        );
    }

    #[test]
    fn manifest_validation_rejects_logical_kind_patch_shape_and_rate_timeline_errors() {
        let mut logical_kind = fixture();
        logical_kind.modules.logical_model.logical_models[0].model_kind = V1ModelKind::Embedding;
        assert_eq!(
            validate_manifest(&logical_kind),
            Err(V1ValidationError::InvalidDomain)
        );

        let mut patch = fixture();
        patch
            .modules
            .request_patch
            .variants
            .push(V1PatchVariantResource {
                variant_ref: "patch_variant:00000001".to_string(),
                source_ref: "source:00000001".to_string(),
                model_ref: None,
                suffix: Some("Fast".to_string()),
                is_enabled: true,
                expose_in_models: true,
                rules: Vec::new(),
            });
        assert_eq!(
            validate_manifest(&patch),
            Err(V1ValidationError::InvalidDomain)
        );

        let mut rate = fixture();
        rate.modules
            .cost_configuration
            .rate_cards
            .push(valid_rate_card());
        rate.modules.cost_configuration.rate_cards[0].versions[0].effective_from = None;
        assert_eq!(
            validate_manifest(&rate),
            Err(V1ValidationError::InvalidDomain)
        );

        let mut rate = fixture();
        rate.modules
            .cost_configuration
            .rate_cards
            .push(valid_rate_card());
        rate.modules.cost_configuration.rate_cards[0].versions[0]
            .time_windows
            .push(V1TimeWindowResource {
                weekday: 0,
                start_minute: 0,
                end_minute: 1_440,
                multiplier_ppm: V1_MAX_TOU_MULTIPLIER_PPM + 1,
            });
        assert_eq!(
            validate_manifest(&rate),
            Err(V1ValidationError::InvalidDomain)
        );
    }

    #[test]
    fn manifest_validation_rejects_patch_value_shape_and_cancelled_after_start() {
        let mut patch = fixture();
        patch
            .modules
            .request_patch
            .variants
            .push(V1PatchVariantResource {
                variant_ref: "patch_variant:00000001".to_string(),
                source_ref: "source:00000001".to_string(),
                model_ref: None,
                suffix: None,
                is_enabled: true,
                expose_in_models: false,
                rules: vec![V1PatchRuleResource {
                    rule_ref: "patch_rule:00000001".to_string(),
                    placement: V1RequestPatchPlacement::Body,
                    target: "/temperature".to_string(),
                    operation: V1RequestPatchOperation::Set,
                    value_json: None,
                    description: None,
                }],
            });
        assert_eq!(
            validate_manifest(&patch),
            Err(V1ValidationError::InvalidDomain)
        );

        let mut promotion = fixture();
        promotion
            .modules
            .cost_configuration
            .promotions
            .push(V1PromotionResource {
                promotion_ref: "promotion:00000002".to_string(),
                name: "cancelled".to_string(),
                description: None,
                scope: V1PromotionScope::Provider,
                target_ref: "provider:00000001".to_string(),
                multiplier_ppm: 1_000_000,
                starts_at: 1_700_000_000_000,
                ends_at: None,
                cancelled_at: Some(1_700_000_000_000),
                terminated_at: None,
            });
        assert_eq!(
            validate_manifest(&promotion),
            Err(V1ValidationError::InvalidDomain)
        );

        let mut conflicting_terminal_state = fixture();
        conflicting_terminal_state
            .modules
            .cost_configuration
            .promotions
            .push(V1PromotionResource {
                promotion_ref: "promotion:00000002".to_string(),
                name: "conflicting terminal state".to_string(),
                description: None,
                scope: V1PromotionScope::Provider,
                target_ref: "provider:00000001".to_string(),
                multiplier_ppm: 1_000_000,
                starts_at: 1_700_000_000_000,
                ends_at: Some(1_700_000_000_100),
                cancelled_at: Some(1_700_000_000_001),
                terminated_at: Some(1_700_000_000_100),
            });
        assert_eq!(
            validate_manifest(&conflicting_terminal_state),
            Err(V1ValidationError::InvalidDomain)
        );
    }

    #[test]
    fn secret_debug_is_redacted() {
        let secret = V1Secret::new("do-not-log");
        assert_eq!(format!("{secret:?}"), "<redacted>");
        let credential = V1SecretCredential::PlaintextSecret { secret };
        assert!(!format!("{credential:?}").contains("do-not-log"));

        let verifier = V1SecretCredential::Sha256VerifierV1 {
            digest_hex: V1VerifierDigest::new("a".repeat(64)),
            key_prefix: "verifier-prefix".to_string(),
            key_last4: "9876".to_string(),
        };
        let rendered = format!("{verifier:?}");
        assert!(!rendered.contains(&"a".repeat(64)));
        assert!(!rendered.contains("verifier-prefix"));
        assert!(!rendered.contains("9876"));

        let provider_credential = V1SecretCredentialResource {
            credential_ref: "provider_credential:00000001".to_string(),
            description: None,
            key_prefix: "provider-prefix".to_string(),
            key_last4: "2468".to_string(),
            secret: V1Secret::new("provider-secret"),
            is_enabled: true,
        };
        let rendered = format!("{provider_credential:?}");
        assert!(!rendered.contains("provider-prefix"));
        assert!(!rendered.contains("2468"));
        assert!(!rendered.contains("provider-secret"));
    }

    #[test]
    fn patch_validation_matches_frozen_target_and_value_contract() {
        let patch_fixture = || {
            let mut manifest = fixture();
            manifest
                .modules
                .request_patch
                .variants
                .push(V1PatchVariantResource {
                    variant_ref: "patch_variant:00000001".to_string(),
                    source_ref: "source:00000001".to_string(),
                    model_ref: None,
                    suffix: None,
                    is_enabled: true,
                    expose_in_models: false,
                    rules: vec![V1PatchRuleResource {
                        rule_ref: "patch_rule:00000001".to_string(),
                        placement: V1RequestPatchPlacement::Body,
                        target: "/temperature".to_string(),
                        operation: V1RequestPatchOperation::Set,
                        value_json: Some(Some(serde_json::json!(true))),
                        description: None,
                    }],
                });
            manifest
        };

        for (placement, target) in [
            (V1RequestPatchPlacement::Body, "temperature"),
            (V1RequestPatchPlacement::Body, "/model/name"),
            (V1RequestPatchPlacement::Query, "key"),
            (V1RequestPatchPlacement::Header, "X-Test"),
        ] {
            let mut manifest = patch_fixture();
            let rule = &mut manifest.modules.request_patch.variants[0].rules[0];
            rule.placement = placement;
            rule.target = target.to_string();
            assert_eq!(
                validate_manifest(&manifest),
                Err(V1ValidationError::InvalidDomain),
                "{placement:?} {target} should be rejected"
            );
        }

        let mut header_value = patch_fixture();
        let rule = &mut header_value.modules.request_patch.variants[0].rules[0];
        rule.placement = V1RequestPatchPlacement::Header;
        rule.target = "x-test".to_string();
        rule.value_json = Some(Some(serde_json::json!({"object": true})));
        assert_eq!(
            validate_manifest(&header_value),
            Err(V1ValidationError::InvalidDomain)
        );

        let mut body_conflict = patch_fixture();
        body_conflict.modules.request_patch.variants[0]
            .rules
            .push(V1PatchRuleResource {
                rule_ref: "patch_rule:00000002".to_string(),
                placement: V1RequestPatchPlacement::Body,
                target: "/temperature/value".to_string(),
                operation: V1RequestPatchOperation::Set,
                value_json: Some(Some(serde_json::json!(true))),
                description: None,
            });
        assert_eq!(
            validate_manifest(&body_conflict),
            Err(V1ValidationError::InvalidDomain)
        );

        let explicit_null: V1PatchRuleResource = serde_json::from_value(serde_json::json!({
            "rule_ref": "patch_rule:00000001",
            "placement": "BODY",
            "target": "/temperature",
            "operation": "SET",
            "value_json": null,
            "description": null
        }))
        .unwrap();
        assert_eq!(explicit_null.value_json, Some(None));
        let mut set_null = patch_fixture();
        set_null.modules.request_patch.variants[0].rules[0] = explicit_null;
        assert!(validate_manifest(&set_null).is_ok());

        let mut remove = patch_fixture();
        let rule = &mut remove.modules.request_patch.variants[0].rules[0];
        rule.operation = V1RequestPatchOperation::Remove;
        rule.value_json = Some(None);
        assert!(validate_manifest(&remove).is_ok());

        let missing_value: V1PatchRuleResource = serde_json::from_value(serde_json::json!({
            "rule_ref": "patch_rule:00000001",
            "placement": "BODY",
            "target": "/temperature",
            "operation": "SET",
            "description": null
        }))
        .unwrap();
        let mut missing = patch_fixture();
        missing.modules.request_patch.variants[0].rules[0] = missing_value;
        assert_eq!(
            validate_manifest(&missing),
            Err(V1ValidationError::InvalidDomain)
        );
    }

    #[test]
    fn canonical_json_is_stable_for_same_manifest() {
        let first = canonical_json_bytes(&fixture()).unwrap();
        let second = canonical_json_bytes(&fixture()).unwrap();
        assert_eq!(first, second);
        assert!(first.windows(2).all(|pair| pair != b"\r\n"));
    }

    #[test]
    fn committed_golden_manifest_is_read_and_round_trips_byte_for_byte() {
        let bytes = include_bytes!("fixtures/r9_4_v1_manifest.json");
        let manifest: V1Manifest = serde_json::from_slice(bytes).unwrap();
        validate_manifest(&manifest).unwrap();
        let canonical_fixture = bytes.strip_suffix(b"\n").unwrap_or(bytes);
        assert_eq!(canonical_json_bytes(&manifest).unwrap(), canonical_fixture);
        assert_eq!(
            manifest.modules.downstream_api_key.api_keys.len(),
            2,
            "golden fixture must cover plaintext and verifier-only credentials"
        );
    }

    #[test]
    fn current_version_translator_reports_explicit_semantic_resets() {
        let translation = crate::portable_config::CurrentVersionTranslator::translate(fixture())
            .expect("frozen fixture should map to the current version");
        assert!(translation.dispositions().iter().any(|item| {
            item.field_category == "downstream_api_key.governance"
                && item.disposition
                    == crate::portable_config::CompatibilityDispositionKind::ResetWithWarning
        }));
        assert!(translation.dispositions().iter().all(|item| {
            !item.message.contains("cyder-plain-fixture")
                && !item.message.contains("provider-secret")
        }));
    }
}
