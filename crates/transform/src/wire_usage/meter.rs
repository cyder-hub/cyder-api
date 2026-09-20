use std::{fmt, str::FromStr};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use thiserror::Error;

use super::WireUsageProfile;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum WireMeter {
    TokenUncachedInput,
    TokenCacheWrite,
    TokenCacheRead,
    TokenOutput,
    RequestCount,
    ImageInputCount,
    ImageOutputCount,
}

impl WireMeter {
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

    pub const fn metadata(self) -> &'static WireMeterMetadata {
        &WIRE_METER_DEFINITIONS[self.index()]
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

impl fmt::Display for WireMeter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("unsupported usage meter key `{0}`")]
pub struct WireMeterParseError(String);

impl FromStr for WireMeter {
    type Err = WireMeterParseError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|meter| meter.as_str() == value)
            .ok_or_else(|| WireMeterParseError(value.to_owned()))
    }
}

impl Serialize for WireMeter {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for WireMeter {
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
pub enum WireDetail {
    ReasoningOutputTokens,
    ImageInputTokens,
    ImageOutputTokens,
}

impl WireDetail {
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

    pub const fn metadata(self) -> &'static WireDetailMetadata {
        &WIRE_DETAIL_DEFINITIONS[self.index()]
    }

    pub const fn index(self) -> usize {
        match self {
            Self::ReasoningOutputTokens => 0,
            Self::ImageInputTokens => 1,
            Self::ImageOutputTokens => 2,
        }
    }
}

impl fmt::Display for WireDetail {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("unsupported usage detail key `{0}`")]
pub struct WireDetailParseError(String);

impl FromStr for WireDetail {
    type Err = WireDetailParseError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|detail| detail.as_str() == value)
            .ok_or_else(|| WireDetailParseError(value.to_owned()))
    }
}

impl Serialize for WireDetail {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for WireDetail {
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
pub enum WireField {
    Meter(WireMeter),
    Detail(WireDetail),
}

impl WireField {
    pub const ALL: [Self; 10] = [
        Self::Meter(WireMeter::TokenUncachedInput),
        Self::Meter(WireMeter::TokenCacheWrite),
        Self::Meter(WireMeter::TokenCacheRead),
        Self::Meter(WireMeter::TokenOutput),
        Self::Meter(WireMeter::RequestCount),
        Self::Meter(WireMeter::ImageInputCount),
        Self::Meter(WireMeter::ImageOutputCount),
        Self::Detail(WireDetail::ReasoningOutputTokens),
        Self::Detail(WireDetail::ImageInputTokens),
        Self::Detail(WireDetail::ImageOutputTokens),
    ];

