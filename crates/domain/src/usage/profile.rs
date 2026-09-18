use std::{fmt, str::FromStr};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use thiserror::Error;

use crate::channel::{ChannelApiId, ChannelApiIdentity, ChannelType};
use crate::enums::{RequestOperation, UpstreamProtocol};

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
    DeepseekChatGeneration,
    DeepseekResponsesGeneration,
    DeepseekMessagesGeneration,
    ClinepassChatGeneration,
}

impl UsageProducerProfile {
    pub const ALL: [Self; 11] = [
        Self::OpenAiGeneration,
        Self::OpenAiEmbedding,
        Self::OpenAiRerank,
        Self::ResponsesGeneration,
        Self::AnthropicGeneration,
        Self::GeminiGeneration,
        Self::GeminiCountTokens,
        Self::DeepseekChatGeneration,
        Self::DeepseekResponsesGeneration,
        Self::DeepseekMessagesGeneration,
        Self::ClinepassChatGeneration,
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
            Self::DeepseekChatGeneration => "DEEPSEEK_CHAT_GENERATION",
            Self::DeepseekResponsesGeneration => "DEEPSEEK_RESPONSES_GENERATION",
            Self::DeepseekMessagesGeneration => "DEEPSEEK_MESSAGES_GENERATION",
            Self::ClinepassChatGeneration => "CLINEPASS_CHAT_GENERATION",
        }
    }

    /// Current channel contracts select dedicated producers. The wire-only
    /// selector below retains its historical meaning for legacy evidence.
    pub fn for_channel_api(channel_api: &ChannelApiIdentity) -> Result<Self, UsageProfileError> {
        let api =
            channel_api
                .definition()
                .map_err(|_| UsageProfileError::UnsupportedChannelApi {
                    channel_api: *channel_api,
                })?;
        if channel_api.channel_type == ChannelType::Clinepass {
            return Ok(Self::ClinepassChatGeneration);
        }
        if channel_api.channel_type == ChannelType::Deepseek {
            return match channel_api.api_id {
                ChannelApiId::ChatCompletions => Ok(Self::DeepseekChatGeneration),
                ChannelApiId::Responses => Ok(Self::DeepseekResponsesGeneration),
                ChannelApiId::Messages => Ok(Self::DeepseekMessagesGeneration),
                _ => Err(UsageProfileError::UnsupportedChannelApi {
                    channel_api: *channel_api,
                }),
            };
        }
        Self::for_request(api.request_contract.wire_protocol(), api.operation)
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
            Self::OpenAiGeneration
            | Self::OpenAiEmbedding
            | Self::OpenAiRerank
            | Self::DeepseekChatGeneration
            | Self::ClinepassChatGeneration => UpstreamProtocol::Openai,
            Self::ResponsesGeneration | Self::DeepseekResponsesGeneration => {
                UpstreamProtocol::Responses
            }
            Self::AnthropicGeneration | Self::DeepseekMessagesGeneration => {
                UpstreamProtocol::Anthropic
            }
            Self::GeminiGeneration | Self::GeminiCountTokens => UpstreamProtocol::Gemini,
        }
    }

    pub const fn operation(self) -> UsageOperation {
        match self {
            Self::OpenAiGeneration
            | Self::ResponsesGeneration
            | Self::AnthropicGeneration
            | Self::GeminiGeneration
            | Self::DeepseekChatGeneration
            | Self::DeepseekResponsesGeneration
            | Self::DeepseekMessagesGeneration
            | Self::ClinepassChatGeneration => UsageOperation::Generation,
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
                    | Self::DeepseekChatGeneration
                    | Self::ClinepassChatGeneration
                    | Self::DeepseekResponsesGeneration
                    | Self::DeepseekMessagesGeneration
            ),
            UsageMeter::TokenOutput => matches!(
                self,
                Self::OpenAiGeneration
                    | Self::ResponsesGeneration
                    | Self::AnthropicGeneration
                    | Self::GeminiGeneration
                    | Self::DeepseekChatGeneration
                    | Self::ClinepassChatGeneration
                    | Self::DeepseekResponsesGeneration
                    | Self::DeepseekMessagesGeneration
            ),
            UsageMeter::ImageOutputCount => matches!(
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
                Self::OpenAiGeneration
                    | Self::ResponsesGeneration
                    | Self::GeminiGeneration
                    | Self::DeepseekChatGeneration
                    | Self::ClinepassChatGeneration
                    | Self::DeepseekResponsesGeneration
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
    #[error("{channel_api:?} has no supported usage producer contract")]
    UnsupportedChannelApi { channel_api: ChannelApiIdentity },
    #[error("{protocol:?} does not support {operation:?} usage facts")]
    UnsupportedPair {
        protocol: UpstreamProtocol,
        operation: RequestOperation,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clinepass_profile_is_channel_owned_and_does_not_relabel_historical_chat_usage() {
        let profile = UsageProducerProfile::for_channel_api(&ChannelApiIdentity {
            channel_type: ChannelType::Clinepass,
            api_id: ChannelApiId::ChatCompletions,
        })
        .unwrap();
        assert_eq!(profile, UsageProducerProfile::ClinepassChatGeneration);
        assert_eq!(profile.as_str(), "CLINEPASS_CHAT_GENERATION");
        assert_eq!(
            UsageProducerProfile::for_request(
                UpstreamProtocol::Openai,
                RequestOperation::Generation
            )
            .unwrap(),
            UsageProducerProfile::OpenAiGeneration
        );
        for meter in [
            UsageMeter::RequestCount,
            UsageMeter::ImageInputCount,
            UsageMeter::TokenUncachedInput,
            UsageMeter::TokenCacheRead,
            UsageMeter::TokenOutput,
        ] {
            assert!(profile.is_meter_applicable(meter));
        }
        for meter in [UsageMeter::TokenCacheWrite, UsageMeter::ImageOutputCount] {
            assert!(!profile.is_meter_applicable(meter));
        }
        assert!(profile.is_detail_applicable(UsageDetail::ReasoningOutputTokens));
        assert!(!profile.is_detail_applicable(UsageDetail::ImageInputTokens));
    }
    #[test]
    fn deepseek_profiles_are_selected_by_channel_api_without_relabeling_legacy_wire_profiles() {
        for (api_id, profile) in [
            (
                ChannelApiId::ChatCompletions,
                UsageProducerProfile::DeepseekChatGeneration,
            ),
            (
                ChannelApiId::Responses,
                UsageProducerProfile::DeepseekResponsesGeneration,
            ),
            (
                ChannelApiId::Messages,
                UsageProducerProfile::DeepseekMessagesGeneration,
            ),
        ] {
            let identity = ChannelApiIdentity {
                channel_type: ChannelType::Deepseek,
                api_id,
            };
            assert_eq!(
                UsageProducerProfile::for_channel_api(&identity).unwrap(),
                profile
            );
            let legacy =
                UsageProducerProfile::for_request(profile.protocol(), RequestOperation::Generation)
                    .unwrap();
            assert_ne!(profile, legacy);
            assert_eq!(
                UsageProducerProfile::for_channel_api(&ChannelApiIdentity {
                    channel_type: match profile.protocol() {
                        UpstreamProtocol::Openai | UpstreamProtocol::Responses =>
                            ChannelType::Openai,
                        _ => ChannelType::Anthropic,
                    },
                    api_id
                })
                .unwrap(),
                legacy
            );
            assert_eq!(
                serde_json::from_value::<UsageProducerProfile>(
                    serde_json::to_value(profile).unwrap()
                )
                .unwrap(),
                profile
            );
        }
        assert!(
            UsageProducerProfile::for_channel_api(&ChannelApiIdentity {
                channel_type: ChannelType::Deepseek,
                api_id: ChannelApiId::Embeddings
            })
            .is_err()
        );
    }

    #[test]
    fn deepseek_meter_declarations_do_not_invent_cache_write_or_image_output() {
        for profile in [
            UsageProducerProfile::DeepseekChatGeneration,
            UsageProducerProfile::DeepseekResponsesGeneration,
            UsageProducerProfile::DeepseekMessagesGeneration,
        ] {
            assert_eq!(profile.billability(), UsageBillability::Billable);
            assert_eq!(profile.operation(), UsageOperation::Generation);
            for meter in [
                UsageMeter::RequestCount,
                UsageMeter::TokenUncachedInput,
                UsageMeter::TokenCacheRead,
                UsageMeter::TokenOutput,
                UsageMeter::ImageInputCount,
            ] {
                assert!(profile.is_meter_applicable(meter), "{profile}/{meter:?}");
            }
            assert!(!profile.is_meter_applicable(UsageMeter::TokenCacheWrite));
            assert!(!profile.is_meter_applicable(UsageMeter::ImageOutputCount));
            assert!(!profile.is_detail_applicable(UsageDetail::ImageInputTokens));
            assert!(!profile.is_detail_applicable(UsageDetail::ImageOutputTokens));
            assert_eq!(
                profile.is_detail_applicable(UsageDetail::ReasoningOutputTokens),
                profile != UsageProducerProfile::DeepseekMessagesGeneration
            );
        }
        assert!(
            UsageProducerProfile::AnthropicGeneration
                .is_meter_applicable(UsageMeter::TokenCacheWrite)
        );
        assert!(
            UsageProducerProfile::GeminiGeneration
                .is_detail_applicable(UsageDetail::ImageInputTokens)
        );
    }
}
