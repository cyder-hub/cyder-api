use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CompatibilityDispositionKind {
    Preserved,
    Mapped,
    ResetWithWarning,
    Blocked,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompatibilityDisposition {
    pub field_category: String,
    pub disposition: CompatibilityDispositionKind,
    pub message: String,
}

impl CompatibilityDisposition {
    pub fn preserved(field_category: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            field_category: field_category.into(),
            disposition: CompatibilityDispositionKind::Preserved,
            message: message.into(),
        }
    }

    pub fn reset(field_category: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            field_category: field_category.into(),
            disposition: CompatibilityDispositionKind::ResetWithWarning,
            message: message.into(),
        }
    }

    pub fn mapped(field_category: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            field_category: field_category.into(),
            disposition: CompatibilityDispositionKind::Mapped,
            message: message.into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ActivationState {
    NoImport,
    Active,
    RestartRequired,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ConfigurationTargetEligibility {
    Clean,
    NonEmpty,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PreviewState {
    ReadyToApply,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ApplyOutcome {
    AppliedRestartRequired,
    AlreadyAppliedRestartRequired,
    AlreadyApplied,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportKeyPlan {
    pub will_import: u64,
    pub skipped_existing: u64,
    pub skipped_expired: u64,
    pub plaintext_credentials: u64,
    pub verifier_only_credentials: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SafeModuleSummary {
    pub providers: u64,
    pub sources: u64,
    pub provider_credentials: u64,
    pub physical_models: u64,
    pub source_bindings: u64,
    pub logical_models: u64,
    pub patch_variants: u64,
    pub patch_rules: u64,
    pub rate_cards: u64,
    pub rate_versions: u64,
    pub price_bands: u64,
    pub price_items: u64,
    pub time_windows: u64,
    pub model_rate_card_bindings: u64,
    pub pricing_adjustments: u64,
    pub api_keys: u64,
}

/// A manager-readable description of the resources in a valid import plan.
///
/// This is deliberately a projection rather than a view of the V2 manifest:
/// package references, URLs, patch targets/values, Secret material, verifier
/// digests, and persistence identities have no representation here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SafePreviewDetails {
    pub providers: Vec<SafeProviderPreview>,
    pub physical_models: Vec<SafePhysicalModelPreview>,
    pub logical_models: Vec<SafeLogicalModelPreview>,
    pub patch_variants: Vec<SafePatchVariantPreview>,
    pub rate_cards: Vec<SafeRateCardPreview>,
    pub model_rate_card_bindings: Vec<SafeModelRateCardBindingPreview>,
    pub pricing_adjustments: Vec<SafePricingAdjustmentPreview>,
    pub downstream_api_keys: Vec<SafeDownstreamApiKeyPreview>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SafeProviderPreview {
    pub provider_key: String,
    pub name: String,
    pub is_enabled: bool,
    pub credential_selection_mode: String,
    pub sources: Vec<SafeSourcePreview>,
    pub credentials: Vec<SafeProviderCredentialPreview>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SafeSourcePreview {
    pub profile_type: String,
    pub reported_cost_profile: String,
    pub is_enabled: bool,
    pub is_default: bool,
    pub chat_completions_enabled: Option<bool>,
    pub embeddings_enabled: Option<bool>,
    pub rerank_enabled: Option<bool>,
    pub physical_model_dependencies: u64,
    pub patch_variant_dependencies: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SafeProviderCredentialPreview {
    pub description: Option<String>,
    pub is_enabled: bool,
    pub key_prefix: String,
    pub key_last4: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SafePhysicalModelPreview {
    pub public_name: String,
    pub upstream_model_name: String,
    pub provider_key: String,
    pub model_kind: String,
    pub source_selection_mode: String,
    pub billing_mode: String,
    pub is_enabled: bool,
    pub direct_access_enabled: bool,
    pub source_binding_count: u64,
    pub default_source_binding_count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SafeLogicalModelPreview {
    pub public_name: String,
    pub description: Option<String>,
    pub model_kind: String,
    pub target_model_public_name: String,
    pub is_enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SafePatchVariantPreview {
    pub source_profile_type: String,
    pub model_public_name: Option<String>,
    pub suffix: Option<String>,
    pub is_enabled: bool,
    pub expose_in_models: bool,
    pub rule_count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SafeRateCardPreview {
    pub name: String,
    pub name_key: String,
    pub description: Option<String>,
    pub model_kind: String,
    pub currency_code: String,
    pub archived: bool,
    pub versions: Vec<SafeRateVersionPreview>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SafeRateVersionPreview {
    pub version_no: i64,
    pub effective_from: i64,
    pub price_band_count: u64,
    pub price_item_count: u64,
    pub time_window_count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SafeModelRateCardBindingPreview {
    pub model_public_name: String,
    pub rate_card_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SafePricingAdjustmentPreview {
    pub name: String,
    pub status: String,
    pub target: String,
    pub starts_at: i64,
    pub ends_at: i64,
    pub factor_ppm: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SafeDownstreamApiKeyPreview {
    pub name: String,
    pub description: Option<String>,
    pub expires_at: Option<i64>,
    pub account_currency: String,
    pub credential_kind: String,
    pub credential_mask: String,
    pub credential_capability: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviewResponse {
    pub preview_contract_version: u16,
    pub state: PreviewState,
    pub manifest_id: String,
    pub package_digest: String,
    pub plan_fingerprint: String,
    pub configuration_target_eligibility: ConfigurationTargetEligibility,
    pub modules: SafeModuleSummary,
    pub details: SafePreviewDetails,
    pub key_plan: ImportKeyPlan,
    pub dispositions: Vec<CompatibilityDisposition>,
    pub reset_warnings: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortableConfigStatus {
    pub activation_state: ActivationState,
    pub configuration_target_eligibility: ConfigurationTargetEligibility,
    pub last_import: Option<SafeLastImport>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SafeLastImport {
    pub container_version: u16,
    pub resource_schema_version: u16,
    pub exported_at: i64,
    pub applied_at: i64,
    pub modules: SafeModuleSummary,
    pub inserted: SafeInsertSummary,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SafeInsertSummary {
    pub providers: u64,
    pub sources: u64,
    pub provider_credentials: u64,
    pub physical_models: u64,
    pub source_bindings: u64,
    pub logical_models: u64,
    pub patch_variants: u64,
    pub patch_rules: u64,
    pub rate_cards: u64,
    pub rate_versions: u64,
    pub price_bands: u64,
    pub price_items: u64,
    pub time_windows: u64,
    pub model_rate_card_bindings: u64,
    pub pricing_adjustments: u64,
    pub api_keys: u64,
    pub skipped_existing: u64,
    pub skipped_expired: u64,
}

impl SafeModuleSummary {
    pub const fn empty() -> Self {
        Self {
            providers: 0,
            sources: 0,
            provider_credentials: 0,
            physical_models: 0,
            source_bindings: 0,
            logical_models: 0,
            patch_variants: 0,
            patch_rules: 0,
            rate_cards: 0,
            rate_versions: 0,
            price_bands: 0,
            price_items: 0,
            time_windows: 0,
            model_rate_card_bindings: 0,
            pricing_adjustments: 0,
            api_keys: 0,
        }
    }
}

impl From<CompatibilityDispositionKind> for &'static str {
    fn from(value: CompatibilityDispositionKind) -> Self {
        match value {
            CompatibilityDispositionKind::Preserved => "PRESERVED",
            CompatibilityDispositionKind::Mapped => "MAPPED",
            CompatibilityDispositionKind::ResetWithWarning => "RESET_WITH_WARNING",
            CompatibilityDispositionKind::Blocked => "BLOCKED",
        }
    }
}
