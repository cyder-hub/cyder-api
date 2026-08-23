use std::{fmt, str::FromStr};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use thiserror::Error;

use super::UsageProducerProfile;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum UsageMeter {
    TokenUncachedInput,
    TokenCacheWrite,
    TokenCacheRead,
    TokenOutput,
    RequestCount,
    ImageInputCount,
    ImageOutputCount,
}

impl UsageMeter {
    pub const ALL: [Self; 7] = [
        Self::TokenUncachedInput,
        Self::TokenCacheWrite,
        Self::TokenCacheRead,
        Self::TokenOutput,
        Self::RequestCount,
        Self::ImageInputCount,
        Self::ImageOutputCount,
    ];

    pub const TOKEN_METERS: [Self; 4] = [
        Self::TokenUncachedInput,
        Self::TokenCacheWrite,
        Self::TokenCacheRead,
        Self::TokenOutput,
    ];

    pub const INPUT_TOKEN_METERS: [Self; 3] = [
        Self::TokenUncachedInput,
        Self::TokenCacheWrite,
        Self::TokenCacheRead,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TokenUncachedInput => "token.uncached_input",
            Self::TokenCacheWrite => "token.cache_write",
            Self::TokenCacheRead => "token.cache_read",
            Self::TokenOutput => "token.output",
            Self::RequestCount => "request.count",
            Self::ImageInputCount => "image.input_count",
            Self::ImageOutputCount => "image.output_count",
        }
    }

    pub const fn metadata(self) -> &'static UsageMeterMetadata {
        &RATING_METER_REGISTRY[self.index()]
    }

    pub const fn index(self) -> usize {
        match self {
            Self::TokenUncachedInput => 0,
            Self::TokenCacheWrite => 1,
            Self::TokenCacheRead => 2,
            Self::TokenOutput => 3,
            Self::RequestCount => 4,
            Self::ImageInputCount => 5,
            Self::ImageOutputCount => 6,
        }
    }
}

impl fmt::Display for UsageMeter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("unsupported usage meter key `{0}`")]
pub struct UsageMeterParseError(String);

impl FromStr for UsageMeter {
    type Err = UsageMeterParseError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|meter| meter.as_str() == value)
            .ok_or_else(|| UsageMeterParseError(value.to_owned()))
    }
}

impl Serialize for UsageMeter {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for UsageMeter {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        String::deserialize(deserializer)?
            .parse()
            .map_err(de::Error::custom)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum UsageDetail {
    ReasoningOutputTokens,
    ImageInputTokens,
    ImageOutputTokens,
}

impl UsageDetail {
    pub const ALL: [Self; 3] = [
        Self::ReasoningOutputTokens,
        Self::ImageInputTokens,
        Self::ImageOutputTokens,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReasoningOutputTokens => "reasoning_output_tokens",
            Self::ImageInputTokens => "image_input_tokens",
            Self::ImageOutputTokens => "image_output_tokens",
        }
    }

    pub const fn metadata(self) -> &'static UsageDetailMetadata {
        &DETAIL_REGISTRY[self.index()]
    }

    pub const fn index(self) -> usize {
        match self {
            Self::ReasoningOutputTokens => 0,
            Self::ImageInputTokens => 1,
            Self::ImageOutputTokens => 2,
        }
    }
}

impl fmt::Display for UsageDetail {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("unsupported usage detail key `{0}`")]
pub struct UsageDetailParseError(String);

impl FromStr for UsageDetail {
    type Err = UsageDetailParseError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|detail| detail.as_str() == value)
            .ok_or_else(|| UsageDetailParseError(value.to_owned()))
    }
}

impl Serialize for UsageDetail {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for UsageDetail {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        String::deserialize(deserializer)?
            .parse()
            .map_err(de::Error::custom)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UsageField {
    Meter(UsageMeter),
    Detail(UsageDetail),
}

impl UsageField {
    pub const ALL: [Self; 10] = [
        Self::Meter(UsageMeter::TokenUncachedInput),
        Self::Meter(UsageMeter::TokenCacheWrite),
        Self::Meter(UsageMeter::TokenCacheRead),
        Self::Meter(UsageMeter::TokenOutput),
        Self::Meter(UsageMeter::RequestCount),
        Self::Meter(UsageMeter::ImageInputCount),
        Self::Meter(UsageMeter::ImageOutputCount),
        Self::Detail(UsageDetail::ReasoningOutputTokens),
        Self::Detail(UsageDetail::ImageInputTokens),
        Self::Detail(UsageDetail::ImageOutputTokens),
    ];

