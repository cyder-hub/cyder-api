use bincode::{Decode, Encode};
// Cache-specific types optimized for caching layer
// These structures contain only the fields needed for cache operations,
// reducing memory footprint and improving cache performance.

use cyder_database::request_patch::RequestPatchVariantAggregate;
use cyder_domain::enums::{
    Action, BillingMode, ModelKind, ProviderApiKeyMode, ReportedCostProfile, RuleScope,
    UpstreamProfileType,
};
use cyder_domain::logical_model::LogicalPublicNameEntry;
use cyder_domain::request_patch::{CatalogRequestPatchRule, CatalogRequestPatchVariant};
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
    pub version_id: i64,
    pub credential_id: i64,
    pub revision: i64,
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
    pub version_id: i64,
    pub provider_id: i64,
    pub model_name: String,
    pub real_model_name: Option<String>,
    pub model_kind: ModelKind,
    pub billing_mode: BillingMode,
    pub source_selection_mode: String,
    pub source_bindings: Vec<CacheModelSourceBinding>,
    pub rate_card_binding: Option<CacheModelRateCardBinding>,
    pub is_enabled: bool,
    pub is_direct_access_enabled: bool,
}

/// Runtime Logical Model identity. Physical execution facts remain owned by
/// `CacheModel` and are resolved through `target_model_id`.
#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct CacheLogicalModel {
    pub id: i64,
    pub version_id: i64,
    pub name: String,
    pub model_kind: ModelKind,
    pub target_model_id: i64,
    pub is_enabled: bool,
    pub revision: i64,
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

/// Model-only Pricing Adjustment timeline. Overlap is rejected at write time;
/// the cache still validates every selected entry before rating.
#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct CachePricingAdjustmentEntry {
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

impl CachePricingAdjustmentEntry {
    pub fn effective_end(&self) -> i64 {
        self.stopped_at.unwrap_or(self.ends_at)
    }

