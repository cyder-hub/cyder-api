//! Fresh-ID terminal apply graph produced after V2 planning.

use std::collections::BTreeSet;

use cyder_domain::{
    credit::AccountCurrency,
    portable_config::{SafeInsertSummary, SafeModuleSummary},
};

use crate::StoredSecretEnvelope;

#[derive(Clone, PartialEq, Eq)]
pub struct PortableConfigApplyGraph {
    pub manifest_id: String,
    pub package_digest: String,
    pub source_resource_schema_version: i16,
    pub exported_at: i64,
    pub apply_now: i64,
    pub providers: Vec<PortableConfigApplyProvider>,
    pub provider_credentials: Vec<PortableConfigApplyProviderCredential>,
    pub sources: Vec<PortableConfigApplySource>,
    pub physical_models: Vec<PortableConfigApplyPhysicalModel>,
    pub source_bindings: Vec<PortableConfigApplySourceBinding>,
    pub logical_models: Vec<PortableConfigApplyLogicalModel>,
    pub patch_variants: Vec<PortableConfigApplyPatchVariant>,
    pub rate_cards: Vec<PortableConfigApplyRateCard>,
    pub rate_versions: Vec<PortableConfigApplyRateVersion>,
    pub pricing_adjustments: Vec<PortableConfigApplyPricingAdjustment>,
    pub api_keys: Vec<PortableConfigApplyApiKey>,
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
            + self.counts.source_bindings
            + self.counts.logical_models
            + self.counts.patch_variants
            + self.counts.patch_rules
            + self.counts.rate_cards
            + self.counts.rate_versions
            + self.counts.model_rate_card_bindings
            + self.counts.pricing_adjustments
    }

    pub fn imported_api_key_count(&self) -> u64 {
        self.counts.api_keys
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct PortableConfigApplyProvider {
    pub id: i64,
    pub version_id: i64,
    pub provider_key: String,
    pub name: String,
    pub is_enabled: bool,
    pub credential_selection_mode: String,
    pub default_source_id: Option<i64>,
    pub balance_query_config_json: Option<String>,
    pub created_at: i64,
}

impl std::fmt::Debug for PortableConfigApplyProvider {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PortableConfigApplyProvider")
            .field("id", &self.id)
            .field("version_id", &self.version_id)
            .field("provider_key", &self.provider_key)
            .field("name", &self.name)
            .field("is_enabled", &self.is_enabled)
            .field("credential_selection_mode", &self.credential_selection_mode)
            .field("default_source_id", &self.default_source_id)
            .field(
                "balance_query_config_json",
                &self
                    .balance_query_config_json
                    .as_ref()
                    .map(|_| "<redacted>"),
            )
            .field("created_at", &self.created_at)
            .finish()
    }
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
}

impl std::fmt::Debug for PortableConfigApplyProviderCredential {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PortableConfigApplyProviderCredential")
            .field("id", &self.id)
            .field("provider_id", &self.provider_id)
            .field("is_enabled", &self.is_enabled)
            .field("created_at", &self.created_at)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableConfigApplySource {
    pub id: i64,
    pub provider_id: i64,
    pub version_id: i64,
    pub wire_family: String,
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
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableConfigApplyPhysicalModel {
    pub id: i64,
    pub provider_id: i64,
    pub version_id: i64,
    pub public_name: String,
    pub upstream_model_name: String,
    pub model_kind: String,
    pub source_selection_mode: String,
    pub billing_mode: String,
    pub current_rate_card_id: Option<i64>,
    pub is_enabled: bool,
    pub direct_access_enabled: bool,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableConfigApplySourceBinding {
    pub model_version_id: i64,
    pub provider_id: i64,
    pub source_id: i64,
    pub is_default: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableConfigApplyLogicalModel {
    pub id: i64,
    pub version_id: i64,
    pub public_name: String,
    pub description: Option<String>,
    pub model_kind: String,
    pub target_model_id: i64,
    pub is_enabled: bool,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableConfigApplyPatchVariant {
    pub id: i64,
    pub version_id: i64,
    pub source_id: i64,
    pub model_id: Option<i64>,
    pub suffix: Option<String>,
    pub is_enabled: bool,
    pub expose_in_models: bool,
    pub rules_schema_version: i32,
    pub rules_payload: String,
    pub payload_hash: [u8; 32],
    pub rule_count: u64,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableConfigApplyRateCard {
    pub id: i64,
    pub name_key: String,
    pub name: String,
    pub description: Option<String>,
    pub model_kind: String,
    pub currency_code: String,
    pub archived_at: Option<i64>,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableConfigApplyRateVersion {
    pub id: i64,
    pub rate_card_id: i64,
    pub version_no: i64,
    pub effective_from: i64,
    pub pricing_schema_version: i32,
    pub pricing_payload: String,
    pub payload_hash: [u8; 32],
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableConfigApplyPricingAdjustment {
    pub id: i64,
    pub model_id: i64,
    pub name: String,
    pub description: Option<String>,
    pub factor_ppm: i64,
    pub starts_at: i64,
    pub ends_at: i64,
    pub stopped_at: Option<i64>,
    pub created_at: i64,
}

#[derive(Clone, PartialEq, Eq)]
pub struct PortableConfigApplyApiKey {
    pub id: i64,
    pub version_id: i64,
    pub credential_id: i64,
    pub api_key_hash: String,
    pub key_prefix: String,
    pub key_last4: String,
    pub name: String,
    pub description: Option<String>,
    pub expires_at: Option<i64>,
    pub secret: Option<StoredSecretEnvelope>,
    pub created_at: i64,
    pub credit_account: PortableConfigApplyCreditAccount,
}

impl std::fmt::Debug for PortableConfigApplyApiKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PortableConfigApplyApiKey")
            .field("id", &self.id)
            .field("version_id", &self.version_id)
            .field("credential_id", &self.credential_id)
            .field("name", &self.name)
            .field("expires_at", &self.expires_at)
            .field("created_at", &self.created_at)
            .field("credit_account", &self.credit_account)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableConfigApplyCreditAccount {
    pub id: i64,
    pub api_key_id: i64,
    pub currency: AccountCurrency,
    pub created_at: i64,
}
