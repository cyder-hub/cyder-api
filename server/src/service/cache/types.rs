use bincode::{Decode, Encode};
// Cache-specific types optimized for caching layer
// These structures contain only the fields needed for cache operations,
// reducing memory footprint and improving cache performance.

use crate::database::model_source_binding::ModelSourceBinding;
use crate::database::request_patch::RequestPatchVariantAggregate;
use crate::database::{api_key::ApiKey, api_key_acl_rule::ApiKeyAclRule};
use crate::schema::enum_def::{
    Action, BillingMode, ModelKind, ProviderApiKeyMode, ReportedCostProfile, RequestPatchOperation,
    RequestPatchPlacement, RuleScope, UpstreamProfileType,
};
use serde::{Deserialize, Serialize, de};
use serde_with::serde_as;
use std::sync::Arc;

/// Represents an entry in the cache, which can either be a value (Positive)
/// or a marker indicating the value does not exist (Negative).
#[serde_as]
#[derive(PartialEq, Debug, Clone, Serialize, Deserialize, Encode, Decode)]
pub enum CacheEntry<T: Clone + Serialize + de::DeserializeOwned> {
    Positive(#[serde_as(as = "Arc<serde_with::Same>")] Arc<T>),
    Negative,
}

/// Unified API key cache snapshot used by request admission.
#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode)]
pub struct CacheApiKey {
    pub id: i64,
    pub api_key_hash: String,
    pub key_prefix: String,
    pub key_last4: String,
    pub name: String,
    pub description: Option<String>,
    pub default_action: Action,
    pub is_enabled: bool,
    pub expires_at: Option<i64>,
    pub rate_limit_rpm: Option<i32>,
    pub max_concurrent_requests: Option<i32>,
    pub quota_daily_requests: Option<i64>,
    pub quota_daily_tokens: Option<i64>,
    pub quota_monthly_tokens: Option<i64>,
    pub acl_rules: Vec<CacheApiKeyAclRule>,
}

/// Source binding frozen into the model cache snapshot.
#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct CacheModelSourceBinding {
    pub source_id: i64,
    pub is_default: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct CacheModelRateCardBinding {
    pub rate_card_id: i64,
    pub revision: i64,
}

/// Cached model with only fields needed by selection and execution.
#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct CacheModel {
    pub id: i64,
    pub provider_id: i64,
    pub model_name: String,
    pub real_model_name: Option<String>,
    pub model_kind: ModelKind,
    pub billing_mode: BillingMode,
    pub source_selection_mode: String,
    pub source_bindings: Vec<CacheModelSourceBinding>,
    pub rate_card_binding: Option<CacheModelRateCardBinding>,
    pub is_enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct CachePublishedVersionRef {
    pub version_id: i64,
    pub version_number: i64,
    pub revision: i64,
    pub effective_from: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct CacheRateCardTimeline {
    pub rate_card_id: i64,
    pub state: String,
    pub model_kind: ModelKind,
    pub currency_code: String,
    pub versions: Vec<CachePublishedVersionRef>,
}

/// Arbitrary-time Promotion timeline. Phase and effective winner are deliberately
/// derived by callers for each pricing timestamp and are never cached.
#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct CachePromotionTimelineEntry {
    pub promotion_id: i64,
    pub revision: i64,
    pub multiplier_ppm: i64,
    pub starts_at: i64,
    pub ends_at: Option<i64>,
}

impl CachePromotionTimelineEntry {
    pub fn try_into_snapshot(
        self,
        target: crate::cost::promotion::PromotionTarget,
    ) -> Result<crate::cost::promotion::PromotionSnapshot, String> {
        let multiplier = crate::cost::promotion::PromotionMultiplier::from_ppm(self.multiplier_ppm)
            .map_err(|error| error.to_string())?;
        crate::cost::promotion::PromotionSnapshot::try_new(
            self.promotion_id,
            self.revision,
            target,
            multiplier,
            self.starts_at,
            self.ends_at,
            None,
            None,
        )
        .map_err(|error| error.to_string())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct CachePromotionTimeline {
    pub scope: String,
    pub target_id: i64,
    pub entries: Vec<CachePromotionTimelineEntry>,
}

impl CachePromotionTimeline {
    pub fn target(&self) -> Result<crate::cost::promotion::PromotionTarget, String> {
        match self.scope.as_str() {
            "PROVIDER" => crate::cost::promotion::PromotionTarget::provider(self.target_id)
                .map_err(|error| error.to_string()),
            "MODEL" => crate::cost::promotion::PromotionTarget::model(self.target_id)
                .map_err(|error| error.to_string()),
            _ => Err("cached Promotion timeline has an unknown scope".to_string()),
        }
    }

    pub fn resolve(&self, pricing_at: i64) -> Result<Option<CachePromotionTimelineEntry>, String> {
        let target = self.target()?;
        let mut winner = None;
        for entry in &self.entries {
            let snapshot = entry.clone().try_into_snapshot(target)?;
            if snapshot.is_effective_at(pricing_at)
                && winner
                    .as_ref()
                    .is_none_or(|selected: &CachePromotionTimelineEntry| {
                        (entry.starts_at, entry.promotion_id)
                            > (selected.starts_at, selected.promotion_id)
                    })
            {
                winner = Some(entry.clone());
            }
        }
        Ok(winner)
    }

    pub fn next_change_after(&self, pricing_at: i64) -> Option<i64> {
        self.entries
            .iter()
            .flat_map(|entry| [Some(entry.starts_at), entry.ends_at])
            .flatten()
            .filter(|boundary| *boundary > pricing_at)
            .min()
    }
}

impl CacheRateCardTimeline {
    pub fn resolve(
        &self,
        pricing_at: i64,
    ) -> Result<CachePublishedVersionRef, crate::cost::rate_card::PublishedVersionResolutionError>
    {
        let entries = self
            .versions
            .iter()
            .map(|version| crate::cost::rate_card::PublishedTimelineEntry {
                rate_card_id: self.rate_card_id,
                version_id: version.version_id,
                effective_from: version.effective_from,
            })
            .collect::<Vec<_>>();
        let selected = crate::cost::rate_card::resolve_published_version(
            self.rate_card_id,
            &entries,
            pricing_at,
        )?;
        Ok(self
            .versions
            .iter()
            .find(|version| version.version_id == selected.version_id)
            .expect("resolved timeline entry originates from this cache snapshot")
            .clone())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct CacheRateCardPriceItem {
    pub meter: String,
    pub amount_picos: i64,
    pub pricing_quantity: i64,
    pub charge_trigger: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct CacheRateCardPriceBand {
    pub min_total_input_tokens: i64,
    pub items: Vec<CacheRateCardPriceItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct CacheRateCardTouWindow {
    pub weekday: i16,
    pub start_minute: i16,
    pub end_minute: i16,
    pub multiplier_ppm: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct CachePublishedVersionSnapshot {
    pub rate_card_id: i64,
    pub version_id: i64,
    pub version_number: i64,
    pub revision: i64,
    pub model_kind: ModelKind,
    pub currency_code: String,
    pub effective_from: i64,
    pub base: CacheRateCardPriceBand,
    pub tiers: Vec<CacheRateCardPriceBand>,
    pub tou_windows: Vec<CacheRateCardTouWindow>,
}

impl CachePublishedVersionSnapshot {
    pub fn from_domain(snapshot: &crate::cost::rate_card::PublishedVersionSnapshot) -> Self {
        let config = snapshot.config().config();
        Self {
            rate_card_id: snapshot.rate_card_id(),
            version_id: snapshot.version_id(),
            version_number: snapshot.version_number().get(),
            revision: snapshot.revision().get(),
            model_kind: snapshot.model_kind(),
            currency_code: snapshot.currency().as_str().to_string(),
            effective_from: snapshot.effective_from(),
            base: cache_band(
                config
                    .base
                    .as_ref()
                    .expect("published config always contains a Base band"),
            ),
            tiers: config.tiers.iter().map(cache_band).collect(),
            tou_windows: config
                .tou_windows
                .iter()
                .map(|window| CacheRateCardTouWindow {
                    weekday: window.weekday,
                    start_minute: window.start_minute,
                    end_minute: window.end_minute,
                    multiplier_ppm: window.multiplier_ppm,
                })
                .collect(),
        }
    }

    pub fn try_into_domain(
        self,
    ) -> Result<crate::cost::rate_card::PublishedVersionSnapshot, String> {
        let currency = crate::cost::rate_card::CurrencyCode::parse(&self.currency_code)
            .map_err(|error| error.to_string())?;
        let config = crate::cost::rate_card::RateCardConfigCandidate {
            effective_from: Some(self.effective_from),
            base: Some(domain_band(self.base)?),
            tiers: self
                .tiers
                .into_iter()
                .map(domain_band)
                .collect::<Result<_, _>>()?,
            tou_windows: self
                .tou_windows
                .into_iter()
                .map(|window| crate::cost::rate_card::TouWindowCandidate {
                    weekday: window.weekday,
                    start_minute: window.start_minute,
                    end_minute: window.end_minute,
                    multiplier_ppm: window.multiplier_ppm,
                })
                .collect(),
        };
        let config =
            crate::cost::rate_card::ValidatedPublishedConfig::try_new(self.model_kind, config)
                .map_err(|error| error.to_string())?;
        crate::cost::rate_card::PublishedVersionSnapshot::try_new(
            self.rate_card_id,
            self.version_id,
            self.version_number,
            self.revision,
            self.model_kind,
            currency,
            self.effective_from,
            config,
        )
        .map_err(|error| error.to_string())
    }
}

fn cache_band(band: &crate::cost::rate_card::PriceBandCandidate) -> CacheRateCardPriceBand {
    CacheRateCardPriceBand {
        min_total_input_tokens: band.min_total_input_tokens,
        items: band
            .items
            .iter()
            .map(|item| CacheRateCardPriceItem {
                meter: item.meter.as_str().to_string(),
                amount_picos: item.amount_picos,
                pricing_quantity: item.pricing_quantity,
                charge_trigger: item.charge_trigger.map(|trigger| match trigger {
                    crate::cost::rate_card::ChargeTrigger::UpstreamSuccess => {
                        "UPSTREAM_SUCCESS".to_string()
                    }
                    crate::cost::rate_card::ChargeTrigger::UpstreamDispatched => {
                        "UPSTREAM_DISPATCHED".to_string()
                    }
                }),
            })
            .collect(),
    }
}

fn domain_band(
    band: CacheRateCardPriceBand,
) -> Result<crate::cost::rate_card::PriceBandCandidate, String> {
    use std::str::FromStr;

    Ok(crate::cost::rate_card::PriceBandCandidate {
        min_total_input_tokens: band.min_total_input_tokens,
        items: band
            .items
            .into_iter()
            .map(|item| {
                let meter = crate::usage::UsageMeter::from_str(&item.meter)
                    .map_err(|error| error.to_string())?;
                let charge_trigger = match item.charge_trigger.as_deref() {
                    None => None,
                    Some("UPSTREAM_SUCCESS") => {
                        Some(crate::cost::rate_card::ChargeTrigger::UpstreamSuccess)
                    }
                    Some("UPSTREAM_DISPATCHED") => {
                        Some(crate::cost::rate_card::ChargeTrigger::UpstreamDispatched)
                    }
                    Some(value) => return Err(format!("invalid charge trigger {value}")),
                };
                Ok(crate::cost::rate_card::PriceItemCandidate {
                    meter,
                    amount_picos: item.amount_picos,
                    pricing_quantity: item.pricing_quantity,
                    charge_trigger,
                })
            })
            .collect::<Result<_, String>>()?,
    })
}

/// Cached provider with only essential fields
#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode)]
pub struct CacheProvider {
    pub id: i64,
    pub provider_key: String,
    pub name: String,
    pub provider_api_key_mode: ProviderApiKeyMode,
    pub is_enabled: bool,
    pub upstream_sources: Vec<CacheUpstreamSource>,
}

/// Immutable execution entry nested under a cached logical provider.
#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct CacheUpstreamSource {
    pub id: i64,
    pub profile_type: UpstreamProfileType,
    pub reported_cost_profile: ReportedCostProfile,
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
}

impl From<crate::database::upstream_source::UpstreamSource> for CacheUpstreamSource {
    fn from(source: crate::database::upstream_source::UpstreamSource) -> Self {
        Self {
            id: source.id,
            profile_type: source.profile_type,
            reported_cost_profile: source.reported_cost_profile,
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
        }
    }
}

/// Immutable Source-bound Variant snapshot carried by the shared catalog.
#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct CacheRequestPatchVariant {
    pub id: i64,
    pub source_id: i64,
    pub model_id: Option<i64>,
    pub suffix: Option<String>,
    pub enabled: bool,
    pub expose_in_models: bool,
    pub rules: Vec<CacheRequestPatchRule>,
}

/// Cached aggregate catalog used by `/models` style listing endpoints
#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode)]
pub struct CacheModelsCatalog {
    pub providers: Vec<CacheProvider>,
    pub models: Vec<CacheModel>,
    pub request_patch_variants: Vec<CacheRequestPatchVariant>,
}

/// Cached provider API key selection. Secret material remains encrypted at rest and in cache.
#[derive(Clone, Serialize, Deserialize, Encode, Decode)]
pub struct CacheProviderKey {
    pub id: i64,
    pub provider_id: i64,
    pub key_prefix: String,
    pub key_last4: String,
    pub secret_ciphertext: Vec<u8>,
    pub secret_nonce: Vec<u8>,
    pub secret_format_version: i32,
    pub secret_key_fingerprint: String,
}

impl std::fmt::Debug for CacheProviderKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "CacheProviderKey {{ id: {}, provider_id: {}, secret_material: <redacted> }}",
            self.id, self.provider_id
        )
    }
}

impl CacheProviderKey {
    pub fn encrypted_secret(
        &self,
    ) -> Result<
        crate::service::secret_encryption::EncryptedSecret,
        crate::service::secret_encryption::SecretEncryptionError,
    > {
        crate::service::secret_encryption::EncryptedSecret::from_parts(
            self.secret_ciphertext.clone(),
            self.secret_nonce.clone(),
            self.secret_format_version,
            self.secret_key_fingerprint.clone(),
        )
    }
}

/// Embedded ACL rule carried by `CacheApiKey`.
#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode)]
pub struct CacheApiKeyAclRule {
    pub id: i64,
    pub effect: Action,
    pub priority: i32,
    pub scope: RuleScope,
    pub provider_id: Option<i64>,
    pub model_id: Option<i64>,
    pub is_enabled: bool,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub enum RequestPatchVariantOrigin {
    SourceBase,
    ModelBase,
    SourceSuffix,
    ModelSuffix,
}

#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RequestPatchSource {
    Variant {
        variant_id: i64,
        origin: RequestPatchVariantOrigin,
    },
}

impl RequestPatchSource {
    pub fn rule_id(&self) -> Option<i64> {
        match self {
            Self::Variant { .. } => None,
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::Variant { variant_id, origin } => {
                format!("request patch Variant {variant_id} ({origin:?})")
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub enum RequestPatchExplainStatus {
    Effective,
    Overridden,
    Conflicted,
    Masked,
    Dormant,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub enum RequestPatchTargetRelation {
    Equal,
    LowerAncestorOfHigher,
    LowerDescendantOfHigher,
}

#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct CacheRequestPatchRule {
    pub id: i64,
    pub variant_id: i64,
    pub placement: RequestPatchPlacement,
    pub target: String,
    pub operation: RequestPatchOperation,
    pub value_json: Option<String>,
    pub description: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct CacheResolvedRequestPatch {
    pub placement: RequestPatchPlacement,
    pub target: String,
    pub operation: RequestPatchOperation,
    pub value_json: Option<String>,
    pub source_variant_id: i64,
    pub source_rule_id: i64,
    pub source_origin: RequestPatchVariantOrigin,
    pub overridden_rule_ids: Vec<i64>,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct RuntimeResolvedRequestPatch {
    pub placement: RequestPatchPlacement,
    pub target: String,
    pub operation: RequestPatchOperation,
    pub value_json: Option<String>,
    pub source: RequestPatchSource,
    pub source_rule_id: Option<i64>,
    pub source_origin: Option<RequestPatchVariantOrigin>,
    pub overridden_rule_ids: Vec<i64>,
    pub overridden_sources: Vec<RequestPatchSource>,
    pub description: Option<String>,
}

impl RuntimeResolvedRequestPatch {
    pub fn source_label(&self) -> String {
        self.source.label()
    }
}

impl From<CacheResolvedRequestPatch> for RuntimeResolvedRequestPatch {
    fn from(rule: CacheResolvedRequestPatch) -> Self {
        let source = RequestPatchSource::Variant {
            variant_id: rule.source_variant_id,
            origin: rule.source_origin.clone(),
        };
        let overridden_sources = Vec::new();

        Self {
            placement: rule.placement,
            target: rule.target,
            operation: rule.operation,
            value_json: rule.value_json,
            source_rule_id: Some(rule.source_rule_id),
            source_origin: Some(rule.source_origin),
            source,
            overridden_rule_ids: rule.overridden_rule_ids,
            overridden_sources,
            description: rule.description,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct RuntimeRequestPatchConflict {
    pub placement: RequestPatchPlacement,
    pub lower_priority_source: RequestPatchSource,
    pub lower_priority_rule_id: i64,
    pub higher_priority_source: RequestPatchSource,
    pub higher_priority_rule_id: i64,
    pub lower_priority_target: String,
    pub higher_priority_target: String,
    pub target_relation: RequestPatchTargetRelation,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct CacheRequestPatchConflict {
    pub lower_priority_variant_id: i64,
    pub lower_priority_rule_id: i64,
    pub higher_priority_variant_id: i64,
    pub higher_priority_rule_id: i64,
    pub lower_priority_origin: RequestPatchVariantOrigin,
    pub higher_priority_origin: RequestPatchVariantOrigin,
    pub placement: RequestPatchPlacement,
    pub lower_priority_target: String,
    pub higher_priority_target: String,
    pub target_relation: RequestPatchTargetRelation,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct CacheRequestPatchExplainEntry {
    pub rule: CacheRequestPatchRule,
    pub origin: RequestPatchVariantOrigin,
    pub status: RequestPatchExplainStatus,
    pub effective_rule_id: Option<i64>,
    pub conflict_with_rule_ids: Vec<i64>,
    pub message: Option<String>,
}

impl From<RequestPatchVariantAggregate> for CacheRequestPatchVariant {
    fn from(aggregate: RequestPatchVariantAggregate) -> Self {
        Self {
            id: aggregate.variant.id,
            source_id: aggregate.variant.source_id,
            model_id: aggregate.variant.model_id,
            suffix: aggregate.variant.suffix,
            enabled: aggregate.variant.enabled,
            expose_in_models: aggregate.variant.expose_in_models,
            rules: aggregate
                .rules
                .into_iter()
                .map(|rule| CacheRequestPatchRule {
                    id: rule.id,
                    variant_id: rule.variant_id,
                    placement: rule.placement,
                    target: rule.target,
                    operation: rule.operation,
                    value_json: rule.value_json,
                    description: rule.description,
                    created_at: rule.created_at,
                    updated_at: rule.updated_at,
                })
                .collect(),
        }
    }
}

// Conversion implementations from database types to cache types

impl CacheApiKey {
    pub fn from_db(row: ApiKey, acl_rules: Vec<ApiKeyAclRule>) -> Self {
        Self {
            id: row.id,
            api_key_hash: row.api_key_hash,
            key_prefix: row.key_prefix,
            key_last4: row.key_last4,
            name: row.name,
            description: row.description,
            default_action: row.default_action,
            is_enabled: row.is_enabled,
            expires_at: row.expires_at,
            rate_limit_rpm: row.rate_limit_rpm,
            max_concurrent_requests: row.max_concurrent_requests,
            quota_daily_requests: row.quota_daily_requests,
            quota_daily_tokens: row.quota_daily_tokens,
            quota_monthly_tokens: row.quota_monthly_tokens,
            acl_rules: acl_rules.into_iter().map(Into::into).collect(),
        }
    }

    pub fn is_active_at(&self, now_ms: i64) -> bool {
        self.is_enabled && self.expires_at.is_none_or(|expires_at| expires_at > now_ms)
    }
}

impl CacheModel {
    pub fn from_db_with_bindings(
        db: crate::database::model::Model,
        source_bindings: Vec<ModelSourceBinding>,
    ) -> Self {
        Self::from_db_with_bindings_and_rate_card(db, source_bindings, None)
    }

    pub fn from_db_with_bindings_and_rate_card(
        db: crate::database::model::Model,
        source_bindings: Vec<ModelSourceBinding>,
        rate_card_binding: Option<crate::database::rate_card::PersistedModelRateCardBinding>,
    ) -> Self {
        Self {
            id: db.id,
            provider_id: db.provider_id,
            real_model_name: db.real_model_name,
            model_name: db.model_name,
            model_kind: db.model_kind,
            billing_mode: db.billing_mode,
            source_selection_mode: db.source_selection_mode,
            source_bindings: source_bindings
                .into_iter()
                .map(|binding| CacheModelSourceBinding {
                    source_id: binding.source_id,
                    is_default: binding.is_default,
                })
                .collect(),
            rate_card_binding: rate_card_binding.map(|binding| CacheModelRateCardBinding {
                rate_card_id: binding.rate_card_id,
                revision: binding.revision.get(),
            }),
            is_enabled: db.is_enabled,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CacheModel, CacheModelRateCardBinding, CacheModelSourceBinding, CachePromotionTimeline,
        CachePromotionTimelineEntry, CachePublishedVersionRef, CachePublishedVersionSnapshot,
        CacheRateCardPriceBand, CacheRateCardPriceItem, CacheRateCardTimeline,
        CacheRateCardTouWindow,
    };

    #[test]
    fn promotion_timeline_roundtrips_and_resolves_half_open_boundaries() {
        let timeline = CachePromotionTimeline {
            scope: "MODEL".to_string(),
            target_id: 42,
            entries: vec![
                CachePromotionTimelineEntry {
                    promotion_id: 101,
                    revision: 2,
                    multiplier_ppm: 900_000,
                    starts_at: 100,
                    ends_at: Some(200),
                },
                CachePromotionTimelineEntry {
                    promotion_id: 102,
                    revision: 0,
                    multiplier_ppm: 800_000,
                    starts_at: 200,
                    ends_at: None,
                },
            ],
        };
        let encoded = bincode::encode_to_vec(&timeline, bincode::config::standard()).unwrap();
        let (decoded, consumed) = bincode::decode_from_slice::<CachePromotionTimeline, _>(
            &encoded,
            bincode::config::standard(),
        )
        .unwrap();
        assert_eq!(decoded, timeline);
        assert_eq!(consumed, encoded.len());
        assert!(decoded.resolve(99).unwrap().is_none());
        assert_eq!(decoded.resolve(100).unwrap().unwrap().promotion_id, 101);
        assert_eq!(decoded.resolve(199).unwrap().unwrap().promotion_id, 101);
        assert_eq!(decoded.resolve(200).unwrap().unwrap().promotion_id, 102);
        assert_eq!(
            decoded.resolve(i64::MAX).unwrap().unwrap().promotion_id,
            102
        );
    }

    #[test]
    fn cache_model_roundtrip_preserves_source_selection_snapshot() {
        let model = CacheModel {
            id: 1,
            provider_id: 2,
            model_name: "model".to_string(),
            real_model_name: Some("real-model".to_string()),
            model_kind: crate::schema::enum_def::ModelKind::Chat,
            billing_mode: crate::schema::enum_def::BillingMode::Metered,
            source_selection_mode: "EXPLICIT".to_string(),
            source_bindings: vec![CacheModelSourceBinding {
                source_id: 3,
                is_default: true,
            }],
            rate_card_binding: Some(CacheModelRateCardBinding {
                rate_card_id: 4,
                revision: 5,
            }),
            is_enabled: true,
        };
        let encoded = bincode::encode_to_vec(&model, bincode::config::standard())
            .expect("cache model should encode");
        let (decoded, consumed) =
            bincode::decode_from_slice::<CacheModel, _>(&encoded, bincode::config::standard())
                .expect("cache model should decode");

        assert_eq!(decoded, model);
        assert_eq!(consumed, encoded.len());
    }

    #[test]
    fn rate_card_cache_dtos_roundtrip_and_reuse_domain_timeline_resolution() {
        let timeline = CacheRateCardTimeline {
            rate_card_id: 10,
            state: "ARCHIVED".to_string(),
            model_kind: crate::schema::enum_def::ModelKind::Chat,
            currency_code: "USD".to_string(),
            versions: vec![
                CachePublishedVersionRef {
                    version_id: 101,
                    version_number: 1,
                    revision: 2,
                    effective_from: 100,
                },
                CachePublishedVersionRef {
                    version_id: 102,
                    version_number: 2,
                    revision: 2,
                    effective_from: 200,
                },
            ],
        };
        let encoded = bincode::encode_to_vec(&timeline, bincode::config::standard()).unwrap();
        let (decoded, consumed) = bincode::decode_from_slice::<CacheRateCardTimeline, _>(
            &encoded,
            bincode::config::standard(),
        )
        .unwrap();
        assert_eq!(decoded, timeline);
        assert_eq!(consumed, encoded.len());
        assert_eq!(decoded.resolve(199).unwrap().version_id, 101);
        assert_eq!(decoded.resolve(200).unwrap().version_id, 102);
        assert!(decoded.resolve(99).is_err());

        let snapshot = CachePublishedVersionSnapshot {
            rate_card_id: 10,
            version_id: 102,
            version_number: 2,
            revision: 2,
            model_kind: crate::schema::enum_def::ModelKind::Chat,
            currency_code: "USD".to_string(),
            effective_from: 200,
            base: CacheRateCardPriceBand {
                min_total_input_tokens: 0,
                items: vec![CacheRateCardPriceItem {
                    meter: "token.uncached_input".to_string(),
                    amount_picos: 25,
                    pricing_quantity: 1_000,
                    charge_trigger: None,
                }],
            },
            tiers: vec![CacheRateCardPriceBand {
                min_total_input_tokens: 10_000,
                items: vec![CacheRateCardPriceItem {
                    meter: "token.uncached_input".to_string(),
                    amount_picos: 20,
                    pricing_quantity: 1_000,
                    charge_trigger: None,
                }],
            }],
            tou_windows: vec![CacheRateCardTouWindow {
                weekday: 1,
                start_minute: 60,
                end_minute: 120,
                multiplier_ppm: 1_500_000,
            }],
        };
        let encoded = bincode::encode_to_vec(&snapshot, bincode::config::standard()).unwrap();
        let (decoded, consumed) = bincode::decode_from_slice::<CachePublishedVersionSnapshot, _>(
            &encoded,
            bincode::config::standard(),
        )
        .unwrap();
        assert_eq!(decoded, snapshot);
        assert_eq!(consumed, encoded.len());

        let domain = decoded.clone().try_into_domain().unwrap();
        assert_eq!(domain.rate_card_id(), 10);
        assert_eq!(domain.version_id(), 102);
        assert_eq!(CachePublishedVersionSnapshot::from_domain(&domain), decoded);
    }
}

impl From<crate::database::provider::ProviderApiKeySelection> for CacheProviderKey {
    fn from(db: crate::database::provider::ProviderApiKeySelection) -> Self {
        Self {
            id: db.id,
            provider_id: db.provider_id,
            key_prefix: db.key_prefix,
            key_last4: db.key_last4,
            secret_ciphertext: db.secret_ciphertext,
            secret_nonce: db.secret_nonce,
            secret_format_version: db.secret_format_version,
            secret_key_fingerprint: db.secret_key_fingerprint,
        }
    }
}

impl From<crate::database::provider::ProviderAggregate> for CacheProvider {
    fn from(db: crate::database::provider::ProviderAggregate) -> Self {
        Self {
            id: db.id,
            provider_key: db.provider_key.clone(),
            name: db.name.clone(),
            provider_api_key_mode: db.provider_api_key_mode.clone(),
            is_enabled: db.is_enabled,
            upstream_sources: db
                .upstream_sources
                .into_iter()
                .map(CacheUpstreamSource::from)
                .collect(),
        }
    }
}

impl From<ApiKeyAclRule> for CacheApiKeyAclRule {
    fn from(db: ApiKeyAclRule) -> Self {
        Self {
            id: db.id,
            effect: db.effect,
            priority: db.priority,
            scope: db.scope,
            provider_id: db.provider_id,
            model_id: db.model_id,
            is_enabled: db.is_enabled,
            description: db.description,
        }
    }
}

impl From<crate::database::request_patch::RequestPatchRule> for CacheRequestPatchRule {
    fn from(db: crate::database::request_patch::RequestPatchRule) -> Self {
        Self {
            id: db.id,
            variant_id: db.variant_id,
            placement: db.placement,
            target: db.target,
            operation: db.operation,
            value_json: db.value_json,
            description: db.description,
            created_at: db.created_at,
            updated_at: db.updated_at,
        }
    }
}
