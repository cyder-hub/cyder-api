use serde::{Deserialize, Deserializer, Serialize, Serializer, de, ser::SerializeStruct};
use thiserror::Error;

use super::{UsageDetail, UsageField, UsageFieldSet, UsageMeter, UsageProducerProfile};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct UsageQuantity(i64);

impl UsageQuantity {
    pub fn new(value: i64) -> Result<Self, UsageDomainError> {
        if value < 0 {
            return Err(UsageDomainError::NegativeQuantity(value));
        }
        Ok(Self(value))
    }

    pub const fn get(self) -> i64 {
        self.0
    }
}

impl TryFrom<i64> for UsageQuantity {
    type Error = UsageDomainError;

    fn try_from(value: i64) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<UsageQuantity> for i64 {
    fn from(value: UsageQuantity) -> Self {
        value.get()
    }
}

impl<'de> Deserialize<'de> for UsageQuantity {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Self::new(i64::deserialize(deserializer)?).map_err(de::Error::custom)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsageEvidenceSource {
    ProviderReported,
    DerivedExact,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsageValue {
    NotApplicable,
    Unavailable,
    Known {
        quantity: UsageQuantity,
        source: UsageEvidenceSource,
    },
}

impl UsageValue {
    pub const fn not_applicable() -> Self {
        Self::NotApplicable
    }

    pub const fn unavailable() -> Self {
        Self::Unavailable
    }

    pub fn known(quantity: i64, source: UsageEvidenceSource) -> Result<Self, UsageDomainError> {
        if source == UsageEvidenceSource::Unavailable {
            return Err(UsageDomainError::UnavailableSourceForKnownQuantity);
        }
        Ok(Self::Known {
            quantity: UsageQuantity::new(quantity)?,
            source,
        })
    }

    pub const fn quantity(self) -> Option<i64> {
        match self {
            Self::Known { quantity, .. } => Some(quantity.get()),
            Self::NotApplicable | Self::Unavailable => None,
        }
    }

    pub const fn source(self) -> Option<UsageEvidenceSource> {
        match self {
            Self::NotApplicable => None,
            Self::Unavailable => Some(UsageEvidenceSource::Unavailable),
            Self::Known { source, .. } => Some(source),
        }
    }

    pub const fn is_applicable(self) -> bool {
        !matches!(self, Self::NotApplicable)
    }

