use std::{fmt, str::FromStr};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use thiserror::Error;

use crate::schema::enum_def::{RequestOperation, UpstreamProtocol};

use super::{UsageDetail, UsageMeter};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsageBillability {
    Billable,
    NotBillable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsageOperation {
    Generation,
    Embedding,
    Rerank,
    CountTokens,
}

impl TryFrom<RequestOperation> for UsageOperation {
    type Error = UnsupportedUsageOperation;

    fn try_from(value: RequestOperation) -> Result<Self, Self::Error> {
        match value {
            RequestOperation::Generation => Ok(Self::Generation),
            RequestOperation::Embedding => Ok(Self::Embedding),
            RequestOperation::Rerank => Ok(Self::Rerank),
            RequestOperation::CountTokens => Ok(Self::CountTokens),
            RequestOperation::ModelsList => Err(UnsupportedUsageOperation(value)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
#[error("request operation {0:?} does not create a usage fact")]
pub struct UnsupportedUsageOperation(RequestOperation);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UsageProducerProfile {
    OpenAiGeneration,
    OpenAiEmbedding,
    OpenAiRerank,
    ResponsesGeneration,
    AnthropicGeneration,
    GeminiGeneration,
    GeminiCountTokens,
}

impl UsageProducerProfile {
    pub const ALL: [Self; 7] = [
        Self::OpenAiGeneration,
        Self::OpenAiEmbedding,
        Self::OpenAiRerank,
        Self::ResponsesGeneration,
        Self::AnthropicGeneration,
        Self::GeminiGeneration,
        Self::GeminiCountTokens,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OpenAiGeneration => "OPENAI_GENERATION",
            Self::OpenAiEmbedding => "OPENAI_EMBEDDING",
            Self::OpenAiRerank => "OPENAI_RERANK",
            Self::ResponsesGeneration => "RESPONSES_GENERATION",
            Self::AnthropicGeneration => "ANTHROPIC_GENERATION",
            Self::GeminiGeneration => "GEMINI_GENERATION",
            Self::GeminiCountTokens => "GEMINI_COUNT_TOKENS",
        }
    }

    pub fn for_request(
        protocol: UpstreamProtocol,
        operation: RequestOperation,
    ) -> Result<Self, UsageProfileError> {
        let operation = UsageOperation::try_from(operation).map_err(|_| {
            UsageProfileError::UnsupportedPair {
                protocol,
                operation,
            }
        })?;
        match (protocol, operation) {
            (UpstreamProtocol::Openai, UsageOperation::Generation) => Ok(Self::OpenAiGeneration),
            (UpstreamProtocol::Openai, UsageOperation::Embedding) => Ok(Self::OpenAiEmbedding),
            (UpstreamProtocol::Openai, UsageOperation::Rerank) => Ok(Self::OpenAiRerank),
            (UpstreamProtocol::Responses, UsageOperation::Generation) => {
                Ok(Self::ResponsesGeneration)
            }
            (UpstreamProtocol::Anthropic, UsageOperation::Generation) => {
                Ok(Self::AnthropicGeneration)
            }
            (UpstreamProtocol::Gemini, UsageOperation::Generation) => Ok(Self::GeminiGeneration),
            (UpstreamProtocol::Gemini, UsageOperation::CountTokens) => Ok(Self::GeminiCountTokens),
            _ => Err(UsageProfileError::UnsupportedPair {
                protocol,
                operation: match operation {
                    UsageOperation::Generation => RequestOperation::Generation,
                    UsageOperation::Embedding => RequestOperation::Embedding,
                    UsageOperation::Rerank => RequestOperation::Rerank,
                    UsageOperation::CountTokens => RequestOperation::CountTokens,
                },
            }),
        }
    }

    pub const fn protocol(self) -> UpstreamProtocol {
        match self {
            Self::OpenAiGeneration | Self::OpenAiEmbedding | Self::OpenAiRerank => {
                UpstreamProtocol::Openai
            }
            Self::ResponsesGeneration => UpstreamProtocol::Responses,
            Self::AnthropicGeneration => UpstreamProtocol::Anthropic,
            Self::GeminiGeneration | Self::GeminiCountTokens => UpstreamProtocol::Gemini,
        }
    }

    pub const fn operation(self) -> UsageOperation {
        match self {
            Self::OpenAiGeneration
            | Self::ResponsesGeneration
            | Self::AnthropicGeneration
            | Self::GeminiGeneration => UsageOperation::Generation,
            Self::OpenAiEmbedding => UsageOperation::Embedding,
            Self::OpenAiRerank => UsageOperation::Rerank,
            Self::GeminiCountTokens => UsageOperation::CountTokens,
        }
    }

    pub const fn billability(self) -> UsageBillability {
        match self {
            Self::GeminiCountTokens => UsageBillability::NotBillable,
            _ => UsageBillability::Billable,
        }
    }

    pub const fn is_meter_applicable(self, meter: UsageMeter) -> bool {
        match meter {
            UsageMeter::RequestCount | UsageMeter::ImageInputCount => true,
            UsageMeter::TokenUncachedInput => !matches!(self, Self::GeminiCountTokens),
            UsageMeter::TokenCacheWrite => matches!(self, Self::AnthropicGeneration),
            UsageMeter::TokenCacheRead => matches!(
                self,
                Self::OpenAiGeneration
                    | Self::ResponsesGeneration
                    | Self::AnthropicGeneration
                    | Self::GeminiGeneration
            ),
            UsageMeter::TokenOutput | UsageMeter::ImageOutputCount => matches!(
                self,
                Self::OpenAiGeneration
                    | Self::ResponsesGeneration
                    | Self::AnthropicGeneration
                    | Self::GeminiGeneration
            ),
        }
    }

    pub const fn is_detail_applicable(self, detail: UsageDetail) -> bool {
        match detail {
            UsageDetail::ReasoningOutputTokens => matches!(
                self,
                Self::OpenAiGeneration | Self::ResponsesGeneration | Self::GeminiGeneration
            ),
            UsageDetail::ImageInputTokens | UsageDetail::ImageOutputTokens => {
                matches!(self, Self::GeminiGeneration)
            }
        }
    }
}

impl fmt::Display for UsageProducerProfile {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("unsupported usage producer profile `{0}`")]
pub struct UsageProducerProfileParseError(String);

impl FromStr for UsageProducerProfile {
    type Err = UsageProducerProfileParseError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|profile| profile.as_str() == value)
            .ok_or_else(|| UsageProducerProfileParseError(value.to_owned()))
    }
}

impl Serialize for UsageProducerProfile {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for UsageProducerProfile {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        String::deserialize(deserializer)?
            .parse()
            .map_err(de::Error::custom)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum UsageProfileError {
    #[error("{protocol:?} does not support {operation:?} usage facts")]
    UnsupportedPair {
        protocol: UpstreamProtocol,
        operation: RequestOperation,
    },
}
