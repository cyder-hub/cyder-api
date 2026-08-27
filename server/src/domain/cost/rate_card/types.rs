use serde::{Deserialize, Serialize};

use crate::{domain::usage::UsageMeter, schema::enum_def::ModelKind};

use super::{
    CurrencyCode, RateCardValidationIssue, RateCardValidationIssueKind, RateCardValidationIssues,
    validate_draft_config, validate_published_config,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CardState {
    Active,
    Archived,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum VersionState {
    Draft,
    Published,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum VersionPhase {
    Draft,
    Future,
    Current,
    Historical,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ChargeTrigger {
    UpstreamSuccess,
    UpstreamDispatched,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RequestOutcome {
    UpstreamSuccess,
    UpstreamDispatchedOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "i64", into = "i64")]
pub struct Revision(i64);

impl Revision {
    pub fn new(value: i64) -> Result<Self, RateCardValidationIssues> {
        if value < 0 {
            return Err(RateCardValidationIssue::new(
                RateCardValidationIssueKind::NegativeRevision,
                "revision",
            )
            .into());
        }
        Ok(Self(value))
    }

    pub const fn get(self) -> i64 {
        self.0
    }
}

impl TryFrom<i64> for Revision {
    type Error = RateCardValidationIssues;

    fn try_from(value: i64) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<Revision> for i64 {
    fn from(value: Revision) -> Self {
        value.get()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "i64", into = "i64")]
pub struct VersionNumber(i64);

impl VersionNumber {
    pub fn new(value: i64) -> Result<Self, RateCardValidationIssues> {
        if value <= 0 {
            return Err(RateCardValidationIssue::new(
                RateCardValidationIssueKind::InvalidVersionNumber,
                "version_number",
            )
            .into());
        }
        Ok(Self(value))
    }

    pub const fn get(self) -> i64 {
        self.0
    }
}

impl TryFrom<i64> for VersionNumber {
    type Error = RateCardValidationIssues;

    fn try_from(value: i64) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<VersionNumber> for i64 {
    fn from(value: VersionNumber) -> Self {
        value.get()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum BindingExpectation {
    Unbound,
    Bound { revision: Revision },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PriceItemCandidate {
    pub meter: UsageMeter,
    pub amount_picos: i64,
    pub pricing_quantity: i64,
    pub charge_trigger: Option<ChargeTrigger>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PriceBandCandidate {
    pub min_total_input_tokens: i64,
    pub items: Vec<PriceItemCandidate>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TouWindowCandidate {
    pub weekday: i16,
    pub start_minute: i16,
    pub end_minute: i16,
    pub multiplier_ppm: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RateCardConfigCandidate {
    pub effective_from: Option<i64>,
    pub base: Option<PriceBandCandidate>,
    pub tiers: Vec<PriceBandCandidate>,
    pub tou_windows: Vec<TouWindowCandidate>,
}

impl RateCardConfigCandidate {
    pub const fn empty() -> Self {
        Self {
            effective_from: None,
            base: None,
            tiers: Vec::new(),
            tou_windows: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatedCardMetadata {
    name: String,
    name_key: String,
    description: Option<String>,
}

impl ValidatedCardMetadata {
    pub(crate) fn new(name: String, name_key: String, description: Option<String>) -> Self {
        Self {
            name,
            name_key,
            description,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn name_key(&self) -> &str {
        &self.name_key
    }

    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatedDraftConfig(RateCardConfigCandidate);

impl ValidatedDraftConfig {
    pub fn try_new(
        model_kind: ModelKind,
        candidate: RateCardConfigCandidate,
    ) -> Result<Self, RateCardValidationIssues> {
        validate_draft_config(model_kind, &candidate)?;
        Ok(Self(candidate))
    }

    pub fn config(&self) -> &RateCardConfigCandidate {
        &self.0
    }

    pub fn into_config(self) -> RateCardConfigCandidate {
        self.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatedPublishedConfig(RateCardConfigCandidate);

impl ValidatedPublishedConfig {
    pub fn try_new(
        model_kind: ModelKind,
        candidate: RateCardConfigCandidate,
    ) -> Result<Self, RateCardValidationIssues> {
        validate_published_config(model_kind, &candidate)?;
        Ok(Self(candidate))
    }

    pub fn config(&self) -> &RateCardConfigCandidate {
        &self.0
    }

    pub fn into_config(self) -> RateCardConfigCandidate {
        self.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraftVersionSnapshot {
    rate_card_id: i64,
    version_id: i64,
    version_number: VersionNumber,
    revision: Revision,
    config: ValidatedDraftConfig,
}

impl DraftVersionSnapshot {
    pub fn try_new(
        rate_card_id: i64,
        version_id: i64,
        version_number: i64,
        revision: i64,
        config: ValidatedDraftConfig,
    ) -> Result<Self, RateCardValidationIssues> {
        validate_positive_id(rate_card_id, "rate_card_id")?;
        validate_positive_id(version_id, "version_id")?;
        Ok(Self {
            rate_card_id,
            version_id,
            version_number: VersionNumber::new(version_number)?,
            revision: Revision::new(revision)?,
            config,
        })
    }

    pub const fn rate_card_id(&self) -> i64 {
        self.rate_card_id
    }

    pub const fn version_id(&self) -> i64 {
        self.version_id
    }

    pub const fn version_number(&self) -> VersionNumber {
        self.version_number
    }

    pub const fn revision(&self) -> Revision {
        self.revision
    }

    pub fn config(&self) -> &ValidatedDraftConfig {
        &self.config
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublishedVersionSnapshot {
    rate_card_id: i64,
    version_id: i64,
    version_number: VersionNumber,
    revision: Revision,
    model_kind: ModelKind,
    currency: CurrencyCode,
    effective_from: i64,
    config: ValidatedPublishedConfig,
}

impl PublishedVersionSnapshot {
    #[allow(clippy::too_many_arguments)]
    pub fn try_new(
        rate_card_id: i64,
        version_id: i64,
        version_number: i64,
        revision: i64,
        model_kind: ModelKind,
        currency: CurrencyCode,
        effective_from: i64,
        config: ValidatedPublishedConfig,
    ) -> Result<Self, RateCardValidationIssues> {
        validate_positive_id(rate_card_id, "rate_card_id")?;
        validate_positive_id(version_id, "version_id")?;
        if effective_from < 0 {
            return Err(RateCardValidationIssue::new(
                RateCardValidationIssueKind::NegativeTimestamp,
                "effective_from",
            )
            .into());
        }
        Ok(Self {
            rate_card_id,
            version_id,
            version_number: VersionNumber::new(version_number)?,
            revision: Revision::new(revision)?,
            model_kind,
            currency,
            effective_from,
            config,
        })
    }

    pub const fn rate_card_id(&self) -> i64 {
        self.rate_card_id
    }

    pub const fn version_id(&self) -> i64 {
        self.version_id
    }

    pub const fn version_number(&self) -> VersionNumber {
        self.version_number
    }

    pub const fn revision(&self) -> Revision {
        self.revision
    }

    pub const fn model_kind(&self) -> ModelKind {
        self.model_kind
    }

    pub fn currency(&self) -> &CurrencyCode {
        &self.currency
    }

    pub const fn effective_from(&self) -> i64 {
        self.effective_from
    }

    pub fn config(&self) -> &ValidatedPublishedConfig {
        &self.config
    }
}

fn validate_positive_id(value: i64, path: &'static str) -> Result<(), RateCardValidationIssues> {
    if value <= 0 {
        return Err(RateCardValidationIssue::new(
            RateCardValidationIssueKind::InvalidIdentifier,
            path,
        )
        .into());
    }
    Ok(())
}
