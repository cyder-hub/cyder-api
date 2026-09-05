//! Target-side Portable Config Apply graph models.
//!
//! These are persistence inputs, not wire DTOs.  They contain only freshly
//! allocated target identities and target-encrypted secret envelopes.  The
//! server-side planner is responsible for constructing them; the repository
//! is responsible for inserting them atomically.

use cyder_domain::{
    credit::AccountCurrency,
    portable_config::{SafeInsertSummary, SafeModuleSummary},
};

use std::collections::BTreeSet;

use crate::StoredSecretEnvelope;

#[derive(Clone, PartialEq, Eq)]
pub struct PortableConfigApplyGraph {
    pub manifest_id: String,
    pub package_digest: String,
    pub exported_at: i64,
    pub apply_now: i64,
    pub providers: Vec<PortableConfigApplyProvider>,
    pub provider_credentials: Vec<PortableConfigApplyProviderCredential>,
    pub sources: Vec<PortableConfigApplySource>,
    pub physical_models: Vec<PortableConfigApplyPhysicalModel>,
    pub source_selections: Vec<PortableConfigApplySourceSelection>,
    pub logical_models: Vec<PortableConfigApplyLogicalModel>,
    pub patch_variants: Vec<PortableConfigApplyPatchVariant>,
    pub patch_rules: Vec<PortableConfigApplyPatchRule>,
    pub rate_cards: Vec<PortableConfigApplyRateCard>,
    pub rate_versions: Vec<PortableConfigApplyRateVersion>,
    pub price_bands: Vec<PortableConfigApplyPriceBand>,
    pub price_items: Vec<PortableConfigApplyPriceItem>,
    pub time_windows: Vec<PortableConfigApplyTimeWindow>,
    pub model_bindings: Vec<PortableConfigApplyModelBinding>,
    pub promotions: Vec<PortableConfigApplyPromotion>,
    pub api_keys: Vec<PortableConfigApplyApiKey>,
    /// Target facts observed while the graph was planned.  The repository
    /// compares these again inside the write transaction before inserting any
    /// row, so a Preview/Apply race cannot silently change key disposition or
    /// the clean-target predicate.
    pub target_configuration_tables: Vec<(String, u64)>,
    pub target_key_verifiers: BTreeSet<String>,
    pub counts: SafeInsertSummary,
    pub source_module_summary: SafeModuleSummary,
}

impl PortableConfigApplyGraph {
    pub fn total_configuration_resources(&self) -> u64 {
        self.counts.providers
            + self.counts.sources
            + self.counts.provider_credentials
            + self.counts.physical_models
            + self.counts.source_selections
            + self.counts.logical_models
            + self.counts.patch_variants
            + self.counts.patch_rules
            + self.counts.rate_cards
            + self.counts.rate_versions
            + self.counts.price_bands
            + self.counts.price_items
            + self.counts.time_windows
            + self.counts.model_bindings
            + self.counts.promotions
    }