    pub const fn is_known(self) -> bool {
        matches!(self, Self::Known { .. })
    }
}

impl Serialize for UsageValue {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            Self::NotApplicable => serializer.serialize_none(),
            Self::Unavailable => {
                let mut state = serializer.serialize_struct("UsageEvidence", 2)?;
                state.serialize_field("quantity", &Option::<i64>::None)?;
                state.serialize_field("source", &UsageEvidenceSource::Unavailable)?;
                state.end()
            }
            Self::Known { quantity, source } => {
                let mut state = serializer.serialize_struct("UsageEvidence", 2)?;
                state.serialize_field("quantity", quantity)?;
                state.serialize_field("source", source)?;
                state.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for UsageValue {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Evidence {
            quantity: Option<i64>,
            source: UsageEvidenceSource,
        }

        let evidence = Option::<Evidence>::deserialize(deserializer)?;
        match evidence {
            None => Ok(Self::NotApplicable),
            Some(Evidence {
                quantity: None,
                source: UsageEvidenceSource::Unavailable,
            }) => Ok(Self::Unavailable),
            Some(Evidence {
                quantity: Some(quantity),
                source,
            }) if source != UsageEvidenceSource::Unavailable => {
                Self::known(quantity, source).map_err(de::Error::custom)
            }
            Some(_) => Err(de::Error::custom(
                "usage quantity/source combination is invalid",
            )),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageMeterValues {
    token_uncached_input: UsageValue,
    token_cache_write: UsageValue,
    token_cache_read: UsageValue,
    token_output: UsageValue,
    request_count: UsageValue,
    image_input_count: UsageValue,
    image_output_count: UsageValue,
}

impl UsageMeterValues {
    pub fn get(&self, meter: UsageMeter) -> UsageValue {
        match meter {
            UsageMeter::TokenUncachedInput => self.token_uncached_input,
            UsageMeter::TokenCacheWrite => self.token_cache_write,
            UsageMeter::TokenCacheRead => self.token_cache_read,
            UsageMeter::TokenOutput => self.token_output,
            UsageMeter::RequestCount => self.request_count,
            UsageMeter::ImageInputCount => self.image_input_count,
            UsageMeter::ImageOutputCount => self.image_output_count,
        }
    }

    fn get_mut(&mut self, meter: UsageMeter) -> &mut UsageValue {
        match meter {
            UsageMeter::TokenUncachedInput => &mut self.token_uncached_input,
            UsageMeter::TokenCacheWrite => &mut self.token_cache_write,
            UsageMeter::TokenCacheRead => &mut self.token_cache_read,
            UsageMeter::TokenOutput => &mut self.token_output,
            UsageMeter::RequestCount => &mut self.request_count,
            UsageMeter::ImageInputCount => &mut self.image_input_count,
            UsageMeter::ImageOutputCount => &mut self.image_output_count,
        }
    }

    fn for_profile(profile: UsageProducerProfile) -> Self {
        let value = |meter| {
            if profile.is_meter_applicable(meter) {
                UsageValue::Unavailable
            } else {
                UsageValue::NotApplicable
            }
        };
        Self {
            token_uncached_input: value(UsageMeter::TokenUncachedInput),
            token_cache_write: value(UsageMeter::TokenCacheWrite),
            token_cache_read: value(UsageMeter::TokenCacheRead),
            token_output: value(UsageMeter::TokenOutput),
            request_count: UsageValue::Known {
                quantity: UsageQuantity(1),
                source: UsageEvidenceSource::DerivedExact,
            },
            image_input_count: value(UsageMeter::ImageInputCount),
            image_output_count: value(UsageMeter::ImageOutputCount),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageDetailValues {
    reasoning_output_tokens: UsageValue,
    image_input_tokens: UsageValue,
    image_output_tokens: UsageValue,
}

impl UsageDetailValues {
    pub fn get(&self, detail: UsageDetail) -> UsageValue {
        match detail {
            UsageDetail::ReasoningOutputTokens => self.reasoning_output_tokens,
            UsageDetail::ImageInputTokens => self.image_input_tokens,
            UsageDetail::ImageOutputTokens => self.image_output_tokens,
        }
    }

    fn get_mut(&mut self, detail: UsageDetail) -> &mut UsageValue {
        match detail {
            UsageDetail::ReasoningOutputTokens => &mut self.reasoning_output_tokens,
            UsageDetail::ImageInputTokens => &mut self.image_input_tokens,
            UsageDetail::ImageOutputTokens => &mut self.image_output_tokens,
        }
    }

    fn for_profile(profile: UsageProducerProfile) -> Self {
        let value = |detail| {
            if profile.is_detail_applicable(detail) {
                UsageValue::Unavailable
            } else {
                UsageValue::NotApplicable
            }
        };
        Self {
            reasoning_output_tokens: value(UsageDetail::ReasoningOutputTokens),
            image_input_tokens: value(UsageDetail::ImageInputTokens),
            image_output_tokens: value(UsageDetail::ImageOutputTokens),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsageIssueReason {
    ExpectedFieldMissing,
    MalformedValue,
    ArithmeticOverflow,
    ComponentConflict,
    SnapshotRegression,
    TerminalUsageNotObserved,
}

impl UsageIssueReason {
    pub const ALL: [Self; 6] = [
        Self::ExpectedFieldMissing,
        Self::MalformedValue,
        Self::ArithmeticOverflow,
        Self::ComponentConflict,
        Self::SnapshotRegression,
        Self::TerminalUsageNotObserved,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ExpectedFieldMissing => "EXPECTED_FIELD_MISSING",
            Self::MalformedValue => "MALFORMED_VALUE",
            Self::ArithmeticOverflow => "ARITHMETIC_OVERFLOW",
            Self::ComponentConflict => "COMPONENT_CONFLICT",
            Self::SnapshotRegression => "SNAPSHOT_REGRESSION",
            Self::TerminalUsageNotObserved => "TERMINAL_USAGE_NOT_OBSERVED",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageObservationIssue {
    pub reason: UsageIssueReason,
    pub affected_fields: UsageFieldSet,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsageObservation {
    profile: UsageProducerProfile,
    meters: UsageMeterValues,
    details: UsageDetailValues,
    issues: Vec<UsageObservationIssue>,
}

impl UsageObservation {
    /// Starts a fact draft at the real upstream dispatch boundary.
    /// `request.count` is therefore fixed to one with exact derived evidence.
    pub fn dispatched(profile: UsageProducerProfile) -> Self {
        Self {
            profile,
            meters: UsageMeterValues::for_profile(profile),
            details: UsageDetailValues::for_profile(profile),
            issues: Vec::new(),
        }
    }

    pub const fn profile(&self) -> UsageProducerProfile {
        self.profile
    }

    pub const fn meters(&self) -> &UsageMeterValues {
        &self.meters
    }

    pub const fn details(&self) -> &UsageDetailValues {
        &self.details
    }

    pub fn issues(&self) -> &[UsageObservationIssue] {
        &self.issues
    }

    pub fn observe_meter(
        &mut self,
        meter: UsageMeter,
        quantity: i64,
        source: UsageEvidenceSource,
    ) -> Result<(), UsageDomainError> {
        let next = UsageValue::known(quantity, source)?;
        observe_value(self.meters.get_mut(meter), UsageField::Meter(meter), next)
    }

    pub fn observe_detail(
        &mut self,
        detail: UsageDetail,
        quantity: i64,
        source: UsageEvidenceSource,
    ) -> Result<(), UsageDomainError> {
        let next = UsageValue::known(quantity, source)?;
        observe_value(
            self.details.get_mut(detail),
            UsageField::Detail(detail),
            next,
        )
    }

    pub(crate) fn replace_meter(
        &mut self,
        meter: UsageMeter,
        quantity: i64,
        source: UsageEvidenceSource,
    ) -> Result<(), UsageDomainError> {
        let next = UsageValue::known(quantity, source)?;
        replace_value(self.meters.get_mut(meter), UsageField::Meter(meter), next)
    }

    pub(crate) fn replace_detail(
        &mut self,
        detail: UsageDetail,
        quantity: i64,
        source: UsageEvidenceSource,
    ) -> Result<(), UsageDomainError> {
        let next = UsageValue::known(quantity, source)?;
        replace_value(
            self.details.get_mut(detail),
            UsageField::Detail(detail),
            next,
        )
    }

    pub fn degrade(
        &mut self,
        field: UsageField,
        reason: UsageIssueReason,
    ) -> Result<(), UsageDomainError> {
        let value = match field {
            UsageField::Meter(meter) => self.meters.get_mut(meter),
            UsageField::Detail(detail) => self.details.get_mut(detail),
        };
        if !value.is_applicable() {
            return Err(UsageDomainError::NotApplicable(field));
        }
        *value = UsageValue::Unavailable;
        if let Some(issue) = self.issues.iter_mut().find(|issue| issue.reason == reason) {
            issue.affected_fields = issue
                .affected_fields
                .union(UsageFieldSet::from_field(field));
        } else {
            self.issues.push(UsageObservationIssue {
                reason,
                affected_fields: UsageFieldSet::from_field(field),
            });
        }
        Ok(())
    }

    pub(crate) fn into_parts(
        self,
    ) -> (
        UsageProducerProfile,
        UsageMeterValues,
        UsageDetailValues,
        Vec<UsageObservationIssue>,
    ) {
        (self.profile, self.meters, self.details, self.issues)
    }
}

fn observe_value(
    current: &mut UsageValue,
    field: UsageField,
    next: UsageValue,
) -> Result<(), UsageDomainError> {
    match *current {
        UsageValue::NotApplicable => Err(UsageDomainError::NotApplicable(field)),
        UsageValue::Unavailable => {
            *current = next;
            Ok(())
        }
        existing if existing == next => Ok(()),
        existing => Err(UsageDomainError::ObservationConflict {
            field,
            existing,
            observed: next,
        }),
    }
}

fn replace_value(
    current: &mut UsageValue,
    field: UsageField,
    next: UsageValue,
) -> Result<(), UsageDomainError> {
    match *current {
        UsageValue::NotApplicable => Err(UsageDomainError::NotApplicable(field)),
        UsageValue::Unavailable => {
            *current = next;
            Ok(())
        }
        existing => match (existing.quantity(), next.quantity()) {
            (Some(existing_quantity), Some(next_quantity))
                if next_quantity >= existing_quantity =>
            {
                *current = next;
                Ok(())
            }
            _ => Err(UsageDomainError::ObservationConflict {
                field,
                existing,
                observed: next,
            }),
        },
    }
}

pub fn checked_sum(
    quantities: impl IntoIterator<Item = UsageQuantity>,
) -> Result<UsageQuantity, UsageDomainError> {
    quantities
        .into_iter()
        .try_fold(0_i64, |total, quantity| {
            total
                .checked_add(quantity.get())
                .ok_or(UsageDomainError::ArithmeticOverflow)
        })
        .and_then(UsageQuantity::new)
}

pub fn checked_difference(
    total: UsageQuantity,
    components: impl IntoIterator<Item = UsageQuantity>,
) -> Result<UsageQuantity, UsageDomainError> {
    let component_sum = checked_sum(components)?;
    let difference = total
        .get()
        .checked_sub(component_sum.get())
        .ok_or(UsageDomainError::ArithmeticOverflow)?;
    if difference < 0 {
        return Err(UsageDomainError::ComponentsExceedTotal {
            total: total.get(),
            components: component_sum.get(),
        });
    }
    UsageQuantity::new(difference)
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum UsageDomainError {
    #[error("unsupported usage fact schema version {0}")]
    UnsupportedSchemaVersion(u16),
    #[error("persisted usage billability does not match its producer profile")]
    BillabilityMismatch,
    #[error("persisted usage completeness does not match its field states")]
    CompletenessMismatch,
    #[error("persisted usage applicability does not match field {0}")]
    PersistedApplicabilityMismatch(UsageField),
    #[error("usage producer profile mismatch: expected {expected}, observed {observed}")]
    ProducerProfileMismatch {
        expected: UsageProducerProfile,
        observed: UsageProducerProfile,
    },
    #[error("usage quantity must be non-negative, got {0}")]
    NegativeQuantity(i64),
    #[error("UNAVAILABLE cannot accompany a known quantity")]
    UnavailableSourceForKnownQuantity,
    #[error("usage field {0} is not applicable to this producer profile")]
    NotApplicable(UsageField),
    #[error("conflicting observations for {field}: existing={existing:?}, observed={observed:?}")]
    ObservationConflict {
        field: UsageField,
        existing: UsageValue,
        observed: UsageValue,
    },
    #[error("usage arithmetic overflow")]
    ArithmeticOverflow,
    #[error("usage components {components} exceed total {total}")]
    ComponentsExceedTotal { total: i64, components: i64 },
    #[error("request.count must equal 1 with DERIVED_EXACT evidence")]
    InvalidRequestCount,
    #[error("detail {detail} quantity {detail_quantity} exceeds parent quantity {parent_quantity}")]
    DetailExceedsParent {
        detail: UsageDetail,
        detail_quantity: i64,
        parent_quantity: i64,
    },
}