    pub fn try_into_snapshot(
        self,
        pricing_at: i64,
    ) -> Result<cyder_domain::cost::rating::PricingAdjustmentSnapshot, String> {
        let model_id = self.model_id;
        let adjustment = cyder_domain::cost::rate_card::PricingAdjustmentV1 {
            id: self.id,
            model_id,
            name: self.name,
            description: self.description,
            factor_ppm: self.factor_ppm,
            starts_at: self.starts_at,
            ends_at: self.ends_at,
            stopped_at: self.stopped_at,
            created_at: self.created_at,
        };
        cyder_domain::cost::rating::PricingAdjustmentSnapshot::try_new(
            &adjustment,
            model_id,
            pricing_at,
        )
        .map_err(|error| error.to_string())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct CachePricingAdjustmentTimeline {
    pub model_id: i64,
    pub entries: Vec<CachePricingAdjustmentEntry>,
}

impl CachePricingAdjustmentTimeline {
    pub fn resolve(&self, pricing_at: i64) -> Option<CachePricingAdjustmentEntry> {
        self.entries
            .iter()
            .find(|entry| entry.starts_at <= pricing_at && pricing_at < entry.effective_end())
            .cloned()
    }

    pub fn next_change_after(&self, pricing_at: i64) -> Option<i64> {
        self.entries
            .iter()
            .flat_map(|entry| [entry.starts_at, entry.effective_end()])
            .filter(|boundary| *boundary > pricing_at)
            .min()
    }
}

impl CacheRateCardTimeline {
    pub fn resolve(
        &self,
        pricing_at: i64,
    ) -> Result<
        CachePublishedVersionRef,
        cyder_domain::cost::rate_card::PublishedVersionResolutionError,
    > {
        let entries = self
            .versions
            .iter()
            .map(
                |version| cyder_domain::cost::rate_card::PublishedTimelineEntry {
                    rate_card_id: self.rate_card_id,
                    version_id: version.version_id,
                    effective_from: version.effective_from,
                },
            )
            .collect::<Vec<_>>();
        let selected = cyder_domain::cost::rate_card::resolve_published_version(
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
pub struct CachePublishedVersionSnapshot {
    pub rate_card_id: i64,
    pub version_id: i64,
    pub version_number: i64,
    pub model_kind: ModelKind,
    pub currency_code: String,
    pub effective_from: i64,
    pub pricing_schema_version: u32,
    pub pricing_payload: String,
    pub payload_hash: Vec<u8>,
}

impl CachePublishedVersionSnapshot {
    pub fn from_persisted(
        root: &cyder_domain::cost::rate_card::RateCardRootV1,
        version: &cyder_domain::cost::rate_card::RateCardVersionV1,
    ) -> Self {
        Self {
            rate_card_id: root.id,
            version_id: version.id,
            version_number: version.version_no,
            model_kind: root.model_kind,
            currency_code: root.currency_code.as_str().to_string(),
            effective_from: version.effective_from,
            pricing_schema_version: version.pricing_schema_version,
            pricing_payload: version.pricing_payload.clone(),
            payload_hash: version.payload_hash.as_bytes().to_vec(),
        }
    }

    pub fn try_into_rating_snapshot(
        self,
    ) -> Result<cyder_domain::cost::rating::RateCardVersionSnapshot, String> {
        let digest = cyder_domain::canonical::ContentDigest::try_from_slice(&self.payload_hash)
            .map_err(|error| error.to_string())?;
        if self.pricing_schema_version != cyder_domain::cost::rate_card::PRICING_SCHEMA_VERSION {
            return Err("unsupported cached Pricing schema version".to_string());
        }
        let currency = cyder_domain::cost::rate_card::CurrencyCode::parse(&self.currency_code)
            .map_err(|error| error.to_string())?;
        let pricing = cyder_domain::cost::rate_card::ValidatedPricingPayloadV1::decode(
            self.model_kind,
            &self.pricing_payload,
            digest,
        )
        .map_err(|error| error.to_string())?;
        cyder_domain::cost::rating::RateCardVersionSnapshot::try_new(
            self.rate_card_id,
            self.version_id,
            self.version_number,
            self.model_kind,
            currency,
            self.effective_from,
            pricing,
        )
        .map_err(|error| error.to_string())
    }
}

/// Cached provider with only essential fields
#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode)]
pub struct CacheProvider {
    pub id: i64,
    pub version_id: i64,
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
    pub version_id: i64,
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

impl From<&cyder_domain::provider::SourceAggregate> for CacheUpstreamSource {
    fn from(source: &cyder_domain::provider::SourceAggregate) -> Self {
        Self {
            id: source.root.id,
            version_id: source.current.id,
            profile_type: source.root.profile_type,
            reported_cost_profile: source.current.reported_cost_profile,
            base_url: source.current.base_url.clone(),
            use_proxy: source.current.use_proxy,
            chat_completions_enabled: source.current.chat_completions_enabled,
            chat_completions_path_override: source.current.chat_completions_path_override.clone(),
            embeddings_enabled: source.current.embeddings_enabled,
            embeddings_path_override: source.current.embeddings_path_override.clone(),
            rerank_enabled: source.current.rerank_enabled,
            rerank_path_override: source.current.rerank_path_override.clone(),
            is_enabled: source.current.is_enabled,
            is_default: false,
        }
    }
}

/// Cached aggregate catalog used by `/models` style listing endpoints
#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode)]
pub struct CacheModelsCatalog {
    pub providers: Vec<CacheProvider>,
    pub models: Vec<CacheModel>,
    pub logical_models: Vec<CacheLogicalModel>,
    /// Trusted, deterministic Registry projection sorted by exact public name.
    /// A Catalog snapshot is never published when Registry diagnostics exist.
    pub logical_public_names: Vec<LogicalPublicNameEntry>,
    pub request_patch_variants: Vec<CatalogRequestPatchVariant>,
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
    pub logical_model_id: Option<i64>,
    pub is_enabled: bool,
    pub description: Option<String>,
}

pub(crate) fn catalog_request_patch_variant(
    aggregate: RequestPatchVariantAggregate,
) -> CatalogRequestPatchVariant {
    CatalogRequestPatchVariant {
        id: aggregate.variant.id,
        version_id: aggregate.variant.current_version_id,
        source_id: aggregate.variant.source_id,
        model_id: aggregate.variant.model_id,
        suffix: aggregate.variant.current_suffix,
        enabled: aggregate.variant.is_enabled,
        expose_in_models: aggregate.variant.expose_in_models,
        rules: aggregate
            .rules
            .into_iter()
            .map(|rule| CatalogRequestPatchRule {
                variant_id: aggregate.variant.id,
                version_id: rule.version_id,
                ordinal: rule.ordinal,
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

// Conversion implementations from database types to cache types

impl CacheApiKey {
    pub fn from_versioned(
        aggregate: &cyder_domain::api_key::VersionedApiKeyAggregate,
    ) -> Result<Self, cyder_domain::api_key::VersionedApiKeyError> {
        aggregate.validate()?;
        let credential = aggregate.active_credential()?;
        let api_key_hash = credential
            .api_key_hash
            .clone()
            .ok_or(cyder_domain::api_key::VersionedApiKeyError::InvalidCredential)?;
        Ok(Self {
            id: aggregate.root.id,
            version_id: aggregate.current.id,
            credential_id: credential.id,
            revision: aggregate.root.revision,
            api_key_hash,
            key_prefix: credential.key_prefix.clone(),
            key_last4: credential.key_last4.clone(),
            name: aggregate.current.name.clone(),
            description: aggregate.root.description.clone(),
            default_action: aggregate.current.default_action.clone(),
            is_enabled: aggregate.current.is_enabled,
            expires_at: aggregate.current.expires_at,
            rate_limit_rpm: aggregate.current.rate_limit_rpm,
            max_concurrent_requests: aggregate.current.max_concurrent_requests,
            quota_daily_requests: aggregate.current.quota_daily_requests,
            quota_daily_tokens: aggregate.current.quota_daily_tokens,
            quota_monthly_tokens: aggregate.current.quota_monthly_tokens,
            acl_rules: aggregate
                .acl
                .iter()
                .map(|rule| CacheApiKeyAclRule {
                    id: i64::from(rule.rule_order),
                    effect: rule.effect.clone(),
                    priority: rule.rule_order,
                    scope: rule.target_kind.clone(),
                    provider_id: rule.provider_id,
                    model_id: rule.model_id,
                    logical_model_id: rule.logical_model_id,
                    is_enabled: rule.is_enabled,
                    description: rule.note.clone(),
                })
                .collect(),
        })
    }

    pub fn is_active_at(&self, now_ms: i64) -> bool {
        self.is_enabled && self.expires_at.is_none_or(|expires_at| expires_at > now_ms)
    }

    pub fn from_current_projection(
        row: cyder_domain::api_key::ApiKey,
        acl_rules: Vec<cyder_domain::api_key::ApiKeyAclRule>,
    ) -> Self {
        Self {
            id: row.id,
            version_id: row.current_version_id,
            credential_id: row.credential_id,
            revision: row.revision,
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
            acl_rules: acl_rules
                .into_iter()
                .map(|rule| CacheApiKeyAclRule {
                    id: i64::from(rule.priority),
                    effect: rule.effect,
                    priority: rule.priority,
                    scope: rule.scope,
                    provider_id: rule.provider_id,
                    model_id: rule.model_id,
                    logical_model_id: rule.logical_model_id,
                    is_enabled: rule.is_enabled,
                    description: rule.description,
                })
                .collect(),
        }
    }
}

impl CacheModel {
    pub fn from_versioned(db: &cyder_domain::model::VersionedModelAggregate) -> Self {
        Self {
            id: db.root.id,
            version_id: db.current.id,
            provider_id: db.root.provider_id,
            real_model_name: Some(db.current.upstream_model_name.clone()),
            model_name: db.current.public_name.clone(),
            model_kind: db.root.model_kind,
            billing_mode: db.root.billing_mode,
            source_selection_mode: db.current.source_selection_mode.clone(),
            source_bindings: db
                .bindings
                .iter()
                .map(|binding| CacheModelSourceBinding {
                    source_id: binding.source_id,
                    is_default: binding.is_default,
                })
                .collect(),
            rate_card_binding: db.root.current_rate_card_id.map(|rate_card_id| {
                CacheModelRateCardBinding {
                    rate_card_id,
                    revision: db.root.revision,
                }
            }),
            is_enabled: db.current.is_enabled,
            is_direct_access_enabled: db.current.direct_access_enabled,
        }
    }
}

impl From<&cyder_domain::logical_model::VersionedLogicalModelAggregate> for CacheLogicalModel {
    fn from(detail: &cyder_domain::logical_model::VersionedLogicalModelAggregate) -> Self {
        Self {
            id: detail.root.id,
            version_id: detail.current.id,
            name: detail.current.public_name.clone(),
            model_kind: detail.root.model_kind,
            target_model_id: detail.current.target_model_id,
            is_enabled: detail.current.is_enabled,
            revision: detail.root.revision,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CacheModel, CacheModelRateCardBinding, CacheModelSourceBinding,
        CachePricingAdjustmentEntry, CachePricingAdjustmentTimeline, CachePublishedVersionRef,
        CachePublishedVersionSnapshot, CacheRateCardTimeline,
    };
    use cyder_domain::cost::rate_card::{
        PriceBandV1, PriceItemV1, PriceProfileV1, PricingPayloadV1, ValidatedPricingPayloadV1,
    };
    use cyder_domain::usage::UsageMeter;

    #[test]
    fn pricing_adjustment_timeline_roundtrips_and_resolves_half_open_boundaries() {
        let timeline = CachePricingAdjustmentTimeline {
            model_id: 42,
            entries: vec![
                CachePricingAdjustmentEntry {
                    id: 101,
                    model_id: 42,
                    name: "first".to_string(),
                    description: None,
                    factor_ppm: 900_000,
                    starts_at: 100,
                    ends_at: 200,
                    stopped_at: None,
                    created_at: 1,
                },
                CachePricingAdjustmentEntry {
                    id: 102,
                    model_id: 42,
                    name: "second".to_string(),
                    description: Some("scheduled".to_string()),
                    factor_ppm: 800_000,
                    starts_at: 200,
                    ends_at: 300,
                    stopped_at: None,
                    created_at: 2,
                },
            ],
        };
        let encoded = bincode::encode_to_vec(&timeline, bincode::config::standard()).unwrap();
        let (decoded, consumed) = bincode::decode_from_slice::<CachePricingAdjustmentTimeline, _>(
            &encoded,
            bincode::config::standard(),
        )
        .unwrap();
        assert_eq!(decoded, timeline);
        assert_eq!(consumed, encoded.len());
        assert!(decoded.resolve(99).is_none());
        assert_eq!(decoded.resolve(100).unwrap().id, 101);
        assert_eq!(decoded.resolve(199).unwrap().id, 101);
        assert_eq!(decoded.resolve(200).unwrap().id, 102);
        assert!(decoded.resolve(300).is_none());
        assert_eq!(decoded.next_change_after(150), Some(200));
    }

    #[test]
    fn cache_model_roundtrip_preserves_source_selection_snapshot() {
        let model = CacheModel {
            id: 1,
            version_id: 11,
            provider_id: 2,
            model_name: "model".to_string(),
            real_model_name: Some("real-model".to_string()),
            model_kind: cyder_domain::enums::ModelKind::Chat,
            billing_mode: cyder_domain::enums::BillingMode::Metered,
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
            is_direct_access_enabled: false,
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
            model_kind: cyder_domain::enums::ModelKind::Chat,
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

        let pricing = ValidatedPricingPayloadV1::try_new(
            cyder_domain::enums::ModelKind::Chat,
            PricingPayloadV1 {
                standard: Some(PriceProfileV1 {
                    base: PriceBandV1 {
                        min_total_input_tokens: 0,
                        items: vec![PriceItemV1 {
                            meter: UsageMeter::TokenUncachedInput,
                            amount_picos: 25,
                            pricing_quantity: 1_000,
                            charge_trigger: None,
                        }],
                    },
                    tiers: Vec::new(),
                }),
                scheduled: None,
            },
        )
        .unwrap();
        let snapshot = CachePublishedVersionSnapshot {
            rate_card_id: 10,
            version_id: 102,
            version_number: 2,
            model_kind: cyder_domain::enums::ModelKind::Chat,
            currency_code: "USD".to_string(),
            effective_from: 200,
            pricing_schema_version: cyder_domain::cost::rate_card::PRICING_SCHEMA_VERSION,
            pricing_payload: pricing.canonical().to_string(),
            payload_hash: pricing.digest().as_bytes().to_vec(),
        };
        let encoded = bincode::encode_to_vec(&snapshot, bincode::config::standard()).unwrap();
        let (decoded, consumed) = bincode::decode_from_slice::<CachePublishedVersionSnapshot, _>(
            &encoded,
            bincode::config::standard(),
        )
        .unwrap();
        assert_eq!(decoded, snapshot);
        assert_eq!(consumed, encoded.len());

        let domain = decoded.clone().try_into_rating_snapshot().unwrap();
        assert_eq!(domain.rate_card_id(), 10);
        assert_eq!(domain.version_id(), 102);
        assert_eq!(domain.pricing(), pricing.payload());
    }
}

impl From<cyder_database::provider::ProviderApiKeySelection> for CacheProviderKey {
    fn from(db: cyder_database::provider::ProviderApiKeySelection) -> Self {
        let (secret_ciphertext, secret_nonce, secret_format_version, secret_key_fingerprint) =
            db.secret.into_parts();
        Self {
            id: db.id,
            provider_id: db.provider_id,
            key_prefix: db.key_prefix,
            key_last4: db.key_last4,
            secret_ciphertext,
            secret_nonce,
            secret_format_version,
            secret_key_fingerprint,
        }
    }
}

impl From<&cyder_domain::provider::ProviderCatalogAggregate> for CacheProvider {
    fn from(db: &cyder_domain::provider::ProviderCatalogAggregate) -> Self {
        Self {
            id: db.root.id,
            version_id: db.current.id,
            provider_key: db.root.provider_key.clone(),
            name: db.current.name.clone(),
            provider_api_key_mode: db.current.credential_selection_mode.clone(),
            is_enabled: db.current.is_enabled,
            upstream_sources: db
                .sources
                .iter()
                .map(CacheUpstreamSource::from)
                .map(|mut source| {
                    source.is_default = db.current.default_source_id == Some(source.id);
                    source
                })
                .collect(),
        }
    }
}
