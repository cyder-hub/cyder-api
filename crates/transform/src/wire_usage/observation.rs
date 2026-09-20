use serde::{Deserialize, Deserializer, Serialize, Serializer, de, ser::SerializeStruct};
use thiserror::Error;

use super::{WireDetail, WireField, WireFieldSet, WireMeter, WireUsageProfile};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct WireQuantity(i64);

impl WireQuantity {
    pub fn new(value: i64) -> Result<Self, WireUsageError> {
        if value < 0 {
            return Err(WireUsageError::NegativeQuantity(value));
        }
        Ok(Self(value))
    }

    pub const fn get(self) -> i64 {
        self.0
    }
}

impl TryFrom<i64> for WireQuantity {
    type Error = WireUsageError;

    fn try_from(value: i64) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<WireQuantity> for i64 {
    fn from(value: WireQuantity) -> Self {
        value.get()
    }
}

impl<'de> Deserialize<'de> for WireQuantity {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Self::new(i64::deserialize(deserializer)?).map_err(de::Error::custom)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WireEvidenceSource {
    ProviderReported,
    DerivedExact,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WireValue {
    NotApplicable,
    Unavailable,
    Known {
        quantity: WireQuantity,
        source: WireEvidenceSource,
    },
}

impl WireValue {
    pub const fn not_applicable() -> Self {
        Self::NotApplicable
    }

    pub const fn unavailable() -> Self {
        Self::Unavailable
    }

    pub fn known(quantity: i64, source: WireEvidenceSource) -> Result<Self, WireUsageError> {
        if source == WireEvidenceSource::Unavailable {
            return Err(WireUsageError::UnavailableSourceForKnownQuantity);
        }
        Ok(Self::Known {
            quantity: WireQuantity::new(quantity)?,
            source,
        })
    }

    pub const fn quantity(self) -> Option<i64> {
        match self {
            Self::Known { quantity, .. } => Some(quantity.get()),
            Self::NotApplicable | Self::Unavailable => None,
        }
    }