    pub const fn bit(self) -> u16 {
        match self {
            Self::Meter(meter) => 1 << meter.index(),
            Self::Detail(detail) => 1 << (UsageMeter::ALL.len() + detail.index()),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Meter(meter) => meter.as_str(),
            Self::Detail(detail) => detail.as_str(),
        }
    }
}

impl fmt::Display for UsageField {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl From<UsageMeter> for UsageField {
    fn from(value: UsageMeter) -> Self {
        Self::Meter(value)
    }
}

impl From<UsageDetail> for UsageField {
    fn from(value: UsageDetail) -> Self {
        Self::Detail(value)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct UsageFieldSet(u16);

impl UsageFieldSet {
    const VALID_MASK: u16 = (1 << UsageField::ALL.len()) - 1;

    pub const fn empty() -> Self {
        Self(0)
    }

    pub const fn from_field(field: UsageField) -> Self {
        Self(field.bit())
    }

    pub fn from_fields(fields: impl IntoIterator<Item = UsageField>) -> Self {
        fields
            .into_iter()
            .fold(Self::empty(), |set, field| set.with(field))
    }

    pub const fn bits(self) -> u16 {
        self.0
    }

    pub fn try_from_bits(bits: u16) -> Result<Self, UsageFieldSetError> {
        if bits == 0 || bits & !Self::VALID_MASK != 0 {
            return Err(UsageFieldSetError(bits));
        }
        Ok(Self(bits))
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn contains(self, field: UsageField) -> bool {
        self.0 & field.bit() != 0
    }

    pub const fn with(self, field: UsageField) -> Self {
        Self(self.0 | field.bit())
    }

    pub const fn union(self, other: Self) -> Self {
        Self((self.0 | other.0) & Self::VALID_MASK)
    }

    pub fn fields(self) -> impl Iterator<Item = UsageField> {
        UsageField::ALL
            .into_iter()
            .filter(move |field| self.contains(*field))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
#[error("invalid usage field mask {0}")]
pub struct UsageFieldSetError(u16);

impl<'de> Deserialize<'de> for UsageFieldSet {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let bits = u16::deserialize(deserializer)?;
        if bits & !Self::VALID_MASK != 0 {
            return Err(de::Error::custom("usage field mask contains unknown bits"));
        }
        Ok(Self(bits))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsageUnit {
    Token,
    Request,
    Image,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsageRatingRole {
    RatingMeter,
    NonAdditiveDetail,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsageProducer {
    WireUsage,
    UpstreamDispatch,
    MaterializedRequest,
    MaterializedResponse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UsageMeterMetadata {
    pub meter: UsageMeter,
    pub key: &'static str,
    pub column_stem: &'static str,
    pub unit: UsageUnit,
    pub rating_role: UsageRatingRole,
    pub producer: UsageProducer,
}

impl UsageMeterMetadata {
    pub const fn is_applicable(self, profile: UsageProducerProfile) -> bool {
        profile.is_meter_applicable(self.meter)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UsageDetailMetadata {
    pub detail: UsageDetail,
    pub key: &'static str,
    pub column_stem: &'static str,
    pub unit: UsageUnit,
    pub rating_role: UsageRatingRole,
    pub producer: UsageProducer,
}

impl UsageDetailMetadata {
    pub const fn is_applicable(self, profile: UsageProducerProfile) -> bool {
        profile.is_detail_applicable(self.detail)
    }
}

pub const RATING_METER_REGISTRY: [UsageMeterMetadata; 7] = [
    meter_metadata(
        UsageMeter::TokenUncachedInput,
        "token_uncached_input",
        UsageUnit::Token,
        UsageProducer::WireUsage,
    ),
    meter_metadata(
        UsageMeter::TokenCacheWrite,
        "token_cache_write",
        UsageUnit::Token,
        UsageProducer::WireUsage,
    ),
    meter_metadata(
        UsageMeter::TokenCacheRead,
        "token_cache_read",
        UsageUnit::Token,
        UsageProducer::WireUsage,
    ),
    meter_metadata(
        UsageMeter::TokenOutput,
        "token_output",
        UsageUnit::Token,
        UsageProducer::WireUsage,
    ),
    meter_metadata(
        UsageMeter::RequestCount,
        "request_count",
        UsageUnit::Request,
        UsageProducer::UpstreamDispatch,
    ),
    meter_metadata(
        UsageMeter::ImageInputCount,
        "image_input_count",
        UsageUnit::Image,
        UsageProducer::MaterializedRequest,
    ),
    meter_metadata(
        UsageMeter::ImageOutputCount,
        "image_output_count",
        UsageUnit::Image,
        UsageProducer::MaterializedResponse,
    ),
];

const fn meter_metadata(
    meter: UsageMeter,
    column_stem: &'static str,
    unit: UsageUnit,
    producer: UsageProducer,
) -> UsageMeterMetadata {
    UsageMeterMetadata {
        meter,
        key: meter.as_str(),
        column_stem,
        unit,
        rating_role: UsageRatingRole::RatingMeter,
        producer,
    }
}

pub const DETAIL_REGISTRY: [UsageDetailMetadata; 3] = [
    detail_metadata(
        UsageDetail::ReasoningOutputTokens,
        "reasoning_output_tokens",
    ),
    detail_metadata(UsageDetail::ImageInputTokens, "image_input_tokens"),
    detail_metadata(UsageDetail::ImageOutputTokens, "image_output_tokens"),
];

const fn detail_metadata(detail: UsageDetail, column_stem: &'static str) -> UsageDetailMetadata {
    UsageDetailMetadata {
        detail,
        key: detail.as_str(),
        column_stem,
        unit: UsageUnit::Token,
        rating_role: UsageRatingRole::NonAdditiveDetail,
        producer: UsageProducer::WireUsage,
    }
}
