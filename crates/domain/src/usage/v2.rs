//! Version 2 usage facts for multi-component and image-producing requests.
//!
//! This module intentionally does not adapt the fixed V1 meter arrays. Wire
//! adapters build these facts from explicit producer observations, and later
//! persistence/evidence layers consume the frozen graph.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    canonical::{CanonicalJsonCodec, CanonicalJsonError, MAX_CANONICAL_JSON_DEPTH},
    model::BillingScene,
};

pub const REQUEST_USAGE_SCHEMA_VERSION: u16 = 2;
pub const MAX_USAGE_COMPONENTS: usize = 8;
pub const MAX_QUANTITIES_PER_COMPONENT: usize = 32;
pub const MAX_IMAGE_RESULTS_PER_COMPONENT: usize = 32;
pub const MAX_USAGE_ISSUES: usize = 64;
pub const MAX_USAGE_ID_BYTES: usize = 128;
pub const MAX_USAGE_NAME_BYTES: usize = 256;
pub const MAX_IMAGE_SPEC_LABEL_BYTES: usize = 64;
pub const MAX_REQUEST_USAGE_FACT_BYTES: usize = 512 * 1024;

const MAX_QUANTITY_CANONICAL_BYTES: usize = 512;
const MAX_IMAGE_RESULT_CANONICAL_BYTES: usize = 1_024;
const MAX_COMPONENT_FIXED_CANONICAL_BYTES: usize = 2_048;
const MAX_ISSUE_CANONICAL_BYTES: usize = 512;
pub const MAX_REQUEST_USAGE_FACT_WORST_CASE_BYTES: usize = 4_096
    + MAX_USAGE_COMPONENTS
        * (MAX_COMPONENT_FIXED_CANONICAL_BYTES
            + MAX_QUANTITIES_PER_COMPONENT * MAX_QUANTITY_CANONICAL_BYTES
            + MAX_IMAGE_RESULTS_PER_COMPONENT * MAX_IMAGE_RESULT_CANONICAL_BYTES)
    + MAX_USAGE_ISSUES * MAX_ISSUE_CANONICAL_BYTES;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsageComponentRole {
    Primary,
    HostedImageTool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsageMeasure {
    Token,
    Image,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsageDirection {
    Input,
    Output,
    Total,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsageModality {
    Text,
    Image,
    All,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsageCache {
    NotApplicable,
    Uncached,
    Read,
    Write,
    Aggregate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsagePurpose {
    Standard,
    Reasoning,
    ReferenceImage,
    MaskImage,
    FinalImage,
    ProviderTotal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsageObservationScope {
    Component,
    Invocation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsageQuantityKey {
    pub measure: UsageMeasure,
    pub direction: UsageDirection,
    pub modality: UsageModality,
    pub cache: UsageCache,
    pub purpose: UsagePurpose,
    pub scope: UsageObservationScope,
}

impl UsageQuantityKey {
    pub fn validate(self) -> Result<(), UsageV2Error> {
        match self.measure {
            UsageMeasure::Image => {
                if self.modality != UsageModality::Image
                    || self.cache != UsageCache::NotApplicable
                    || self.direction == UsageDirection::Total
                    || matches!(
                        self.purpose,
                        UsagePurpose::Reasoning | UsagePurpose::ProviderTotal
                    )
                    || (self.purpose == UsagePurpose::ReferenceImage
                        && self.direction != UsageDirection::Input)
                    || (self.purpose == UsagePurpose::MaskImage
                        && self.direction != UsageDirection::Input)
                    || (self.purpose == UsagePurpose::FinalImage
                        && self.direction != UsageDirection::Output)
                {
                    return Err(UsageV2Error::InvalidQuantityKey);
                }
            }
            UsageMeasure::Token => {
                if matches!(
                    self.purpose,
                    UsagePurpose::ReferenceImage
                        | UsagePurpose::MaskImage
                        | UsagePurpose::FinalImage
                ) || (self.purpose == UsagePurpose::Reasoning
                    && self.direction != UsageDirection::Output)
                    || (self.direction != UsageDirection::Input
                        && !matches!(
                            self.cache,
                            UsageCache::NotApplicable | UsageCache::Aggregate
                        ))
                    || (self.direction == UsageDirection::Total
                        && self.purpose != UsagePurpose::ProviderTotal)
                {
                    return Err(UsageV2Error::InvalidQuantityKey);
                }
            }
        }
        Ok(())
    }

    fn validate_accounting_role(
        self,
        accounting_role: UsageAccountingRole,
    ) -> Result<(), UsageV2Error> {
        if (self.purpose == UsagePurpose::ProviderTotal)
            != (accounting_role == UsageAccountingRole::ReconciliationTotal)
        {
            return Err(UsageV2Error::InvalidAccountingRole);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsageQuantitySource {
    ProviderReported,
    GatewayObserved,
    ContractGuaranteed,
    CalculatedResidual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsageUnknownReason {
    NotObserved,
    MissingPartitionMember,
    ConflictingObservation,
    ArithmeticOverflow,
    SnapshotRegression,
    TerminalNotObserved,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsageQuantityValue {
    Known {
        quantity: u64,
        source: UsageQuantitySource,
    },
    Unknown {
        reason: UsageUnknownReason,
    },
    NotApplicable,
}

impl UsageQuantityValue {
    pub const fn quantity(self) -> Option<u64> {
        match self {
            Self::Known { quantity, .. } => Some(quantity),
            Self::Unknown { .. } | Self::NotApplicable => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsageAccountingRole {
    Chargeable,
    ReconciliationTotal,
    Detail,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct UsageQuantity {
    pub key: UsageQuantityKey,
    pub value: UsageQuantityValue,
    pub accounting_role: UsageAccountingRole,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsageObservationSemantics {
    Absolute,
    Delta,
    TerminalAbsolute,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsageProducerProfileV2 {
    OpenAiConversation,
    /// An OpenAI-wire chat contract that also declares the platform's native
    /// image output (`message.images`/`delta.images`). The text-only OpenAI
    /// conversation profile stays unchanged so no other channel starts
    /// recording an image fact it never declared.
    OpenAiConversationImages,
    ResponsesConversation,
    AnthropicConversation,
    GeminiConversation,
    OpenAiImages,
    OpenAiCompatibleImages,
    GeminiImagesBridge,
    HostedImageTool,
    Embedding,
    Rerank,
    CountTokens,
}

impl UsageProducerProfileV2 {
    pub(crate) fn supports_scene(self, scene: BillingScene) -> bool {
        match self {
            Self::OpenAiConversation
            | Self::OpenAiConversationImages
            | Self::ResponsesConversation
            | Self::AnthropicConversation
            | Self::GeminiConversation => scene == BillingScene::Conversation,
            Self::OpenAiImages | Self::OpenAiCompatibleImages | Self::GeminiImagesBridge => {
                matches!(
                    scene,
                    BillingScene::ImageGeneration | BillingScene::ImageEdit
                )
            }
            Self::HostedImageTool => scene == BillingScene::HostedImageTool,
            Self::Embedding => scene == BillingScene::Embedding,
            Self::Rerank => scene == BillingScene::Rerank,
            Self::CountTokens => scene == BillingScene::CountTokens,
        }
    }

    pub fn supports_quantity(self, key: UsageQuantityKey) -> bool {
        match self {
            Self::OpenAiImages => {
                key.measure == UsageMeasure::Image || key.measure == UsageMeasure::Token
            }
            Self::OpenAiCompatibleImages | Self::GeminiImagesBridge => {
                key.measure == UsageMeasure::Image
                    || (key.measure == UsageMeasure::Token
                        && key.purpose != UsagePurpose::Reasoning)
            }
            Self::HostedImageTool => true,
            Self::Embedding | Self::Rerank | Self::CountTokens => {
                key.measure == UsageMeasure::Token
                    && key.modality != UsageModality::Image
                    && !matches!(key.purpose, UsagePurpose::Reasoning)
            }
            Self::AnthropicConversation => {
                key.measure == UsageMeasure::Token
                    && key.modality != UsageModality::Image
                    && key.purpose != UsagePurpose::ReferenceImage
                    && key.purpose != UsagePurpose::FinalImage
            }
            Self::OpenAiConversation | Self::ResponsesConversation => {
                key.measure == UsageMeasure::Token
                    || (key.measure == UsageMeasure::Image
                        && key.direction == UsageDirection::Input)
            }
            // The native-image chat profile records the delivered images as
            // real per-image output of the primary component, exactly like the
            // Gemini conversation producer, and never moves them onto a second
            // billing component.
            Self::OpenAiConversationImages => {
                key.measure == UsageMeasure::Token
                    || (key.measure == UsageMeasure::Image
                        && (key.direction == UsageDirection::Input
                            || key.purpose == UsagePurpose::FinalImage))
            }
            Self::GeminiConversation => {
                key.measure == UsageMeasure::Token
                    || (key.measure == UsageMeasure::Image
                        && (key.direction == UsageDirection::Input
                            || key.purpose == UsagePurpose::FinalImage))
            }
        }
    }

    fn required_quantities(self) -> &'static [(UsageQuantityKey, UsageAccountingRole)] {
        match self {
            Self::OpenAiImages | Self::OpenAiCompatibleImages | Self::GeminiImagesBridge => {
                &[(IMAGE_OUTPUT_FINAL, UsageAccountingRole::Chargeable)]
            }
            Self::HostedImageTool => &[(IMAGE_OUTPUT_FINAL, UsageAccountingRole::Chargeable)],
            Self::Embedding | Self::Rerank | Self::CountTokens => {
                &[(TOKEN_INPUT_STANDARD, UsageAccountingRole::Chargeable)]
            }
            Self::OpenAiConversation
            | Self::OpenAiConversationImages
            | Self::ResponsesConversation
            | Self::AnthropicConversation
            | Self::GeminiConversation => &[
                (TOKEN_INPUT_STANDARD, UsageAccountingRole::Chargeable),
                (TOKEN_OUTPUT_STANDARD, UsageAccountingRole::Chargeable),
            ],
        }
    }
}

pub const TOKEN_INPUT_STANDARD: UsageQuantityKey = UsageQuantityKey {
    measure: UsageMeasure::Token,
    direction: UsageDirection::Input,
    modality: UsageModality::Text,
    cache: UsageCache::Uncached,
    purpose: UsagePurpose::Standard,
    scope: UsageObservationScope::Component,
};

/// Canonical tier basis for the complete standard text-input quantity.
///
/// Usage evidence keeps the cache partitions separate so each partition can
/// be priced independently. Rating resolves this aggregate key by summing the
/// applicable uncached, cache-read, and cache-write partitions.
pub const TOKEN_INPUT_TOTAL: UsageQuantityKey = UsageQuantityKey {
    measure: UsageMeasure::Token,
    direction: UsageDirection::Input,
    modality: UsageModality::Text,
    cache: UsageCache::Aggregate,
    purpose: UsagePurpose::Standard,
    scope: UsageObservationScope::Component,
};

pub const TOKEN_OUTPUT_STANDARD: UsageQuantityKey = UsageQuantityKey {
    measure: UsageMeasure::Token,
    direction: UsageDirection::Output,
    modality: UsageModality::Text,
    cache: UsageCache::NotApplicable,
    purpose: UsagePurpose::Standard,
    scope: UsageObservationScope::Component,
};

pub const IMAGE_OUTPUT_FINAL: UsageQuantityKey = UsageQuantityKey {
    measure: UsageMeasure::Image,
    direction: UsageDirection::Output,
    modality: UsageModality::Image,
    cache: UsageCache::NotApplicable,
    purpose: UsagePurpose::FinalImage,
    scope: UsageObservationScope::Component,
};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct UsageText(String);

impl UsageText {
    pub fn new(value: impl Into<String>, max_bytes: usize) -> Result<Self, UsageV2Error> {
        let value = value.into();
        if value.is_empty() || value.len() > max_bytes {
            return Err(UsageV2Error::InvalidText);
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UsageComponentIdentity {
    pub component_id: u16,
    pub role: UsageComponentRole,
    pub scene: BillingScene,
    pub provider_id: i64,
    pub model_id: i64,
    pub model_version_id: i64,
    pub public_name: UsageText,
    pub upstream_model_name: UsageText,
}

impl UsageComponentIdentity {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        component_id: u16,
        role: UsageComponentRole,
        scene: BillingScene,
        provider_id: i64,
        model_id: i64,
        model_version_id: i64,
        public_name: impl Into<String>,
        upstream_model_name: impl Into<String>,
    ) -> Result<Self, UsageV2Error> {
        if component_id == 0 || provider_id <= 0 || model_id <= 0 || model_version_id <= 0 {
            return Err(UsageV2Error::InvalidIdentity);
        }
        if (role == UsageComponentRole::HostedImageTool) != (scene == BillingScene::HostedImageTool)
        {
            return Err(UsageV2Error::InvalidComponentScene);
        }
        Ok(Self {
            component_id,
            role,
            scene,
            provider_id,
            model_id,
            model_version_id,
            public_name: UsageText::new(public_name, MAX_USAGE_NAME_BYTES)?,
            upstream_model_name: UsageText::new(upstream_model_name, MAX_USAGE_NAME_BYTES)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ImageResultClass {
    Preview,
    Final,
    Thought,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ImageResultSource {
    ProviderResponse,
    StreamEvent,
    GatewayDecoded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ImageSpecSource {
    ProviderReported,
    DecodedHeader,
    ContractGuaranteed,
    RequestDeclared,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ImageSpecValue<T> {
    pub value: T,
    pub source: ImageSpecSource,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NamespacedImageSpecValue {
    pub namespace: UsageText,
    pub value: UsageText,
    pub source: ImageSpecSource,
}

impl NamespacedImageSpecValue {
    pub fn new(
        namespace: impl Into<String>,
        value: impl Into<String>,
        source: ImageSpecSource,
    ) -> Result<Self, UsageV2Error> {
        Ok(Self {
            namespace: UsageText::new(namespace, MAX_IMAGE_SPEC_LABEL_BYTES)?,
            value: UsageText::new(value, MAX_IMAGE_SPEC_LABEL_BYTES)?,
            source,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ImageSpec {
    pub width: Option<ImageSpecValue<u32>>,
    pub height: Option<ImageSpecValue<u32>>,
    pub resolution_tier: Option<NamespacedImageSpecValue>,
    pub quality: Option<NamespacedImageSpecValue>,
}

impl ImageSpec {
    pub fn validate(&self) -> Result<(), UsageV2Error> {
        if self.width.as_ref().is_some_and(|value| value.value == 0)
            || self.height.as_ref().is_some_and(|value| value.value == 0)
            || self.width.is_some() != self.height.is_some()
        {
            return Err(UsageV2Error::InvalidImageSpec);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct ImageResultIdentity {
    pub namespace: UsageText,
    pub native_id: UsageText,
}

impl ImageResultIdentity {
    pub fn new(
        namespace: impl Into<String>,
        native_id: impl Into<String>,
    ) -> Result<Self, UsageV2Error> {
        Ok(Self {
            namespace: UsageText::new(namespace, MAX_USAGE_ID_BYTES)?,
            native_id: UsageText::new(native_id, MAX_USAGE_ID_BYTES)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ImageResultFact {
    pub component_id: u16,
    pub identity: ImageResultIdentity,
    pub class: ImageResultClass,
    pub source: ImageResultSource,
    pub spec: Option<ImageSpec>,
    pub upstream_produced: bool,
    pub downstream_materialized: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsageFactFinality {
    Final,
    NonFinal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsageFactApplicability {
    Applicable,
    NotApplicable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsageFactCompleteness {
    Complete,
    Partial,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsageV2IssueReason {
    SnapshotRegression,
    ArithmeticOverflow,
    ConflictingObservation,
    MissingPartitionMember,
    NegativeResidual,
    ImageResultConflict,
    CollectionLimitExceeded,
    TerminalNotObserved,
}

impl UsageV2IssueReason {
    pub const ALL: [Self; 8] = [
        Self::SnapshotRegression,
        Self::ArithmeticOverflow,
        Self::ConflictingObservation,
        Self::MissingPartitionMember,
        Self::NegativeResidual,
        Self::ImageResultConflict,
        Self::CollectionLimitExceeded,
        Self::TerminalNotObserved,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SnapshotRegression => "SNAPSHOT_REGRESSION",
            Self::ArithmeticOverflow => "ARITHMETIC_OVERFLOW",
            Self::ConflictingObservation => "CONFLICTING_OBSERVATION",
            Self::MissingPartitionMember => "MISSING_PARTITION_MEMBER",
            Self::NegativeResidual => "NEGATIVE_RESIDUAL",
            Self::ImageResultConflict => "IMAGE_RESULT_CONFLICT",
            Self::CollectionLimitExceeded => "COLLECTION_LIMIT_EXCEEDED",
            Self::TerminalNotObserved => "TERMINAL_NOT_OBSERVED",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UsageV2Issue {
    pub component_id: u16,
    pub reason: UsageV2IssueReason,
    pub quantity_key: Option<UsageQuantityKey>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UsageComponent {
    identity: UsageComponentIdentity,
    producer_profile: UsageProducerProfileV2,
    finality: UsageFactFinality,
    quantities: Vec<UsageQuantity>,
    image_results: Vec<ImageResultFact>,
}

impl UsageComponent {
    pub fn identity(&self) -> &UsageComponentIdentity {
        &self.identity
    }

    pub const fn producer_profile(&self) -> UsageProducerProfileV2 {
        self.producer_profile
    }

    pub const fn finality(&self) -> UsageFactFinality {
        self.finality
    }

    pub fn quantities(&self) -> &[UsageQuantity] {
        &self.quantities
    }

    pub fn image_results(&self) -> &[ImageResultFact] {
        &self.image_results
    }

    pub fn chargeable_known_total(&self) -> Result<u64, UsageV2Error> {
        self.quantities
            .iter()
            .filter(|quantity| quantity.accounting_role == UsageAccountingRole::Chargeable)
            .filter_map(|quantity| quantity.value.quantity())
            .try_fold(0_u64, |total, quantity| {
                total
                    .checked_add(quantity)
                    .ok_or(UsageV2Error::ArithmeticOverflow)
            })
    }

    pub fn final_image_count(&self) -> usize {
        self.image_results
            .iter()
            .filter(|result| result.class == ImageResultClass::Final && result.upstream_produced)
            .count()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestUsageFact {
    schema_version: u16,
    applicability: UsageFactApplicability,
    request_count: u8,
    completeness: UsageFactCompleteness,
    finality: UsageFactFinality,
    components: Vec<UsageComponent>,
    issues: Vec<UsageV2Issue>,
}

impl RequestUsageFact {
    pub fn not_applicable() -> Self {
        Self {
            schema_version: REQUEST_USAGE_SCHEMA_VERSION,
            applicability: UsageFactApplicability::NotApplicable,
            request_count: 1,
            completeness: UsageFactCompleteness::Complete,
            finality: UsageFactFinality::Final,
            components: Vec::new(),
            issues: Vec::new(),
        }
    }

    pub const fn schema_version(&self) -> u16 {
        self.schema_version
    }

    pub const fn request_count(&self) -> u8 {
        self.request_count
    }

    pub const fn applicability(&self) -> UsageFactApplicability {
        self.applicability
    }

    pub const fn completeness(&self) -> UsageFactCompleteness {
        self.completeness
    }

    pub const fn finality(&self) -> UsageFactFinality {
        self.finality
    }

    pub fn components(&self) -> &[UsageComponent] {
        &self.components
    }

    pub fn issues(&self) -> &[UsageV2Issue] {
        &self.issues
    }

    pub fn canonical_json(&self) -> Result<Vec<u8>, UsageV2Error> {
        CanonicalJsonCodec::try_new(MAX_REQUEST_USAGE_FACT_BYTES, MAX_CANONICAL_JSON_DEPTH)
            .map_err(|_| UsageV2Error::Encoding)?
            .encode(self)
            .map(|bytes| bytes.into_vec())
            .map_err(|error| match error {
                CanonicalJsonError::OutputTooLarge => UsageV2Error::PayloadTooLarge,
                _ => UsageV2Error::Encoding,
            })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ImageResultDraft {
    class: ImageResultClass,
    source: ImageResultSource,
    spec: Option<ImageSpec>,
    upstream_produced: bool,
    downstream_materialized: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsageComponentObservation {
    identity: UsageComponentIdentity,
    producer_profile: UsageProducerProfileV2,
    quantities: BTreeMap<UsageQuantityKey, UsageQuantity>,
    image_results: BTreeMap<ImageResultIdentity, ImageResultDraft>,
    issues: Vec<UsageV2Issue>,
    terminal_observed: bool,
    // Transient decoder evidence only; it is not a V2/V22 persisted field.
    execution_observed: bool,
}

impl UsageComponentObservation {
    /// Wire Token meters report all-modality totals. Keep that meaning in the
    /// V22 projection instead of labeling the total as a text-only partition.
    /// Native producers continue to use `new` and report their actual splits.
    pub fn new_all_modality_token_totals(
        identity: UsageComponentIdentity,
        producer_profile: UsageProducerProfileV2,
    ) -> Result<Self, UsageV2Error> {
        let mut observation = Self::new(identity, producer_profile)?;
        observation.quantities = observation
            .quantities
            .into_values()
            .map(|mut q| {
                if q.key.measure == UsageMeasure::Token {
                    q.key.modality = UsageModality::All;
                }
                (q.key, q)
            })
            .collect();
        Ok(observation)
    }

    pub fn new(
        identity: UsageComponentIdentity,
        producer_profile: UsageProducerProfileV2,
    ) -> Result<Self, UsageV2Error> {
        if !producer_profile.supports_scene(identity.scene) {
            return Err(UsageV2Error::InvalidProducerScene);
        }
        let quantities = producer_profile
            .required_quantities()
            .iter()
            .map(|(key, accounting_role)| {
                (
                    *key,
                    UsageQuantity {
                        key: *key,
                        value: UsageQuantityValue::Unknown {
                            reason: UsageUnknownReason::NotObserved,
                        },
                        accounting_role: *accounting_role,
                    },
                )
            })
            .collect();
        Ok(Self {
            identity,
            producer_profile,
            quantities,
            image_results: BTreeMap::new(),
            issues: Vec::new(),
            terminal_observed: false,
            execution_observed: false,
        })
    }

    pub fn identity(&self) -> &UsageComponentIdentity {
        &self.identity
    }

    pub fn issues(&self) -> &[UsageV2Issue] {
        &self.issues
    }

    pub fn observe_terminal(&mut self) {
        self.terminal_observed = true;
    }

    pub fn observe_execution(&mut self) {
        self.execution_observed = true;
    }

    pub const fn execution_observed(&self) -> bool {
        self.execution_observed
    }

    /// Merges a native decoder overlay for the same component without
    /// discarding richer wire-owned quantities. Native image reducers use this
    /// to add lifecycle facts to the conversation producer selected by the
    /// wire contract.
    pub fn merge_native_image_overlay(&mut self, overlay: Self) -> Result<(), UsageV2Error> {
        if self.identity != overlay.identity {
            return Err(UsageV2Error::InvalidIdentity);
        }
        if self.producer_profile != overlay.producer_profile {
            return Err(UsageV2Error::InvalidProducerScene);
        }
        self.quantities.remove(&IMAGE_OUTPUT_FINAL);
        self.image_results.clear();
        for (key, incoming) in overlay.quantities {
            if key.measure == UsageMeasure::Token {
                continue;
            }
            let existing = self.quantities.get(&key).copied();
            if existing.is_some_and(|value| value.accounting_role != incoming.accounting_role) {
                self.mark_unknown(
                    key,
                    existing.expect("checked existing quantity").accounting_role,
                    UsageUnknownReason::ConflictingObservation,
                )?;
                self.push_issue(UsageV2IssueReason::ConflictingObservation, Some(key))?;
                continue;
            }
            match (existing.map(|value| value.value), incoming.value) {
                (
                    Some(UsageQuantityValue::Known {
                        quantity: existing, ..
                    }),
                    UsageQuantityValue::Known {
                        quantity: incoming_quantity,
                        ..
                    },
                ) if existing != incoming_quantity => {
                    self.mark_unknown(
                        key,
                        incoming.accounting_role,
                        UsageUnknownReason::ConflictingObservation,
                    )?;
                    self.push_issue(UsageV2IssueReason::ConflictingObservation, Some(key))?;
                }
                (Some(UsageQuantityValue::Known { .. }), _)
                | (_, UsageQuantityValue::Unknown { .. }) => {}
                _ => {
                    self.quantities.insert(key, incoming);
                }
            }
        }
        for (identity, image) in overlay.image_results {
            self.observe_image_result(
                identity,
                image.class,
                image.source,
                image.spec,
                image.upstream_produced,
                image.downstream_materialized,
            )?;
        }
        for issue in overlay.issues {
            self.push_issue(issue.reason, issue.quantity_key)?;
        }
        self.terminal_observed |= overlay.terminal_observed;
        Ok(())
    }

    pub fn observe_quantity(
        &mut self,
        key: UsageQuantityKey,
        quantity: u64,
        source: UsageQuantitySource,
        accounting_role: UsageAccountingRole,
        semantics: UsageObservationSemantics,
    ) -> Result<(), UsageV2Error> {
        key.validate()?;
        key.validate_accounting_role(accounting_role)?;
        if !self.producer_profile.supports_quantity(key) {
            return Err(UsageV2Error::UnsupportedQuantity);
        }
        if quantity > i64::MAX as u64 {
            return Err(UsageV2Error::QuantityOutOfRange);
        }
        if !self.quantities.contains_key(&key)
            && self.quantities.len() == MAX_QUANTITIES_PER_COMPONENT
        {
            self.push_issue(UsageV2IssueReason::CollectionLimitExceeded, Some(key))?;
            return Err(UsageV2Error::QuantityLimitExceeded);
        }
        let terminal = semantics == UsageObservationSemantics::TerminalAbsolute;
        let existing = self.quantities.get(&key).copied();
        let next_quantity = match (existing.map(|entry| entry.value), semantics) {
            (Some(UsageQuantityValue::NotApplicable), _) => {
                return Err(UsageV2Error::ConflictingObservation);
            }
            (
                Some(UsageQuantityValue::Known {
                    quantity: current, ..
                }),
                UsageObservationSemantics::Delta,
            ) => match current.checked_add(quantity) {
                Some(value) if value <= i64::MAX as u64 => value,
                None => {
                    self.mark_unknown(
                        key,
                        accounting_role,
                        UsageUnknownReason::ArithmeticOverflow,
                    )?;
                    self.push_issue(UsageV2IssueReason::ArithmeticOverflow, Some(key))?;
                    return Err(UsageV2Error::ArithmeticOverflow);
                }
                Some(_) => {
                    self.mark_unknown(
                        key,
                        accounting_role,
                        UsageUnknownReason::ArithmeticOverflow,
                    )?;
                    self.push_issue(UsageV2IssueReason::ArithmeticOverflow, Some(key))?;
                    return Err(UsageV2Error::ArithmeticOverflow);
                }
            },
            (
                Some(UsageQuantityValue::Known {
                    quantity: current, ..
                }),
                _,
            ) if quantity < current => {
                self.push_issue(UsageV2IssueReason::SnapshotRegression, Some(key))?;
                return Err(UsageV2Error::SnapshotRegression);
            }
            (_, _) => quantity,
        };
        if existing.is_some_and(|entry| entry.accounting_role != accounting_role) {
            self.push_issue(UsageV2IssueReason::ConflictingObservation, Some(key))?;
            return Err(UsageV2Error::ConflictingObservation);
        }
        self.quantities.insert(
            key,
            UsageQuantity {
                key,
                value: UsageQuantityValue::Known {
                    quantity: next_quantity,
                    source,
                },
                accounting_role,
            },
        );
        self.terminal_observed |= terminal;
        Ok(())
    }

    pub fn mark_not_applicable(
        &mut self,
        key: UsageQuantityKey,
        accounting_role: UsageAccountingRole,
    ) -> Result<(), UsageV2Error> {
        key.validate()?;
        key.validate_accounting_role(accounting_role)?;
        if !self.producer_profile.supports_quantity(key) {
            return Err(UsageV2Error::UnsupportedQuantity);
        }
        if self
            .producer_profile
            .required_quantities()
            .iter()
            .any(|(required, _)| *required == key)
        {
            return Err(UsageV2Error::RequiredQuantityIsApplicable);
        }
        if self.quantities.contains_key(&key) {
            return Err(UsageV2Error::ConflictingObservation);
        }
        if self.quantities.len() == MAX_QUANTITIES_PER_COMPONENT {
            self.push_issue(UsageV2IssueReason::CollectionLimitExceeded, Some(key))?;
            return Err(UsageV2Error::QuantityLimitExceeded);
        }
        self.quantities.insert(
            key,
            UsageQuantity {
                key,
                value: UsageQuantityValue::NotApplicable,
                accounting_role,
            },
        );
        Ok(())
    }

    pub fn mark_unknown(
        &mut self,
        key: UsageQuantityKey,
        accounting_role: UsageAccountingRole,
        reason: UsageUnknownReason,
    ) -> Result<(), UsageV2Error> {
        key.validate()?;
        key.validate_accounting_role(accounting_role)?;
        if !self.producer_profile.supports_quantity(key) {
            return Err(UsageV2Error::UnsupportedQuantity);
        }
        if !self.quantities.contains_key(&key)
            && self.quantities.len() == MAX_QUANTITIES_PER_COMPONENT
        {
            self.push_issue(UsageV2IssueReason::CollectionLimitExceeded, Some(key))?;
            return Err(UsageV2Error::QuantityLimitExceeded);
        }
        if self
            .quantities
            .get(&key)
            .is_some_and(|existing| existing.accounting_role != accounting_role)
        {
            self.push_issue(UsageV2IssueReason::ConflictingObservation, Some(key))?;
            return Err(UsageV2Error::ConflictingObservation);
        }
        self.quantities.insert(
            key,
            UsageQuantity {
                key,
                value: UsageQuantityValue::Unknown { reason },
                accounting_role,
            },
        );
        Ok(())
    }

    pub fn derive_residual(
        &mut self,
        total_key: UsageQuantityKey,
        member_keys: &[UsageQuantityKey],
        residual_key: UsageQuantityKey,
        accounting_role: UsageAccountingRole,
    ) -> Result<(), UsageV2Error> {
        total_key.validate()?;
        residual_key.validate()?;
        let members = member_keys.iter().copied().collect::<BTreeSet<_>>();
        if members.is_empty()
            || members.len() != member_keys.len()
            || members.contains(&total_key)
            || members.contains(&residual_key)
            || total_key.measure != residual_key.measure
            || member_keys
                .iter()
                .any(|key| key.measure != total_key.measure || key.direction != total_key.direction)
        {
            return Err(UsageV2Error::InvalidPartition);
        }
        let total = self
            .quantities
            .get(&total_key)
            .and_then(|value| value.value.quantity());
        let members = member_keys
            .iter()
            .map(|key| {
                self.quantities
                    .get(key)
                    .and_then(|value| value.value.quantity())
            })
            .collect::<Option<Vec<_>>>();
        let (Some(total), Some(members)) = (total, members) else {
            self.mark_unknown(
                residual_key,
                accounting_role,
                UsageUnknownReason::MissingPartitionMember,
            )?;
            self.push_issue(
                UsageV2IssueReason::MissingPartitionMember,
                Some(residual_key),
            )?;
            return Ok(());
        };
        let member_total = members.into_iter().try_fold(0_u64, |sum, value| {
            sum.checked_add(value)
                .ok_or(UsageV2Error::ArithmeticOverflow)
        });
        let member_total = match member_total {
            Ok(value) => value,
            Err(error) => {
                self.mark_unknown(
                    residual_key,
                    accounting_role,
                    UsageUnknownReason::ArithmeticOverflow,
                )?;
                self.push_issue(UsageV2IssueReason::ArithmeticOverflow, Some(residual_key))?;
                return Err(error);
            }
        };
        let Some(residual) = total.checked_sub(member_total) else {
            self.mark_unknown(
                residual_key,
                accounting_role,
                UsageUnknownReason::ConflictingObservation,
            )?;
            self.push_issue(UsageV2IssueReason::NegativeResidual, Some(residual_key))?;
            return Err(UsageV2Error::NegativeResidual);
        };
        self.observe_quantity(
            residual_key,
            residual,
            UsageQuantitySource::CalculatedResidual,
            accounting_role,
            UsageObservationSemantics::Absolute,
        )
    }

    pub fn observe_image_result(
        &mut self,
        identity: ImageResultIdentity,
        class: ImageResultClass,
        source: ImageResultSource,
        spec: Option<ImageSpec>,
        upstream_produced: bool,
        downstream_materialized: bool,
    ) -> Result<(), UsageV2Error> {
        if let Some(spec) = &spec {
            spec.validate()?;
        }
        if downstream_materialized && !upstream_produced {
            return Err(UsageV2Error::InvalidImageLifecycle);
        }
        if let Some(existing) = self.image_results.get_mut(&identity) {
            let class = match (existing.class, class) {
                (ImageResultClass::Preview, ImageResultClass::Final) => ImageResultClass::Final,
                (left, right) if left == right => left,
                _ => {
                    self.push_issue(UsageV2IssueReason::ImageResultConflict, None)?;
                    return Err(UsageV2Error::ImageResultConflict);
                }
            };
            if existing.spec.is_some() && spec.is_some() && existing.spec != spec {
                self.push_issue(UsageV2IssueReason::ImageResultConflict, None)?;
                return Err(UsageV2Error::ImageResultConflict);
            }
            if existing.source != source {
                self.push_issue(UsageV2IssueReason::ImageResultConflict, None)?;
                return Err(UsageV2Error::ImageResultConflict);
            }
            existing.class = class;
            if existing.spec.is_none() {
                existing.spec = spec;
            }
            existing.upstream_produced |= upstream_produced;
            existing.downstream_materialized |= downstream_materialized;
            return Ok(());
        }
        if self.image_results.len() == MAX_IMAGE_RESULTS_PER_COMPONENT {
            self.push_issue(UsageV2IssueReason::CollectionLimitExceeded, None)?;
            return Err(UsageV2Error::ImageResultLimitExceeded);
        }
        self.image_results.insert(
            identity,
            ImageResultDraft {
                class,
                source,
                spec,
                upstream_produced,
                downstream_materialized,
            },
        );
        Ok(())
    }

    /// Marks provider-produced final images as delivered after the downstream
    /// response owner has successfully formed the response. Native reducers
    /// cannot know this lifecycle state while decoding the upstream payload.
    pub fn mark_final_images_downstream_materialized(&mut self) {
        for result in self.image_results.values_mut() {
            if result.class == ImageResultClass::Final && result.upstream_produced {
                result.downstream_materialized = true;
            }
        }
    }

    fn push_issue(
        &mut self,
        reason: UsageV2IssueReason,
        quantity_key: Option<UsageQuantityKey>,
    ) -> Result<(), UsageV2Error> {
        let issue = UsageV2Issue {
            component_id: self.identity.component_id,
            reason,
            quantity_key,
        };
        if self.issues.contains(&issue) {
            return Ok(());
        }
        if self.issues.len() == MAX_USAGE_ISSUES {
            return Err(UsageV2Error::IssueLimitExceeded);
        }
        self.issues.push(issue);
        Ok(())
    }

    fn freeze(
        mut self,
        finality: UsageFactFinality,
    ) -> Result<(UsageComponent, Vec<UsageV2Issue>), UsageV2Error> {
        if finality == UsageFactFinality::Final && !self.terminal_observed {
            self.push_issue(UsageV2IssueReason::TerminalNotObserved, None)?;
        }
        let component_finality = if finality == UsageFactFinality::Final && self.terminal_observed {
            UsageFactFinality::Final
        } else {
            UsageFactFinality::NonFinal
        };
        let quantities = self.quantities.into_values().collect();
        let image_results = self
            .image_results
            .into_iter()
            .map(|(identity, draft)| ImageResultFact {
                component_id: self.identity.component_id,
                identity,
                class: draft.class,
                source: draft.source,
                spec: draft.spec,
                upstream_produced: draft.upstream_produced,
                downstream_materialized: draft.downstream_materialized,
            })
            .collect();
        Ok((
            UsageComponent {
                identity: self.identity,
                producer_profile: self.producer_profile,
                finality: component_finality,
                quantities,
                image_results,
            },
            self.issues,
        ))
    }
}

#[derive(Clone, Debug, Default)]
pub struct RequestUsageObservation {
    components: BTreeMap<u16, UsageComponentObservation>,
}

impl RequestUsageObservation {
    pub fn add_component(
        &mut self,
        component: UsageComponentObservation,
    ) -> Result<(), UsageV2Error> {
        let id = component.identity.component_id;
        if self.components.contains_key(&id) {
            return Err(UsageV2Error::DuplicateComponent);
        }
        if self.components.len() == MAX_USAGE_COMPONENTS {
            return Err(UsageV2Error::ComponentLimitExceeded);
        }
        self.components.insert(id, component);
        Ok(())
    }

    pub fn component_mut(&mut self, component_id: u16) -> Option<&mut UsageComponentObservation> {
        self.components.get_mut(&component_id)
    }

    pub fn freeze(self, finality: UsageFactFinality) -> Result<RequestUsageFact, UsageV2Error> {
        if self.components.is_empty() {
            return Err(UsageV2Error::MissingPrimaryComponent);
        }
        let primary_count = self
            .components
            .values()
            .filter(|component| component.identity.role == UsageComponentRole::Primary)
            .count();
        if primary_count != 1 {
            return Err(UsageV2Error::MissingPrimaryComponent);
        }
        let mut components = Vec::with_capacity(self.components.len());
        let mut issues = Vec::new();
        for component in self.components.into_values() {
            let (component, component_issues) = component.freeze(finality)?;
            if issues.len() + component_issues.len() > MAX_USAGE_ISSUES {
                return Err(UsageV2Error::IssueLimitExceeded);
            }
            components.push(component);
            issues.extend(component_issues);
        }
        issues.sort_by_key(|issue| (issue.component_id, issue.reason, issue.quantity_key));
        let completeness = if issues.is_empty()
            && finality == UsageFactFinality::Final
            && components.iter().all(|component| {
                component
                    .quantities
                    .iter()
                    .all(|quantity| !matches!(quantity.value, UsageQuantityValue::Unknown { .. }))
            }) {
            UsageFactCompleteness::Complete
        } else {
            UsageFactCompleteness::Partial
        };
        let fact = RequestUsageFact {
            schema_version: REQUEST_USAGE_SCHEMA_VERSION,
            applicability: UsageFactApplicability::Applicable,
            request_count: 1,
            completeness,
            finality,
            components,
            issues,
        };
        fact.canonical_json()?;
        Ok(fact)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum UsageV2Error {
    #[error("usage quantity dimensions form an invalid combination")]
    InvalidQuantityKey,
    #[error("usage producer profile does not support the quantity")]
    UnsupportedQuantity,
    #[error("usage accounting role conflicts with its typed quantity")]
    InvalidAccountingRole,
    #[error("usage quantity exceeds the signed persistence range")]
    QuantityOutOfRange,
    #[error("a producer-required usage quantity cannot be NOT_APPLICABLE")]
    RequiredQuantityIsApplicable,
    #[error("usage partition definition is invalid")]
    InvalidPartition,
    #[error("usage component identity is invalid")]
    InvalidIdentity,
    #[error("usage component role does not match its billing scene")]
    InvalidComponentScene,
    #[error("usage producer profile does not match the component billing scene")]
    InvalidProducerScene,
    #[error("usage text is empty or exceeds its byte bound")]
    InvalidText,
    #[error("image specification is invalid")]
    InvalidImageSpec,
    #[error("image result lifecycle is invalid")]
    InvalidImageLifecycle,
    #[error("usage observation conflicts with existing evidence")]
    ConflictingObservation,
    #[error("absolute usage snapshot regressed")]
    SnapshotRegression,
    #[error("usage arithmetic overflow")]
    ArithmeticOverflow,
    #[error("usage partition produces a negative residual")]
    NegativeResidual,
    #[error("image result observations conflict")]
    ImageResultConflict,
    #[error("request usage contains duplicate component IDs")]
    DuplicateComponent,
    #[error("request usage must contain exactly one primary component")]
    MissingPrimaryComponent,
    #[error("request usage component limit exceeded")]
    ComponentLimitExceeded,
    #[error("usage quantity limit exceeded")]
    QuantityLimitExceeded,
    #[error("image result limit exceeded")]
    ImageResultLimitExceeded,
    #[error("usage issue limit exceeded")]
    IssueLimitExceeded,
    #[error("request usage canonical payload exceeds its evidence budget")]
    PayloadTooLarge,
    #[error("request usage canonical payload encoding failed")]
    Encoding,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(
        measure: UsageMeasure,
        direction: UsageDirection,
        modality: UsageModality,
        cache: UsageCache,
        purpose: UsagePurpose,
    ) -> UsageQuantityKey {
        UsageQuantityKey {
            measure,
            direction,
            modality,
            cache,
            purpose,
            scope: UsageObservationScope::Component,
        }
    }

    fn primary(component_id: u16) -> UsageComponentObservation {
        UsageComponentObservation::new(
            UsageComponentIdentity::new(
                component_id,
                UsageComponentRole::Primary,
                BillingScene::Conversation,
                10,
                20,
                30,
                "public",
                "native",
            )
            .unwrap(),
            UsageProducerProfileV2::ResponsesConversation,
        )
        .unwrap()
    }

    fn total_key() -> UsageQuantityKey {
        key(
            UsageMeasure::Token,
            UsageDirection::Output,
            UsageModality::All,
            UsageCache::Aggregate,
            UsagePurpose::ProviderTotal,
        )
    }

    fn text_output_key() -> UsageQuantityKey {
        key(
            UsageMeasure::Token,
            UsageDirection::Output,
            UsageModality::Text,
            UsageCache::NotApplicable,
            UsagePurpose::Standard,
        )
    }

    fn image_output_key() -> UsageQuantityKey {
        key(
            UsageMeasure::Token,
            UsageDirection::Output,
            UsageModality::Image,
            UsageCache::NotApplicable,
            UsagePurpose::Standard,
        )
    }

    fn valid_quantity_keys() -> Vec<UsageQuantityKey> {
        let mut keys = Vec::new();
        for measure in [UsageMeasure::Token, UsageMeasure::Image] {
            for direction in [
                UsageDirection::Input,
                UsageDirection::Output,
                UsageDirection::Total,
            ] {
                for modality in [
                    UsageModality::Text,
                    UsageModality::Image,
                    UsageModality::All,
                ] {
                    for cache in [
                        UsageCache::NotApplicable,
                        UsageCache::Uncached,
                        UsageCache::Read,
                        UsageCache::Write,
                        UsageCache::Aggregate,
                    ] {
                        for purpose in [
                            UsagePurpose::Standard,
                            UsagePurpose::Reasoning,
                            UsagePurpose::ReferenceImage,
                            UsagePurpose::MaskImage,
                            UsagePurpose::FinalImage,
                            UsagePurpose::ProviderTotal,
                        ] {
                            let key = UsageQuantityKey {
                                measure,
                                direction,
                                modality,
                                cache,
                                purpose,
                                scope: UsageObservationScope::Component,
                            };
                            if key.validate().is_ok()
                                && UsageProducerProfileV2::HostedImageTool.supports_quantity(key)
                            {
                                keys.push(key);
                            }
                        }
                    }
                }
            }
        }
        keys
    }

    #[test]
    fn provider_total_is_reconciliation_evidence_and_is_not_charged_twice() {
        let mut component = primary(1);
        component
            .observe_quantity(
                TOKEN_INPUT_STANDARD,
                0,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::Absolute,
            )
            .unwrap();
        component
            .observe_quantity(
                total_key(),
                100,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::ReconciliationTotal,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .unwrap();
        component
            .observe_quantity(
                image_output_key(),
                40,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::Absolute,
            )
            .unwrap();
        component
            .derive_residual(
                total_key(),
                &[image_output_key()],
                text_output_key(),
                UsageAccountingRole::Chargeable,
            )
            .unwrap();
        let mut request = RequestUsageObservation::default();
        request.add_component(component).unwrap();
        let fact = request.freeze(UsageFactFinality::Final).unwrap();
        assert_eq!(fact.completeness, UsageFactCompleteness::Complete);
        assert_eq!(fact.components[0].chargeable_known_total().unwrap(), 100);
    }

    #[test]
    fn residual_requires_complete_non_conflicting_partition_evidence() {
        let mut missing = primary(1);
        missing
            .observe_quantity(
                total_key(),
                10,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::ReconciliationTotal,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .unwrap();
        missing
            .derive_residual(
                total_key(),
                &[image_output_key()],
                text_output_key(),
                UsageAccountingRole::Chargeable,
            )
            .unwrap();
        assert!(matches!(
            missing.quantities[&text_output_key()].value,
            UsageQuantityValue::Unknown {
                reason: UsageUnknownReason::MissingPartitionMember
            }
        ));

        let mut negative = primary(2);
        negative
            .observe_quantity(
                total_key(),
                3,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::ReconciliationTotal,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .unwrap();
        negative
            .observe_quantity(
                image_output_key(),
                4,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::Absolute,
            )
            .unwrap();
        assert_eq!(
            negative.derive_residual(
                total_key(),
                &[image_output_key()],
                text_output_key(),
                UsageAccountingRole::Chargeable,
            ),
            Err(UsageV2Error::NegativeResidual)
        );
        assert!(
            negative
                .issues()
                .iter()
                .any(|issue| issue.reason == UsageV2IssueReason::NegativeResidual)
        );
    }

    #[test]
    fn absolute_delta_terminal_and_cancellation_preserve_known_evidence() {
        let mut component = primary(1);
        component
            .observe_quantity(
                text_output_key(),
                3,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::Delta,
            )
            .unwrap();
        component
            .observe_quantity(
                text_output_key(),
                2,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::Delta,
            )
            .unwrap();
        let mut request = RequestUsageObservation::default();
        request.add_component(component).unwrap();
        let fact = request.freeze(UsageFactFinality::NonFinal).unwrap();
        assert_eq!(
            fact.components[0]
                .quantities
                .iter()
                .find(|quantity| quantity.key == text_output_key())
                .unwrap()
                .value
                .quantity(),
            Some(5)
        );
        assert_eq!(fact.completeness, UsageFactCompleteness::Partial);
        assert_eq!(fact.components[0].finality(), UsageFactFinality::NonFinal);

        let mut regressed = primary(1);
        regressed
            .observe_quantity(
                text_output_key(),
                8,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::Absolute,
            )
            .unwrap();
        assert_eq!(
            regressed.observe_quantity(
                text_output_key(),
                7,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::TerminalAbsolute,
            ),
            Err(UsageV2Error::SnapshotRegression)
        );
        assert_eq!(
            regressed.quantities[&text_output_key()].value.quantity(),
            Some(8)
        );
    }

    #[test]
    fn image_identity_deduplicates_preview_and_terminal_but_not_equal_content() {
        let mut component = primary(1);
        component
            .observe_quantity(
                text_output_key(),
                1,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .unwrap();
        let first = ImageResultIdentity::new("responses.item", "img-1").unwrap();
        let second = ImageResultIdentity::new("responses.item", "img-2").unwrap();
        component
            .observe_image_result(
                first.clone(),
                ImageResultClass::Preview,
                ImageResultSource::StreamEvent,
                None,
                true,
                false,
            )
            .unwrap();
        component
            .observe_image_result(
                first.clone(),
                ImageResultClass::Final,
                ImageResultSource::StreamEvent,
                None,
                true,
                true,
            )
            .unwrap();
        component
            .observe_image_result(
                first,
                ImageResultClass::Final,
                ImageResultSource::StreamEvent,
                None,
                true,
                true,
            )
            .unwrap();
        component
            .observe_image_result(
                second,
                ImageResultClass::Final,
                ImageResultSource::StreamEvent,
                None,
                true,
                true,
            )
            .unwrap();
        let mut request = RequestUsageObservation::default();
        request.add_component(component).unwrap();
        let fact = request.freeze(UsageFactFinality::Final).unwrap();
        assert_eq!(fact.components[0].image_results.len(), 2);
        assert_eq!(fact.components[0].final_image_count(), 2);
    }

    #[test]
    fn thought_images_and_delivery_state_do_not_inflate_final_production() {
        let mut component = primary(1);
        component
            .observe_quantity(
                text_output_key(),
                1,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .unwrap();
        component
            .observe_image_result(
                ImageResultIdentity::new("gemini.part", "thought-1").unwrap(),
                ImageResultClass::Thought,
                ImageResultSource::ProviderResponse,
                None,
                true,
                false,
            )
            .unwrap();
        component
            .observe_image_result(
                ImageResultIdentity::new("gemini.part", "final-1").unwrap(),
                ImageResultClass::Final,
                ImageResultSource::ProviderResponse,
                None,
                true,
                false,
            )
            .unwrap();
        let mut request = RequestUsageObservation::default();
        request.add_component(component).unwrap();
        let fact = request.freeze(UsageFactFinality::Final).unwrap();
        assert_eq!(fact.components[0].final_image_count(), 1);
        assert!(!fact.components[0].image_results[0].downstream_materialized);
    }

    #[test]
    fn component_and_collection_order_have_stable_golden_json() {
        let mut primary = primary(2);
        primary
            .observe_quantity(
                TOKEN_INPUT_STANDARD,
                0,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::Absolute,
            )
            .unwrap();
        primary
            .observe_quantity(
                text_output_key(),
                7,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .unwrap();
        let tool_identity = UsageComponentIdentity::new(
            1,
            UsageComponentRole::HostedImageTool,
            BillingScene::HostedImageTool,
            10,
            21,
            31,
            "image-tool",
            "native-image-tool",
        )
        .unwrap();
        let mut tool =
            UsageComponentObservation::new(tool_identity, UsageProducerProfileV2::HostedImageTool)
                .unwrap();
        tool.observe_quantity(
            key(
                UsageMeasure::Image,
                UsageDirection::Output,
                UsageModality::Image,
                UsageCache::NotApplicable,
                UsagePurpose::FinalImage,
            ),
            1,
            UsageQuantitySource::GatewayObserved,
            UsageAccountingRole::Chargeable,
            UsageObservationSemantics::TerminalAbsolute,
        )
        .unwrap();
        let mut request = RequestUsageObservation::default();
        request.add_component(primary.clone()).unwrap();
        request.add_component(tool.clone()).unwrap();
        let json = request
            .freeze(UsageFactFinality::Final)
            .unwrap()
            .canonical_json()
            .unwrap();
        let mut reversed = RequestUsageObservation::default();
        reversed.add_component(tool).unwrap();
        reversed.add_component(primary).unwrap();
        let reversed_json = reversed
            .freeze(UsageFactFinality::Final)
            .unwrap()
            .canonical_json()
            .unwrap();
        assert_eq!(json, reversed_json);
        assert_eq!(
            json.as_slice(),
            include_str!("fixtures/request_usage_v2_golden.json")
                .trim()
                .as_bytes()
        );
        assert!(!json.windows(6).any(|window| window == b"base64"));
        assert!(!json.windows(9).any(|window| window == b"image_url"));
    }

    #[test]
    fn explicit_bounds_fail_without_mutating_retained_collections() {
        let mut component = primary(1);
        for index in 0..MAX_IMAGE_RESULTS_PER_COMPONENT {
            component
                .observe_image_result(
                    ImageResultIdentity::new("openai.image", format!("image-{index}")).unwrap(),
                    ImageResultClass::Final,
                    ImageResultSource::ProviderResponse,
                    None,
                    true,
                    false,
                )
                .unwrap();
        }
        assert_eq!(
            component.observe_image_result(
                ImageResultIdentity::new("openai.image", "overflow").unwrap(),
                ImageResultClass::Final,
                ImageResultSource::ProviderResponse,
                None,
                true,
                false,
            ),
            Err(UsageV2Error::ImageResultLimitExceeded)
        );
        assert_eq!(
            component.image_results.len(),
            MAX_IMAGE_RESULTS_PER_COMPONENT
        );
        assert!(
            component
                .issues()
                .iter()
                .any(|issue| issue.reason == UsageV2IssueReason::CollectionLimitExceeded)
        );

        let mut request = RequestUsageObservation::default();
        request.add_component(component).unwrap();
        for id in 2..=MAX_USAGE_COMPONENTS as u16 {
            request.add_component(primary(id)).unwrap();
        }
        assert_eq!(
            request.add_component(primary(99)),
            Err(UsageV2Error::ComponentLimitExceeded)
        );
        assert_eq!(request.components.len(), MAX_USAGE_COMPONENTS);
        assert!(MAX_REQUEST_USAGE_FACT_WORST_CASE_BYTES <= MAX_REQUEST_USAGE_FACT_BYTES);

        let identity = UsageComponentIdentity::new(
            1,
            UsageComponentRole::HostedImageTool,
            BillingScene::HostedImageTool,
            1,
            2,
            3,
            "tool",
            "native-tool",
        )
        .unwrap();
        let mut quantities =
            UsageComponentObservation::new(identity, UsageProducerProfileV2::HostedImageTool)
                .unwrap();
        for key in valid_quantity_keys()
            .into_iter()
            .filter(|key| *key != IMAGE_OUTPUT_FINAL)
            .take(MAX_QUANTITIES_PER_COMPONENT - 1)
        {
            let role = if key.purpose == UsagePurpose::ProviderTotal {
                UsageAccountingRole::ReconciliationTotal
            } else {
                UsageAccountingRole::Detail
            };
            quantities
                .observe_quantity(
                    key,
                    1,
                    UsageQuantitySource::ProviderReported,
                    role,
                    UsageObservationSemantics::Absolute,
                )
                .unwrap();
        }
        assert_eq!(quantities.quantities.len(), MAX_QUANTITIES_PER_COMPONENT);
        let overflow_key = valid_quantity_keys()
            .into_iter()
            .find(|key| !quantities.quantities.contains_key(key))
            .unwrap();
        let overflow_role = if overflow_key.purpose == UsagePurpose::ProviderTotal {
            UsageAccountingRole::ReconciliationTotal
        } else {
            UsageAccountingRole::Detail
        };
        assert_eq!(
            quantities.observe_quantity(
                overflow_key,
                1,
                UsageQuantitySource::ProviderReported,
                overflow_role,
                UsageObservationSemantics::Absolute,
            ),
            Err(UsageV2Error::QuantityLimitExceeded)
        );
        assert_eq!(quantities.quantities.len(), MAX_QUANTITIES_PER_COMPONENT);
    }

    #[test]
    fn typed_dimensions_reject_invalid_cross_products_and_bad_specs() {
        assert_eq!(
            key(
                UsageMeasure::Image,
                UsageDirection::Output,
                UsageModality::Text,
                UsageCache::NotApplicable,
                UsagePurpose::FinalImage,
            )
            .validate(),
            Err(UsageV2Error::InvalidQuantityKey)
        );
        assert_eq!(
            ImageSpec {
                width: Some(ImageSpecValue {
                    value: 1024,
                    source: ImageSpecSource::ProviderReported,
                }),
                ..Default::default()
            }
            .validate(),
            Err(UsageV2Error::InvalidImageSpec)
        );
        assert!(
            NamespacedImageSpecValue::new(
                "gemini.generateContent",
                "2K",
                ImageSpecSource::ProviderReported
            )
            .is_ok()
        );
        let image_identity = UsageComponentIdentity::new(
            1,
            UsageComponentRole::Primary,
            BillingScene::ImageGeneration,
            1,
            2,
            3,
            "image",
            "native-image",
        )
        .unwrap();
        assert_eq!(
            UsageComponentObservation::new(
                image_identity,
                UsageProducerProfileV2::ResponsesConversation
            ),
            Err(UsageV2Error::InvalidProducerScene)
        );

        let mut component = primary(1);
        assert_eq!(
            component.mark_not_applicable(TOKEN_INPUT_STANDARD, UsageAccountingRole::Chargeable),
            Err(UsageV2Error::RequiredQuantityIsApplicable)
        );
    }

    #[test]
    fn arithmetic_overflow_becomes_unknown_and_a_typed_issue() {
        let mut component = primary(1);
        component
            .observe_quantity(
                text_output_key(),
                i64::MAX as u64,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::Delta,
            )
            .unwrap();
        assert_eq!(
            component.observe_quantity(
                text_output_key(),
                1,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::Delta,
            ),
            Err(UsageV2Error::ArithmeticOverflow)
        );
        assert!(matches!(
            component.quantities[&text_output_key()].value,
            UsageQuantityValue::Unknown {
                reason: UsageUnknownReason::ArithmeticOverflow
            }
        ));
    }

    #[test]
    fn explicit_zero_and_unknown_tool_usage_are_distinct() {
        let identity = UsageComponentIdentity::new(
            1,
            UsageComponentRole::HostedImageTool,
            BillingScene::HostedImageTool,
            1,
            2,
            3,
            "tool",
            "native-tool",
        )
        .unwrap();
        let mut unused = UsageComponentObservation::new(
            identity.clone(),
            UsageProducerProfileV2::HostedImageTool,
        )
        .unwrap();
        unused
            .observe_quantity(
                IMAGE_OUTPUT_FINAL,
                0,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .unwrap();
        let (unused, issues) = unused.freeze(UsageFactFinality::Final).unwrap();
        assert!(issues.is_empty());
        assert_eq!(unused.quantities[0].value.quantity(), Some(0));

        let mut unknown =
            UsageComponentObservation::new(identity, UsageProducerProfileV2::HostedImageTool)
                .unwrap();
        unknown.observe_terminal();
        let (unknown, issues) = unknown.freeze(UsageFactFinality::Final).unwrap();
        assert!(issues.is_empty());
        assert!(matches!(
            unknown.quantities[0].value,
            UsageQuantityValue::Unknown {
                reason: UsageUnknownReason::NotObserved
            }
        ));
    }

    #[test]
    fn reference_images_and_masks_have_separate_typed_keys() {
        let reference = key(
            UsageMeasure::Image,
            UsageDirection::Input,
            UsageModality::Image,
            UsageCache::NotApplicable,
            UsagePurpose::ReferenceImage,
        );
        let mask = UsageQuantityKey {
            purpose: UsagePurpose::MaskImage,
            ..reference
        };
        assert!(reference.validate().is_ok());
        assert!(mask.validate().is_ok());
        assert_ne!(reference, mask);
    }

    #[test]
    fn producer_rules_preserve_cache_reasoning_and_non_image_operations() {
        let cache_read = key(
            UsageMeasure::Token,
            UsageDirection::Input,
            UsageModality::Text,
            UsageCache::Read,
            UsagePurpose::Standard,
        );
        let cache_write = UsageQuantityKey {
            cache: UsageCache::Write,
            ..cache_read
        };
        let reasoning = key(
            UsageMeasure::Token,
            UsageDirection::Output,
            UsageModality::Text,
            UsageCache::NotApplicable,
            UsagePurpose::Reasoning,
        );
        assert!(UsageProducerProfileV2::OpenAiConversation.supports_quantity(cache_read));
        assert!(UsageProducerProfileV2::AnthropicConversation.supports_quantity(cache_write));
        assert!(UsageProducerProfileV2::ResponsesConversation.supports_quantity(reasoning));
        assert!(UsageProducerProfileV2::OpenAiImages.supports_quantity(reasoning));
        assert!(!UsageProducerProfileV2::OpenAiCompatibleImages.supports_quantity(reasoning));
        assert!(UsageProducerProfileV2::Embedding.supports_quantity(TOKEN_INPUT_STANDARD));
        assert!(UsageProducerProfileV2::Rerank.supports_quantity(TOKEN_INPUT_STANDARD));
        assert!(UsageProducerProfileV2::CountTokens.supports_quantity(TOKEN_INPUT_STANDARD));
        assert!(!UsageProducerProfileV2::Embedding.supports_quantity(reasoning));
        assert_eq!(
            total_key().validate_accounting_role(UsageAccountingRole::Chargeable),
            Err(UsageV2Error::InvalidAccountingRole)
        );
    }

    #[test]
    fn openai_conversation_records_native_final_images_without_requiring_them() {
        let final_image = key(
            UsageMeasure::Image,
            UsageDirection::Output,
            UsageModality::Image,
            UsageCache::NotApplicable,
            UsagePurpose::FinalImage,
        );
        // The text-only OpenAI conversation profile never records an image
        // output: every other channel keeps its existing behavior.
        assert!(!UsageProducerProfileV2::OpenAiConversation.supports_quantity(final_image));
        assert!(UsageProducerProfileV2::OpenAiConversationImages.supports_quantity(final_image));
        assert!(
            !UsageProducerProfileV2::OpenAiConversationImages
                .required_quantities()
                .iter()
                .any(|(required, _)| *required == final_image),
            "a text-only answer must not be forced to declare an image output"
        );
        // A conversation still records its input references, and a non-final
        // image output is not a conversation fact.
        for profile in [
            UsageProducerProfileV2::OpenAiConversation,
            UsageProducerProfileV2::OpenAiConversationImages,
        ] {
            assert!(profile.supports_quantity(key(
                UsageMeasure::Image,
                UsageDirection::Input,
                UsageModality::Image,
                UsageCache::NotApplicable,
                UsagePurpose::ReferenceImage,
            )));
            assert!(!profile.supports_quantity(key(
                UsageMeasure::Image,
                UsageDirection::Output,
                UsageModality::Image,
                UsageCache::NotApplicable,
                UsagePurpose::Standard,
            )));
        }
        // The text-only utility producers never accept an image output.
        for profile in [
            UsageProducerProfileV2::Embedding,
            UsageProducerProfileV2::Rerank,
            UsageProducerProfileV2::CountTokens,
        ] {
            assert!(!profile.supports_quantity(final_image), "{profile:?}");
        }

        // A conversation component that delivers two native images freezes with
        // the per-image quantity next to its token pair.
        let identity = UsageComponentIdentity::new(
            1,
            UsageComponentRole::Primary,
            BillingScene::Conversation,
            3,
            7,
            11,
            "model",
            "upstream-model",
        )
        .unwrap();
        let mut component = UsageComponentObservation::new(
            identity,
            UsageProducerProfileV2::OpenAiConversationImages,
        )
        .unwrap();
        component
            .observe_quantity(
                TOKEN_INPUT_STANDARD,
                12,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::Absolute,
            )
            .unwrap();
        component
            .observe_quantity(
                TOKEN_OUTPUT_STANDARD,
                4,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::Absolute,
            )
            .unwrap();
        component
            .observe_quantity(
                final_image,
                2,
                UsageQuantitySource::GatewayObserved,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .unwrap();
        component.observe_terminal();
        let mut request = RequestUsageObservation::default();
        request.add_component(component).unwrap();
        let fact = request.freeze(UsageFactFinality::Final).unwrap();
        let recorded = fact
            .components()
            .iter()
            .flat_map(|component| component.quantities())
            .find(|quantity| quantity.key == final_image)
            .expect("the native final image quantity is recorded");
        assert_eq!(recorded.value.quantity(), Some(2));
        assert_eq!(recorded.accounting_role, UsageAccountingRole::Chargeable);
    }

    #[test]
    fn maximum_valid_shape_fits_the_checked_evidence_budget() {
        let keys = valid_quantity_keys();
        assert!(keys.len() >= MAX_QUANTITIES_PER_COMPONENT);
        let max_name = "n".repeat(MAX_USAGE_NAME_BYTES);
        let max_id_prefix = "i".repeat(MAX_USAGE_ID_BYTES - 3);
        let max_label = "s".repeat(MAX_IMAGE_SPEC_LABEL_BYTES);
        let mut request = RequestUsageObservation::default();
        for component_id in 1..=MAX_USAGE_COMPONENTS as u16 {
            let (role, scene) = if component_id == 1 {
                (UsageComponentRole::Primary, BillingScene::Conversation)
            } else {
                (
                    UsageComponentRole::HostedImageTool,
                    BillingScene::HostedImageTool,
                )
            };
            let producer_profile = if component_id == 1 {
                UsageProducerProfileV2::OpenAiConversation
            } else {
                UsageProducerProfileV2::HostedImageTool
            };
            let identity = UsageComponentIdentity::new(
                component_id,
                role,
                scene,
                1,
                i64::from(component_id) + 10,
                i64::from(component_id) + 20,
                max_name.clone(),
                max_name.clone(),
            )
            .unwrap();
            let mut component = UsageComponentObservation::new(identity, producer_profile).unwrap();
            let required_keys = producer_profile
                .required_quantities()
                .iter()
                .map(|(key, _)| *key)
                .collect::<BTreeSet<_>>();
            let component_keys = required_keys
                .iter()
                .copied()
                .chain(keys.iter().copied().filter(|key| {
                    producer_profile.supports_quantity(*key) && !required_keys.contains(key)
                }))
                .take(MAX_QUANTITIES_PER_COMPONENT);
            for key in component_keys {
                let role = if key.purpose == UsagePurpose::ProviderTotal {
                    UsageAccountingRole::ReconciliationTotal
                } else if let Some((_, role)) = producer_profile
                    .required_quantities()
                    .iter()
                    .find(|(required, _)| *required == key)
                {
                    *role
                } else {
                    UsageAccountingRole::Detail
                };
                component
                    .observe_quantity(
                        key,
                        i64::MAX as u64,
                        UsageQuantitySource::ProviderReported,
                        role,
                        UsageObservationSemantics::Absolute,
                    )
                    .unwrap();
            }
            component.observe_terminal();
            for index in 0..MAX_IMAGE_RESULTS_PER_COMPONENT {
                component
                    .observe_image_result(
                        ImageResultIdentity::new(
                            "p".repeat(MAX_USAGE_ID_BYTES),
                            format!("{max_id_prefix}{index:03}"),
                        )
                        .unwrap(),
                        ImageResultClass::Final,
                        ImageResultSource::ProviderResponse,
                        Some(ImageSpec {
                            width: Some(ImageSpecValue {
                                value: u32::MAX,
                                source: ImageSpecSource::ProviderReported,
                            }),
                            height: Some(ImageSpecValue {
                                value: u32::MAX,
                                source: ImageSpecSource::ProviderReported,
                            }),
                            resolution_tier: Some(
                                NamespacedImageSpecValue::new(
                                    max_label.clone(),
                                    max_label.clone(),
                                    ImageSpecSource::ProviderReported,
                                )
                                .unwrap(),
                            ),
                            quality: Some(
                                NamespacedImageSpecValue::new(
                                    max_label.clone(),
                                    max_label.clone(),
                                    ImageSpecSource::ProviderReported,
                                )
                                .unwrap(),
                            ),
                        }),
                        true,
                        true,
                    )
                    .unwrap();
            }
            request.add_component(component).unwrap();
        }
        let mut fact = request.freeze(UsageFactFinality::Final).unwrap();
        fact.completeness = UsageFactCompleteness::Partial;
        fact.issues = (0..MAX_USAGE_ISSUES)
            .map(|index| UsageV2Issue {
                component_id: u16::try_from(index % MAX_USAGE_COMPONENTS + 1).unwrap(),
                reason: UsageV2IssueReason::ConflictingObservation,
                quantity_key: Some(keys[index % keys.len()]),
            })
            .collect();
        let encoded = fact.canonical_json().unwrap();
        assert!(encoded.len() <= MAX_REQUEST_USAGE_FACT_WORST_CASE_BYTES);
        assert!(MAX_REQUEST_USAGE_FACT_WORST_CASE_BYTES <= MAX_REQUEST_USAGE_FACT_BYTES);
    }

    #[test]
    fn all_collection_constants_are_explicit_and_nonzero() {
        assert!(MAX_USAGE_COMPONENTS > 0);
        assert!(MAX_QUANTITIES_PER_COMPONENT > 0);
        assert!(MAX_IMAGE_RESULTS_PER_COMPONENT > 0);
        assert!(MAX_USAGE_ISSUES > 0);
        assert!(MAX_REQUEST_USAGE_FACT_WORST_CASE_BYTES <= MAX_REQUEST_USAGE_FACT_BYTES);
        let closed = BTreeSet::from([UsageMeasure::Token, UsageMeasure::Image]);
        assert_eq!(closed.len(), 2);

        let not_applicable = RequestUsageFact::not_applicable();
        assert_eq!(
            not_applicable.applicability(),
            UsageFactApplicability::NotApplicable
        );
        assert_eq!(not_applicable.request_count(), 1);
        assert!(not_applicable.components().is_empty());
        assert!(not_applicable.issues().is_empty());
        assert!(not_applicable.canonical_json().is_ok());
    }
}
