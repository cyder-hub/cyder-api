use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub use crate::portable_config::container::{
    CONTAINER_VERSION, MAX_MANIFEST_COUNT as MAX_RESOURCE_ITEMS, MAX_RESOURCE_BYTES,
};
use crate::{
    canonical::{BoundedJsonValue, CanonicalJsonError},
    payload::{MAX_REQUEST_PATCH_JSON_DEPTH, MAX_REQUEST_PATCH_VALUE_BYTES},
};

use super::{V2DownstreamCredential, V2Secret};

pub const RESOURCE_SCHEMA_VERSION: u16 = 2;
pub const MODULE_SCHEMA_VERSION: u16 = 1;
pub const RECEIPT_PAYLOAD_SCHEMA_VERSION: u16 = 1;

macro_rules! closed_enum {
    ($name:ident { $($variant:ident),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "SCREAMING_SNAKE_CASE")]
        pub enum $name { $($variant),+ }
    };
}

closed_enum!(V2CredentialSelectionMode { Queue, Random });
closed_enum!(V2ProviderBalanceAuthType {
    BearerApiKey,
    AnthropicApiKey,
    GeminiApiKey,
    VertexOauth
});
closed_enum!(V2WireFamily {
    Openai,
    Responses,
    Anthropic,
    Gemini
});
closed_enum!(V2UpstreamProfileType {
    Openai,
    OpenaiCompatible,
    Gemini,
    Vertex,
    Anthropic,
    Responses,
    GeminiOpenai,
});
closed_enum!(V2ReportedCostProfile {
    None,
    OpenrouterUsageCostUsd
});
closed_enum!(V2ModelKind {
    Chat,
    Embedding,
    Rerank
});
closed_enum!(V2BillingMode { Free, Metered });
closed_enum!(V2SourceSelectionMode {
    InheritAll,
    Explicit
});
closed_enum!(V2RequestPatchPlacement {
    Header,
    Query,
    Body
});
closed_enum!(V2RequestPatchOperation { Set, Remove });
closed_enum!(V2CurrencyCode {
    Cny,
    Usd,
    Jpy,
    Eur,
    Gbp
});
closed_enum!(V2AccountCurrency { Cny, Usd });
closed_enum!(V2UsageMeter {
    TokenUncachedInput,
    TokenCacheWrite,
    TokenCacheRead,
    TokenOutput,
    RequestCount,
    ImageInputCount,
    ImageOutputCount,
});
closed_enum!(V2ChargeTrigger {
    UpstreamSuccess,
    UpstreamDispatched
});

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2Manifest {
    pub container_version: u16,
    pub resource_schema_version: u16,
    pub manifest_id: String,
    pub exported_at: i64,
    pub modules: V2ManifestModules,
}