    pub const fn bit(self) -> u16 {
        match self {
            Self::Meter(meter) => 1 << meter.index(),
            Self::Detail(detail) => 1 << (WireMeter::ALL.len() + detail.index()),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Meter(meter) => meter.as_str(),
            Self::Detail(detail) => detail.as_str(),
        }
    }
}

impl fmt::Display for WireField {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl From<WireMeter> for WireField {
    fn from(value: WireMeter) -> Self {
        Self::Meter(value)
    }
}

impl From<WireDetail> for WireField {
    fn from(value: WireDetail) -> Self {
        Self::Detail(value)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct WireFieldSet(u16);

impl WireFieldSet {
    const VALID_MASK: u16 = (1 << WireField::ALL.len()) - 1;

    pub const fn empty() -> Self {
        Self(0)
    }

    pub const fn from_field(field: WireField) -> Self {
        Self(field.bit())
    }

    pub fn from_fields(fields: impl IntoIterator<Item = WireField>) -> Self {
        fields
            .into_iter()
            .fold(Self::empty(), |set, field| set.with(field))
    }

    pub const fn bits(self) -> u16 {
        self.0
    }

    pub fn try_from_bits(bits: u16) -> Result<Self, WireFieldSetError> {
        if bits == 0 || bits & !Self::VALID_MASK != 0 {
            return Err(WireFieldSetError(bits));
        }
        Ok(Self(bits))
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn contains(self, field: WireField) -> bool {
        self.0 & field.bit() != 0
    }

    pub const fn with(self, field: WireField) -> Self {
        Self(self.0 | field.bit())
    }

    pub const fn union(self, other: Self) -> Self {
        Self((self.0 | other.0) & Self::VALID_MASK)
    }

    pub fn fields(self) -> impl Iterator<Item = WireField> {
        WireField::ALL
            .into_iter()
            .filter(move |field| self.contains(*field))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
#[error("invalid usage field mask {0}")]
pub struct WireFieldSetError(u16);

impl<'de> Deserialize<'de> for WireFieldSet {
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
pub enum WireUnit {
    Token,
    Request,
    Image,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WireRatingRole {
    RatingMeter,
    NonAdditiveDetail,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WireProducer {
    WireUsage,
    UpstreamDispatch,
    MaterializedRequest,
    MaterializedResponse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WireMeterMetadata {
    pub meter: WireMeter,
    pub key: &'static str,
    pub column_stem: &'static str,
    pub unit: WireUnit,
    pub rating_role: WireRatingRole,
    pub producer: WireProducer,
}

impl WireMeterMetadata {
    pub const fn is_applicable(self, profile: WireUsageProfile) -> bool {
        profile.is_meter_applicable(self.meter)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WireDetailMetadata {
    pub detail: WireDetail,
    pub key: &'static str,
    pub column_stem: &'static str,
    pub unit: WireUnit,
    pub rating_role: WireRatingRole,
    pub producer: WireProducer,
}

impl WireDetailMetadata {
    pub const fn is_applicable(self, profile: WireUsageProfile) -> bool {
        profile.is_detail_applicable(self.detail)
    }
}

pub const WIRE_METER_DEFINITIONS: [WireMeterMetadata; 7] = [
    meter_metadata(
        WireMeter::TokenUncachedInput,
        "token_uncached_input",
        WireUnit::Token,
        WireProducer::WireUsage,
    ),
    meter_metadata(
        WireMeter::TokenCacheWrite,
        "token_cache_write",
        WireUnit::Token,
        WireProducer::WireUsage,
    ),
    meter_metadata(
        WireMeter::TokenCacheRead,
        "token_cache_read",
        WireUnit::Token,
        WireProducer::WireUsage,
    ),
    meter_metadata(
        WireMeter::TokenOutput,
        "token_output",
        WireUnit::Token,
        WireProducer::WireUsage,
    ),
    meter_metadata(
        WireMeter::RequestCount,
        "request_count",
        WireUnit::Request,
        WireProducer::UpstreamDispatch,
    ),
    meter_metadata(
        WireMeter::ImageInputCount,
        "image_input_count",
        WireUnit::Image,
        WireProducer::MaterializedRequest,
    ),
    meter_metadata(
        WireMeter::ImageOutputCount,
        "image_output_count",
        WireUnit::Image,
        WireProducer::MaterializedResponse,
    ),
];

const fn meter_metadata(
    meter: WireMeter,
    column_stem: &'static str,
    unit: WireUnit,
    producer: WireProducer,
) -> WireMeterMetadata {
    WireMeterMetadata {
        meter,
        key: meter.as_str(),
        column_stem,
        unit,
        rating_role: WireRatingRole::RatingMeter,
        producer,
    }
}

pub const WIRE_DETAIL_DEFINITIONS: [WireDetailMetadata; 3] = [
    detail_metadata(WireDetail::ReasoningOutputTokens, "reasoning_output_tokens"),
    detail_metadata(WireDetail::ImageInputTokens, "image_input_tokens"),
    detail_metadata(WireDetail::ImageOutputTokens, "image_output_tokens"),
];

const fn detail_metadata(detail: WireDetail, column_stem: &'static str) -> WireDetailMetadata {
    WireDetailMetadata {
        detail,
        key: detail.as_str(),
        column_stem,
        unit: WireUnit::Token,
        rating_role: WireRatingRole::NonAdditiveDetail,
        producer: WireProducer::WireUsage,
    }
}
