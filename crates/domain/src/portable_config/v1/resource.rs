use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use zeroize::Zeroize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum V1ProviderApiKeyMode {
    Queue,
    Random,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum V1UpstreamProfileType {
    Openai,
    OpenaiCompatible,
    Gemini,
    Vertex,
    Anthropic,
    Responses,
    GeminiOpenai,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum V1ReportedCostProfile {
    None,
    OpenrouterUsageCostUsd,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum V1ModelKind {
    Chat,
    Embedding,
    Rerank,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum V1BillingMode {
    Free,
    Metered,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum V1AccountCurrency {
    Cny,
    Usd,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum V1RequestPatchPlacement {
    Header,
    Query,
    Body,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum V1RequestPatchOperation {
    Set,
    Remove,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum V1SourceSelectionMode {
    InheritAll,
    Explicit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum V1RateCardState {
    Active,
    Archived,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum V1RateVersionState {
    Draft,
    Published,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum V1PromotionScope {
    Provider,
    Model,
}

/// A redacted UTF-8 secret which is only serialized inside the encrypted
/// resource plaintext.  Its Debug implementation never exposes the value.
#[derive(Clone, PartialEq, Eq)]
pub struct V1Secret(String);

impl V1Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_inner(mut self) -> String {
        std::mem::take(&mut self.0)
    }
}

impl fmt::Debug for V1Secret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("<redacted>")
    }
}

impl Serialize for V1Secret {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for V1Secret {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        String::deserialize(deserializer).map(Self)
    }
}

impl Drop for V1Secret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// A verifier is authentication material too; keep its digest in the same
/// zeroizing, redacted buffer as plaintext secrets while preserving the V1
/// wire representation as a JSON string.
pub type V1VerifierDigest = V1Secret;

/// Stable tagged credential union for downstream API keys.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE")]
#[serde(deny_unknown_fields)]
pub enum V1SecretCredential {
    PlaintextSecret {
        secret: V1Secret,
    },
    Sha256VerifierV1 {
        digest_hex: V1VerifierDigest,
        key_prefix: String,
        key_last4: String,
    },
}

impl fmt::Debug for V1SecretCredential {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PlaintextSecret { .. } => formatter
                .debug_struct("PlaintextSecret")
                .field("secret", &"<redacted>")
                .finish(),
            Self::Sha256VerifierV1 { .. } => formatter
                .debug_struct("Sha256VerifierV1")
                .field("digest_hex", &"<redacted>")
                .field("key_prefix", &"<redacted>")
                .field("key_last4", &"<redacted>")
                .finish(),
        }
    }
}

/// Stable credential union for Provider API keys.  Provider secrets are
/// required to be plaintext in the encrypted manifest; unlike downstream keys
/// there is no verifier-only fallback for an upstream credential.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V1SecretCredentialResource {
    pub credential_ref: String,
    pub description: Option<String>,
    pub key_prefix: String,
    pub key_last4: String,
    pub secret: V1Secret,
    pub is_enabled: bool,
}

impl fmt::Debug for V1SecretCredentialResource {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("V1SecretCredentialResource")
            .field("credential_ref", &self.credential_ref)
            .field("description", &self.description)
            .field("key_prefix", &"<redacted>")
            .field("key_last4", &"<redacted>")
            .field("secret", &"<redacted>")
            .field("is_enabled", &self.is_enabled)
            .finish()
    }
}

pub type V1VerifierCredential = V1SecretCredential;

/// One Provider and its nested source/credential aggregates.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V1ProviderResource {
    pub provider_ref: String,
    pub provider_key: String,
    pub name: String,
    pub is_enabled: bool,
    pub provider_api_key_mode: V1ProviderApiKeyMode,
    pub sources: Vec<V1SourceResource>,
    pub credentials: Vec<V1SecretCredentialResource>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V1SourceResource {
    pub source_ref: String,
    pub profile_type: V1UpstreamProfileType,
    pub reported_cost_profile: V1ReportedCostProfile,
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
    pub credential_ref: Option<String>,
}

impl fmt::Debug for V1SourceResource {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("V1SourceResource")
            .field("source_ref", &"<redacted>")
            .field("profile_type", &self.profile_type)
            .field("reported_cost_profile", &self.reported_cost_profile)
            .field("base_url", &"<redacted>")
            .field("use_proxy", &self.use_proxy)
            .field("chat_completions_enabled", &self.chat_completions_enabled)
            .field("chat_completions_path_override", &"<redacted>")
            .field("embeddings_enabled", &self.embeddings_enabled)
            .field("embeddings_path_override", &"<redacted>")
            .field("rerank_enabled", &self.rerank_enabled)
            .field("rerank_path_override", &"<redacted>")
            .field("is_enabled", &self.is_enabled)
            .field("is_default", &self.is_default)
            .field("credential_ref", &"<redacted>")
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V1ProviderConnectivityModule {
    pub schema_version: u16,
    pub providers: Vec<V1ProviderResource>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V1SourceSelection {
    pub source_ref: String,
    pub is_default: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V1PhysicalModelResource {
    pub model_ref: String,
    pub provider_ref: String,
    pub model_name: String,
    pub real_model_name: Option<String>,
    pub model_kind: V1ModelKind,
    pub source_selection_mode: V1SourceSelectionMode,
    pub billing_mode: V1BillingMode,
    pub is_enabled: bool,
    pub is_direct_access_enabled: bool,
    pub source_selections: Vec<V1SourceSelection>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V1PhysicalModelModule {
    pub schema_version: u16,
    pub physical_models: Vec<V1PhysicalModelResource>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V1LogicalModelResource {
    pub logical_model_ref: String,
    pub name: String,
    pub description: Option<String>,
    pub model_kind: V1ModelKind,
    pub target_model_ref: String,
    pub is_enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V1LogicalModelModule {
    pub schema_version: u16,
    pub logical_models: Vec<V1LogicalModelResource>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V1PatchRuleResource {
    pub rule_ref: String,
    pub placement: V1RequestPatchPlacement,
    pub target: String,
    pub operation: V1RequestPatchOperation,
    /// The outer option distinguishes an omitted field from an explicit JSON
    /// null.  The inner option keeps REMOVE (null) distinct from SET null.
    #[serde(
        default,
        with = "::serde_with::rust::double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub value_json: Option<Option<serde_json::Value>>,
    pub description: Option<String>,
}

impl fmt::Debug for V1PatchRuleResource {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("V1PatchRuleResource")
            .field("rule_ref", &"<redacted>")
            .field("placement", &self.placement)
            .field("target", &"<redacted>")
            .field("operation", &self.operation)
            .field("value_json", &"<redacted>")
            .field("description", &"<redacted>")
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V1PatchVariantResource {
    pub variant_ref: String,
    pub source_ref: String,
    pub model_ref: Option<String>,
    pub suffix: Option<String>,
    pub is_enabled: bool,
    pub expose_in_models: bool,
    pub rules: Vec<V1PatchRuleResource>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V1RequestPatchModule {
    pub schema_version: u16,
    pub variants: Vec<V1PatchVariantResource>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V1PriceItemResource {
    pub meter: String,
    pub amount_picos: i64,
    pub pricing_quantity: i64,
    pub charge_trigger: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V1PriceBandResource {
    pub min_total_input_tokens: i64,
    pub items: Vec<V1PriceItemResource>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V1TimeWindowResource {
    pub weekday: i16,
    pub start_minute: i16,
    pub end_minute: i16,
    pub multiplier_ppm: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V1RateVersionResource {
    pub version_ref: String,
    pub version_number: i64,
    pub state: V1RateVersionState,
    pub effective_from: Option<i64>,
    pub base: Option<V1PriceBandResource>,
    pub tiers: Vec<V1PriceBandResource>,
    pub time_windows: Vec<V1TimeWindowResource>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V1RateCardResource {
    pub rate_card_ref: String,
    pub name: String,
    pub name_key: String,
    pub description: Option<String>,
    pub model_kind: V1ModelKind,
    pub currency_code: String,
    pub state: V1RateCardState,
    pub versions: Vec<V1RateVersionResource>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V1ModelRateCardBinding {
    pub model_ref: String,
    pub rate_card_ref: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V1PromotionResource {
    pub promotion_ref: String,
    pub name: String,
    pub description: Option<String>,
    pub scope: V1PromotionScope,
    pub target_ref: String,
    pub multiplier_ppm: i64,
    pub starts_at: i64,
    pub ends_at: Option<i64>,
    pub cancelled_at: Option<i64>,
    pub terminated_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V1CostConfigurationModule {
    pub schema_version: u16,
    pub rate_cards: Vec<V1RateCardResource>,
    pub model_bindings: Vec<V1ModelRateCardBinding>,
    pub promotions: Vec<V1PromotionResource>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V1DownstreamApiKeyResource {
    pub api_key_ref: String,
    pub name: String,
    pub description: Option<String>,
    pub expires_at: Option<i64>,
    pub account_currency: V1AccountCurrency,
    pub credential: V1SecretCredential,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V1DownstreamApiKeyModule {
    pub schema_version: u16,
    pub api_keys: Vec<V1DownstreamApiKeyResource>,
}