impl V2Manifest {
    pub fn new(manifest_id: String, exported_at: i64, modules: V2ManifestModules) -> Self {
        Self {
            container_version: CONTAINER_VERSION,
            resource_schema_version: RESOURCE_SCHEMA_VERSION,
            manifest_id,
            exported_at,
            modules,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2ManifestModules {
    pub provider_connectivity: V2ProviderConnectivityModule,
    pub physical_model: V2PhysicalModelModule,
    pub logical_model: V2LogicalModelModule,
    pub request_patch: V2RequestPatchModule,
    pub cost_configuration: V2CostConfigurationModule,
    pub downstream_api_key: V2DownstreamApiKeyModule,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2ProviderConnectivityModule {
    pub schema_version: u16,
    pub providers: Vec<V2ProviderResource>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2ProviderResource {
    pub provider_ref: String,
    pub provider_key: String,
    pub name: String,
    pub is_enabled: bool,
    pub credential_selection_mode: V2CredentialSelectionMode,
    pub default_source_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub balance_query_config: Option<V2ProviderBalanceQueryConfig>,
    pub sources: Vec<V2SourceResource>,
    pub credentials: Vec<V2ProviderCredentialResource>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2ProviderBalanceQueryConfig {
    pub url: String,
    pub auth_type: V2ProviderBalanceAuthType,
    pub currency: String,
    pub use_proxy: bool,
    pub expression: String,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2ProviderCredentialResource {
    pub credential_ref: String,
    pub description: Option<String>,
    pub key_prefix: String,
    pub key_last4: String,
    pub secret: V2Secret,
    pub is_enabled: bool,
}

impl fmt::Debug for V2ProviderCredentialResource {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("V2ProviderCredentialResource")
            .field("credential_ref", &self.credential_ref)
            .field("description", &self.description)
            .field("key_prefix", &"<redacted>")
            .field("key_last4", &"<redacted>")
            .field("secret", &"<redacted>")
            .field("is_enabled", &self.is_enabled)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2SourceResource {
    pub source_ref: String,
    pub wire_family: V2WireFamily,
    pub profile_type: V2UpstreamProfileType,
    pub reported_cost_profile: V2ReportedCostProfile,
    pub base_url: String,
    pub use_proxy: bool,
    pub chat_completions_enabled: Option<bool>,
    pub chat_completions_path_override: Option<String>,
    pub embeddings_enabled: Option<bool>,
    pub embeddings_path_override: Option<String>,
    pub rerank_enabled: Option<bool>,
    pub rerank_path_override: Option<String>,
    pub is_enabled: bool,
}

impl fmt::Debug for V2SourceResource {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("V2SourceResource")
            .field("source_ref", &self.source_ref)
            .field("wire_family", &self.wire_family)
            .field("profile_type", &self.profile_type)
            .field("reported_cost_profile", &self.reported_cost_profile)
            .field("base_url", &"<redacted>")
            .field("use_proxy", &self.use_proxy)
            .field("is_enabled", &self.is_enabled)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2PhysicalModelModule {
    pub schema_version: u16,
    pub physical_models: Vec<V2PhysicalModelResource>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2PhysicalModelResource {
    pub model_ref: String,
    pub provider_ref: String,
    pub public_name: String,
    pub upstream_model_name: String,
    pub model_kind: V2ModelKind,
    pub source_selection_mode: V2SourceSelectionMode,
    pub billing_mode: V2BillingMode,
    pub current_rate_card_ref: Option<String>,
    pub is_enabled: bool,
    pub direct_access_enabled: bool,
    pub source_bindings: Vec<V2SourceBinding>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2SourceBinding {
    pub source_ref: String,
    pub is_default: bool,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2LogicalModelModule {
    pub schema_version: u16,
    pub logical_models: Vec<V2LogicalModelResource>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2LogicalModelResource {
    pub logical_model_ref: String,
    pub public_name: String,
    pub description: Option<String>,
    pub model_kind: V2ModelKind,
    pub target_model_ref: String,
    pub is_enabled: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub struct V2PatchValue(BoundedJsonValue);

impl V2PatchValue {
    pub fn try_from_value(value: serde_json::Value) -> Result<Self, CanonicalJsonError> {
        BoundedJsonValue::try_from_value(
            value,
            MAX_REQUEST_PATCH_VALUE_BYTES,
            MAX_REQUEST_PATCH_JSON_DEPTH,
        )
        .map(Self)
    }

    pub fn canonical_bytes(&self) -> &[u8] {
        self.0.canonical_bytes()
    }

    pub fn to_value(&self) -> Result<serde_json::Value, CanonicalJsonError> {
        self.0.clone().into_value()
    }
}

impl fmt::Debug for V2PatchValue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("<redacted>")
    }
}

impl Serialize for V2PatchValue {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        self.0.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for V2PatchValue {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        BoundedJsonValue::deserialize_with_limits(
            deserializer,
            MAX_REQUEST_PATCH_VALUE_BYTES,
            MAX_REQUEST_PATCH_JSON_DEPTH,
        )
        .map(Self)
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2RequestPatchModule {
    pub schema_version: u16,
    pub variants: Vec<V2PatchVariantResource>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2PatchVariantResource {
    pub variant_ref: String,
    pub source_ref: String,
    pub model_ref: Option<String>,
    pub suffix: Option<String>,
    pub is_enabled: bool,
    pub expose_in_models: bool,
    pub rules: Vec<V2PatchRuleResource>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2PatchRuleResource {
    pub placement: V2RequestPatchPlacement,
    pub target: String,
    pub operation: V2RequestPatchOperation,
    #[serde(
        default,
        with = "::serde_with::rust::double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub value_json: Option<Option<V2PatchValue>>,
    pub description: Option<String>,
}

impl fmt::Debug for V2PatchRuleResource {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("V2PatchRuleResource")
            .field("placement", &self.placement)
            .field("target", &"<redacted>")
            .field("operation", &self.operation)
            .field("value_json", &"<redacted>")
            .field("description", &"<redacted>")
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2CostConfigurationModule {
    pub schema_version: u16,
    pub rate_cards: Vec<V2RateCardResource>,
    pub pricing_adjustments: Vec<V2PricingAdjustmentResource>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2RateCardResource {
    pub rate_card_ref: String,
    pub name_key: String,
    pub name: String,
    pub description: Option<String>,
    pub model_kind: V2ModelKind,
    pub currency_code: V2CurrencyCode,
    pub archived: bool,
    pub versions: Vec<V2RateCardVersionResource>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2RateCardVersionResource {
    pub version_ref: String,
    pub effective_from: i64,
    pub pricing: V2PricingPayload,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2PricingPayload {
    pub standard: Option<V2PriceProfile>,
    pub scheduled: Option<V2ScheduledPricing>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2ScheduledPricing {
    pub default_profile: V2PriceProfile,
    pub alternate_profile: V2PriceProfile,
    pub timezone: String,
    pub windows: Vec<V2ScheduleWindow>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2PriceProfile {
    pub base: V2PriceBand,
    pub tiers: Vec<V2PriceBand>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2PriceBand {
    pub min_total_input_tokens: i64,
    pub items: Vec<V2PriceItem>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2PriceItem {
    pub meter: V2UsageMeter,
    pub amount_picos: i64,
    pub pricing_quantity: i64,
    pub charge_trigger: Option<V2ChargeTrigger>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2ScheduleWindow {
    pub day_selector: V2DaySelector,
    pub start_minute: i16,
    pub end_minute: i16,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub enum V2DaySelector {
    EveryDay,
    Weekdays,
    Weekends,
    ExplicitDays { weekdays: Vec<i16> },
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2PricingAdjustmentResource {
    pub adjustment_ref: String,
    pub model_ref: String,
    pub name: String,
    pub description: Option<String>,
    pub factor_ppm: i64,
    pub starts_at: i64,
    pub ends_at: i64,
    pub stopped_at: Option<i64>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2DownstreamApiKeyModule {
    pub schema_version: u16,
    pub api_keys: Vec<V2DownstreamApiKeyResource>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct V2DownstreamApiKeyResource {
    pub api_key_ref: String,
    pub name: String,
    pub description: Option<String>,
    pub expires_at: Option<i64>,
    pub account_currency: V2AccountCurrency,
    pub credential: V2DownstreamCredential,
}