    pub const fn source(self) -> Option<WireEvidenceSource> {
        match self {
            Self::NotApplicable => None,
            Self::Unavailable => Some(WireEvidenceSource::Unavailable),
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

impl Serialize for WireValue {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            Self::NotApplicable => serializer.serialize_none(),
            Self::Unavailable => {
                let mut state = serializer.serialize_struct("UsageEvidence", 2)?;
                state.serialize_field("quantity", &Option::<i64>::None)?;
                state.serialize_field("source", &WireEvidenceSource::Unavailable)?;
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

impl<'de> Deserialize<'de> for WireValue {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Evidence {
            quantity: Option<i64>,
            source: WireEvidenceSource,
        }

        let evidence = Option::<Evidence>::deserialize(deserializer)?;
        match evidence {
            None => Ok(Self::NotApplicable),
            Some(Evidence {
                quantity: None,
                source: WireEvidenceSource::Unavailable,
            }) => Ok(Self::Unavailable),
            Some(Evidence {
                quantity: Some(quantity),
                source,
            }) if source != WireEvidenceSource::Unavailable => {
                Self::known(quantity, source).map_err(de::Error::custom)
            }
            Some(_) => Err(de::Error::custom(
                "usage quantity/source combination is invalid",
            )),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireMeterValues {
    token_uncached_input: WireValue,
    token_cache_write: WireValue,
    token_cache_read: WireValue,
    token_output: WireValue,
    request_count: WireValue,
    image_input_count: WireValue,
    image_output_count: WireValue,
}

impl WireMeterValues {
    pub fn get(&self, meter: WireMeter) -> WireValue {
        match meter {
            WireMeter::TokenUncachedInput => self.token_uncached_input,
            WireMeter::TokenCacheWrite => self.token_cache_write,
            WireMeter::TokenCacheRead => self.token_cache_read,
            WireMeter::TokenOutput => self.token_output,
            WireMeter::RequestCount => self.request_count,
            WireMeter::ImageInputCount => self.image_input_count,
            WireMeter::ImageOutputCount => self.image_output_count,
        }
    }

    fn get_mut(&mut self, meter: WireMeter) -> &mut WireValue {
        match meter {
            WireMeter::TokenUncachedInput => &mut self.token_uncached_input,
            WireMeter::TokenCacheWrite => &mut self.token_cache_write,
            WireMeter::TokenCacheRead => &mut self.token_cache_read,
            WireMeter::TokenOutput => &mut self.token_output,
            WireMeter::RequestCount => &mut self.request_count,
            WireMeter::ImageInputCount => &mut self.image_input_count,
            WireMeter::ImageOutputCount => &mut self.image_output_count,
        }
    }

    fn for_profile(profile: WireUsageProfile) -> Self {
        let value = |meter| {
            if profile.is_meter_applicable(meter) {
                WireValue::Unavailable
            } else {
                WireValue::NotApplicable
            }
        };
        Self {
            token_uncached_input: value(WireMeter::TokenUncachedInput),
            token_cache_write: value(WireMeter::TokenCacheWrite),
            token_cache_read: value(WireMeter::TokenCacheRead),
            token_output: value(WireMeter::TokenOutput),
            request_count: WireValue::Known {
                quantity: WireQuantity(1),
                source: WireEvidenceSource::DerivedExact,
            },
            image_input_count: value(WireMeter::ImageInputCount),
            image_output_count: value(WireMeter::ImageOutputCount),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireDetailValues {
    reasoning_output_tokens: WireValue,
    image_input_tokens: WireValue,
    image_output_tokens: WireValue,
}

impl WireDetailValues {
    pub fn get(&self, detail: WireDetail) -> WireValue {
        match detail {
            WireDetail::ReasoningOutputTokens => self.reasoning_output_tokens,
            WireDetail::ImageInputTokens => self.image_input_tokens,
            WireDetail::ImageOutputTokens => self.image_output_tokens,
        }
    }

    fn get_mut(&mut self, detail: WireDetail) -> &mut WireValue {
        match detail {
            WireDetail::ReasoningOutputTokens => &mut self.reasoning_output_tokens,
            WireDetail::ImageInputTokens => &mut self.image_input_tokens,
            WireDetail::ImageOutputTokens => &mut self.image_output_tokens,
        }
    }

    fn for_profile(profile: WireUsageProfile) -> Self {
        let value = |detail| {
            if profile.is_detail_applicable(detail) {
                WireValue::Unavailable
            } else {
                WireValue::NotApplicable
            }
        };
        Self {
            reasoning_output_tokens: value(WireDetail::ReasoningOutputTokens),
            image_input_tokens: value(WireDetail::ImageInputTokens),
            image_output_tokens: value(WireDetail::ImageOutputTokens),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WireIssueReason {
    ExpectedFieldMissing,
    MalformedValue,
    ArithmeticOverflow,
    ComponentConflict,
    SnapshotRegression,
    TerminalUsageNotObserved,
}

impl WireIssueReason {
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
pub struct WireObservationIssue {
    pub reason: WireIssueReason,
    pub affected_fields: WireFieldSet,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WireUsageObservation {
    profile: WireUsageProfile,
    meters: WireMeterValues,
    details: WireDetailValues,
    issues: Vec<WireObservationIssue>,
}

impl WireUsageObservation {
    /// Starts a fact draft at the real upstream dispatch boundary.
    /// `request.count` is therefore fixed to one with exact derived evidence.
    pub fn dispatched(profile: WireUsageProfile) -> Self {
        Self {
            profile,
            meters: WireMeterValues::for_profile(profile),
            details: WireDetailValues::for_profile(profile),
            issues: Vec::new(),
        }
    }

    pub const fn profile(&self) -> WireUsageProfile {
        self.profile
    }

    pub const fn meters(&self) -> &WireMeterValues {
        &self.meters
    }

    pub const fn details(&self) -> &WireDetailValues {
        &self.details
    }

    pub fn issues(&self) -> &[WireObservationIssue] {
        &self.issues
    }

    pub fn observe_meter(
        &mut self,
        meter: WireMeter,
        quantity: i64,
        source: WireEvidenceSource,
    ) -> Result<(), WireUsageError> {
        let next = WireValue::known(quantity, source)?;
        observe_value(self.meters.get_mut(meter), WireField::Meter(meter), next)
    }

    pub fn observe_detail(
        &mut self,
        detail: WireDetail,
        quantity: i64,
        source: WireEvidenceSource,
    ) -> Result<(), WireUsageError> {
        let next = WireValue::known(quantity, source)?;
        observe_value(
            self.details.get_mut(detail),
            WireField::Detail(detail),
            next,
        )
    }

    pub fn replace_meter(
        &mut self,
        meter: WireMeter,
        quantity: i64,
        source: WireEvidenceSource,
    ) -> Result<(), WireUsageError> {
        let next = WireValue::known(quantity, source)?;
        replace_value(self.meters.get_mut(meter), WireField::Meter(meter), next)
    }

    pub fn replace_detail(
        &mut self,
        detail: WireDetail,
        quantity: i64,
        source: WireEvidenceSource,
    ) -> Result<(), WireUsageError> {
        let next = WireValue::known(quantity, source)?;
        replace_value(
            self.details.get_mut(detail),
            WireField::Detail(detail),
            next,
        )
    }

    pub fn degrade(
        &mut self,
        field: WireField,
        reason: WireIssueReason,
    ) -> Result<(), WireUsageError> {
        let value = match field {
            WireField::Meter(meter) => self.meters.get_mut(meter),
            WireField::Detail(detail) => self.details.get_mut(detail),
        };
        if !value.is_applicable() {
            return Err(WireUsageError::NotApplicable(field));
        }
        *value = WireValue::Unavailable;
        if let Some(issue) = self.issues.iter_mut().find(|issue| issue.reason == reason) {
            issue.affected_fields = issue.affected_fields.union(WireFieldSet::from_field(field));
        } else {
            self.issues.push(WireObservationIssue {
                reason,
                affected_fields: WireFieldSet::from_field(field),
            });
        }
        Ok(())
    }

    pub(crate) fn into_parts(
        self,
    ) -> (
        WireUsageProfile,
        WireMeterValues,
        WireDetailValues,
        Vec<WireObservationIssue>,
    ) {
        (self.profile, self.meters, self.details, self.issues)
    }
}

fn observe_value(
    current: &mut WireValue,
    field: WireField,
    next: WireValue,
) -> Result<(), WireUsageError> {
    match *current {
        WireValue::NotApplicable => Err(WireUsageError::NotApplicable(field)),
        WireValue::Unavailable => {
            *current = next;
            Ok(())
        }
        existing if existing == next => Ok(()),
        existing => Err(WireUsageError::ObservationConflict {
            field,
            existing,
            observed: next,
        }),
    }
}

fn replace_value(
    current: &mut WireValue,
    field: WireField,
    next: WireValue,
) -> Result<(), WireUsageError> {
    match *current {
        WireValue::NotApplicable => Err(WireUsageError::NotApplicable(field)),
        WireValue::Unavailable => {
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
            _ => Err(WireUsageError::ObservationConflict {
                field,
                existing,
                observed: next,
            }),
        },
    }
}

pub fn checked_sum(
    quantities: impl IntoIterator<Item = WireQuantity>,
) -> Result<WireQuantity, WireUsageError> {
    quantities
        .into_iter()
        .try_fold(0_i64, |total, quantity| {
            total
                .checked_add(quantity.get())
                .ok_or(WireUsageError::ArithmeticOverflow)
        })
        .and_then(WireQuantity::new)
}

pub fn checked_difference(
    total: WireQuantity,
    components: impl IntoIterator<Item = WireQuantity>,
) -> Result<WireQuantity, WireUsageError> {
    let component_sum = checked_sum(components)?;
    let difference = total
        .get()
        .checked_sub(component_sum.get())
        .ok_or(WireUsageError::ArithmeticOverflow)?;
    if difference < 0 {
        return Err(WireUsageError::ComponentsExceedTotal {
            total: total.get(),
            components: component_sum.get(),
        });
    }
    WireQuantity::new(difference)
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum WireUsageError {
    #[error("unsupported usage fact schema version {0}")]
    UnsupportedSchemaVersion(u16),
    #[error("persisted usage billability does not match its producer profile")]
    BillabilityMismatch,
    #[error("persisted usage completeness does not match its field states")]
    CompletenessMismatch,
    #[error("persisted usage applicability does not match field {0}")]
    PersistedApplicabilityMismatch(WireField),
    #[error("usage producer profile mismatch: expected {expected}, observed {observed}")]
    ProducerProfileMismatch {
        expected: WireUsageProfile,
        observed: WireUsageProfile,
    },
    #[error("usage quantity must be non-negative, got {0}")]
    NegativeQuantity(i64),
    #[error("UNAVAILABLE cannot accompany a known quantity")]
    UnavailableSourceForKnownQuantity,
    #[error("usage field {0} is not applicable to this producer profile")]
    NotApplicable(WireField),
    #[error("conflicting observations for {field}: existing={existing:?}, observed={observed:?}")]
    ObservationConflict {
        field: WireField,
        existing: WireValue,
        observed: WireValue,
    },
    #[error("usage arithmetic overflow")]
    ArithmeticOverflow,
    #[error("usage components {components} exceed total {total}")]
    ComponentsExceedTotal { total: i64, components: i64 },
    #[error("request.count must equal 1 with DERIVED_EXACT evidence")]
    InvalidRequestCount,
    #[error("detail {detail} quantity {detail_quantity} exceeds parent quantity {parent_quantity}")]
    DetailExceedsParent {
        detail: WireDetail,
        detail_quantity: i64,
        parent_quantity: i64,
    },
}