    pub fn imported_api_key_count(&self) -> u64 {
        self.counts.api_keys
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableConfigApplyProvider {
    pub id: i64,
    pub provider_key: String,
    pub name: String,
    pub is_enabled: bool,
    pub provider_api_key_mode: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, PartialEq, Eq)]
pub struct PortableConfigApplyProviderCredential {
    pub id: i64,
    pub provider_id: i64,
    pub description: Option<String>,
    pub key_prefix: String,
    pub key_last4: String,
    pub encrypted_secret: StoredSecretEnvelope,
    pub secret_hmac: String,
    pub is_enabled: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

impl std::fmt::Debug for PortableConfigApplyProviderCredential {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PortableConfigApplyProviderCredential")
            .field("id", &self.id)
            .field("provider_id", &self.provider_id)
            .field("description", &self.description)
            .field("key_prefix", &"<redacted>")
            .field("key_last4", &"<redacted>")
            .field("encrypted_secret", &"<redacted>")
            .field("secret_hmac", &"<redacted>")
            .field("is_enabled", &self.is_enabled)
            .field("created_at", &self.created_at)
            .field("updated_at", &self.updated_at)
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableConfigApplySource {
    pub id: i64,
    pub provider_id: i64,
    pub profile_type: String,
    pub reported_cost_profile: String,
    pub base_url: String,
    pub use_proxy: bool,
    pub chat_completions_enabled: Option<bool>,
    pub chat_completions_path_override: Option<String>,
    pub embeddings_enabled: Option<bool>,
    pub embeddings_path_override: Option<String>,
    pub rerank_enabled: Option<bool>,
    pub rerank_path_override: Option<String>,
    pub is_enabled: bool,
    pub is_default: bool,
    pub created_at: i64,
    pub updated_at: i64,
    /// Planner-only validation link.  The current `upstream_source` schema
    /// has no source-level credential foreign key, so the repository must not
    /// persist this value.
    pub credential_id: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableConfigApplyPhysicalModel {
    pub id: i64,
    pub provider_id: i64,
    pub model_name: String,
    pub real_model_name: Option<String>,
    pub model_kind: String,
    pub source_selection_mode: String,
    pub billing_mode: String,
    pub is_enabled: bool,
    pub is_direct_access_enabled: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableConfigApplySourceSelection {
    pub model_id: i64,
    pub source_id: i64,
    pub is_default: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableConfigApplyLogicalModel {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    pub model_kind: String,
    pub target_model_id: i64,
    pub is_enabled: bool,
    pub revision: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableConfigApplyPatchVariant {
    pub id: i64,
    pub source_id: i64,
    pub model_id: Option<i64>,
    pub suffix: Option<String>,
    pub is_enabled: bool,
    pub expose_in_models: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableConfigApplyPatchRule {
    pub id: i64,
    pub variant_id: i64,
    pub placement: String,
    pub target: String,
    pub operation: String,
    pub value_json: Option<String>,
    pub description: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableConfigApplyRateCard {
    pub id: i64,
    pub name: String,
    pub name_key: String,
    pub description: Option<String>,
    pub model_kind: String,
    pub currency_code: String,
    pub state: String,
    pub revision: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableConfigApplyRateVersion {
    pub id: i64,
    pub rate_card_id: i64,
    pub version_number: i64,
    pub state: String,
    pub revision: i64,
    pub effective_from: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableConfigApplyPriceBand {
    pub id: i64,
    pub version_id: i64,
    pub min_total_input_tokens: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableConfigApplyPriceItem {
    pub id: i64,
    pub price_band_id: i64,
    pub meter: String,
    pub amount_picos: i64,
    pub pricing_quantity: i64,
    pub charge_trigger: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableConfigApplyTimeWindow {
    pub id: i64,
    pub version_id: i64,
    pub weekday: i16,
    pub start_minute: i16,
    pub end_minute: i16,
    pub multiplier_ppm: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableConfigApplyModelBinding {
    pub model_id: i64,
    pub rate_card_id: i64,
    pub revision: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableConfigApplyPromotion {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    pub scope: String,
    pub provider_id: Option<i64>,
    pub model_id: Option<i64>,
    pub multiplier_ppm: i64,
    pub starts_at: i64,
    pub ends_at: Option<i64>,
    pub revision: i64,
    pub cancelled_at: Option<i64>,
    pub terminated_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, PartialEq, Eq)]
pub struct PortableConfigApplyApiKey {
    pub id: i64,
    pub api_key_hash: String,
    pub key_prefix: String,
    pub key_last4: String,
    pub name: String,
    pub description: Option<String>,
    pub expires_at: Option<i64>,
    pub secret: Option<StoredSecretEnvelope>,
    pub can_reveal: bool,
    pub created_at: i64,
    pub updated_at: i64,
    pub credit_account: PortableConfigApplyCreditAccount,
}

impl std::fmt::Debug for PortableConfigApplyApiKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PortableConfigApplyApiKey")
            .field("id", &self.id)
            .field("api_key_hash", &"<redacted>")
            .field("key_prefix", &"<redacted>")
            .field("key_last4", &"<redacted>")
            .field("name", &self.name)
            .field("description", &self.description)
            .field("expires_at", &self.expires_at)
            .field("secret", &"<redacted>")
            .field("can_reveal", &self.can_reveal)
            .field("created_at", &self.created_at)
            .field("updated_at", &self.updated_at)
            .field("credit_account", &self.credit_account)
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableConfigApplyCreditAccount {
    pub id: i64,
    pub api_key_id: i64,
    pub currency: AccountCurrency,
    pub revision: i64,
    pub created_at: i64,
    pub updated_at: i64,
}
