use std::{fmt, str::FromStr};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use thiserror::Error;

use cyder_domain::channel::{ChannelApiId, ChannelApiIdentity, ChannelType};
use cyder_domain::enums::{RequestOperation, UpstreamProtocol};

use super::{WireDetail, WireMeter};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WireBillability {
    Billable,
    NotBillable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WireUsageOperation {
    Conversation,
    Images,
    Embedding,
    Rerank,
    CountTokens,
}

impl TryFrom<RequestOperation> for WireUsageOperation {
    type Error = UnsupportedWireUsageOperation;

    fn try_from(value: RequestOperation) -> Result<Self, Self::Error> {
        match value {
            RequestOperation::Conversation => Ok(Self::Conversation),
            RequestOperation::ImageGeneration | RequestOperation::ImageEdit => Ok(Self::Images),
            RequestOperation::Embedding => Ok(Self::Embedding),
            RequestOperation::Rerank => Ok(Self::Rerank),
            RequestOperation::CountTokens => Ok(Self::CountTokens),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
#[error("request operation {0:?} does not create a usage fact")]
pub struct UnsupportedWireUsageOperation(RequestOperation);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WireUsageProfile {
    OpenAiConversation,
    OpenAiImages,
    OpenAiEmbedding,
    OpenAiRerank,
    ResponsesConversation,
    AnthropicConversation,
    GeminiConversation,
    GeminiCountTokens,
    DeepseekChatConversation,
    DeepseekResponsesConversation,
    DeepseekMessagesConversation,
    ClinepassChatConversation,
    CliproxyapiChatConversation,
    CliproxyapiResponsesConversation,
    CliproxyapiMessagesConversation,
    CliproxyapiGeminiConversation,
    SiliconflowChatConversation,
    SiliconflowMessagesConversation,
    SiliconflowEmbedding,
    SiliconflowRerank,
    SiliconflowImages,
    OpenrouterChatConversation,
    OpenrouterResponsesConversation,
    OpenrouterMessagesConversation,
    OpencodeZenChatConversation,
    OpencodeZenResponsesConversation,
    OpencodeZenMessagesConversation,
    OpencodeZenGeminiConversation,
    XaiChatConversation,
    XaiResponsesConversation,
    XaiImages,
    NewApiChatConversation,
    NewApiResponsesConversation,
    NewApiMessagesConversation,
    NewApiGeminiConversation,
    NewApiEmbedding,
    NewApiRerank,
    NewApiImages,
    OpencodeGoChatConversation,
    OpencodeGoResponsesConversation,
    OpencodeGoMessagesConversation,
    OpencodeGoGeminiConversation,
    CommandCodeChatConversation,
    CommandCodeResponsesConversation,
    CommandCodeMessagesConversation,
}

impl WireUsageProfile {
    pub const ALL: [Self; 45] = [
        Self::OpenAiConversation,
        Self::OpenAiImages,
        Self::OpenAiEmbedding,
        Self::OpenAiRerank,
        Self::ResponsesConversation,
        Self::AnthropicConversation,
        Self::GeminiConversation,
        Self::GeminiCountTokens,
        Self::DeepseekChatConversation,
        Self::DeepseekResponsesConversation,
        Self::DeepseekMessagesConversation,
        Self::ClinepassChatConversation,
        Self::CliproxyapiChatConversation,
        Self::CliproxyapiResponsesConversation,
        Self::CliproxyapiMessagesConversation,
        Self::CliproxyapiGeminiConversation,
        Self::SiliconflowChatConversation,
        Self::SiliconflowMessagesConversation,
        Self::SiliconflowEmbedding,
        Self::SiliconflowRerank,
        Self::SiliconflowImages,
        Self::OpenrouterChatConversation,
        Self::OpenrouterResponsesConversation,
        Self::OpenrouterMessagesConversation,
        Self::OpencodeZenChatConversation,
        Self::OpencodeZenResponsesConversation,
        Self::OpencodeZenMessagesConversation,
        Self::OpencodeZenGeminiConversation,
        Self::XaiChatConversation,
        Self::XaiResponsesConversation,
        Self::XaiImages,
        Self::NewApiChatConversation,
        Self::NewApiResponsesConversation,
        Self::NewApiMessagesConversation,
        Self::NewApiGeminiConversation,
        Self::NewApiEmbedding,
        Self::NewApiRerank,
        Self::NewApiImages,
        Self::OpencodeGoChatConversation,
        Self::OpencodeGoResponsesConversation,
        Self::OpencodeGoMessagesConversation,
        Self::OpencodeGoGeminiConversation,
        Self::CommandCodeChatConversation,
        Self::CommandCodeResponsesConversation,
        Self::CommandCodeMessagesConversation,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OpenAiConversation => "OPENAI_CONVERSATION",
            Self::OpenAiImages => "OPENAI_IMAGES",
            Self::OpenAiEmbedding => "OPENAI_EMBEDDING",
            Self::OpenAiRerank => "OPENAI_RERANK",
            Self::ResponsesConversation => "RESPONSES_CONVERSATION",
            Self::AnthropicConversation => "ANTHROPIC_CONVERSATION",
            Self::GeminiConversation => "GEMINI_CONVERSATION",
            Self::GeminiCountTokens => "GEMINI_COUNT_TOKENS",
            Self::DeepseekChatConversation => "DEEPSEEK_CHAT_CONVERSATION",
            Self::DeepseekResponsesConversation => "DEEPSEEK_RESPONSES_CONVERSATION",
            Self::DeepseekMessagesConversation => "DEEPSEEK_MESSAGES_CONVERSATION",
            Self::ClinepassChatConversation => "CLINEPASS_CHAT_CONVERSATION",
            Self::CliproxyapiChatConversation => "CLIPROXYAPI_CHAT_CONVERSATION",
            Self::CliproxyapiResponsesConversation => "CLIPROXYAPI_RESPONSES_CONVERSATION",
            Self::CliproxyapiMessagesConversation => "CLIPROXYAPI_MESSAGES_CONVERSATION",
            Self::CliproxyapiGeminiConversation => "CLIPROXYAPI_GEMINI_CONVERSATION",
            Self::SiliconflowChatConversation => "SILICONFLOW_CHAT_CONVERSATION",
            Self::SiliconflowMessagesConversation => "SILICONFLOW_MESSAGES_CONVERSATION",
            Self::SiliconflowEmbedding => "SILICONFLOW_EMBEDDING",
            Self::SiliconflowRerank => "SILICONFLOW_RERANK",
            Self::SiliconflowImages => "SILICONFLOW_IMAGES",
            Self::OpenrouterChatConversation => "OPENROUTER_CHAT_CONVERSATION",
            Self::OpenrouterResponsesConversation => "OPENROUTER_RESPONSES_CONVERSATION",
            Self::OpenrouterMessagesConversation => "OPENROUTER_MESSAGES_CONVERSATION",
            Self::OpencodeZenChatConversation => "OPENCODE_ZEN_CHAT_CONVERSATION",
            Self::OpencodeZenResponsesConversation => "OPENCODE_ZEN_RESPONSES_CONVERSATION",
            Self::OpencodeZenMessagesConversation => "OPENCODE_ZEN_MESSAGES_CONVERSATION",
            Self::OpencodeZenGeminiConversation => "OPENCODE_ZEN_GEMINI_CONVERSATION",
            Self::XaiChatConversation => "XAI_CHAT_CONVERSATION",
            Self::XaiResponsesConversation => "XAI_RESPONSES_CONVERSATION",
            Self::XaiImages => "XAI_IMAGES",
            Self::NewApiChatConversation => "NEW_API_CHAT_CONVERSATION",
            Self::NewApiResponsesConversation => "NEW_API_RESPONSES_CONVERSATION",
            Self::NewApiMessagesConversation => "NEW_API_MESSAGES_CONVERSATION",
            Self::NewApiGeminiConversation => "NEW_API_GEMINI_CONVERSATION",
            Self::NewApiEmbedding => "NEW_API_EMBEDDING",
            Self::NewApiRerank => "NEW_API_RERANK",
            Self::NewApiImages => "NEW_API_IMAGES",
            Self::OpencodeGoChatConversation => "OPENCODE_GO_CHAT_CONVERSATION",
            Self::OpencodeGoResponsesConversation => "OPENCODE_GO_RESPONSES_CONVERSATION",
            Self::OpencodeGoMessagesConversation => "OPENCODE_GO_MESSAGES_CONVERSATION",
            Self::OpencodeGoGeminiConversation => "OPENCODE_GO_GEMINI_CONVERSATION",
            Self::CommandCodeChatConversation => "COMMAND_CODE_CHAT_CONVERSATION",
            Self::CommandCodeResponsesConversation => "COMMAND_CODE_RESPONSES_CONVERSATION",
            Self::CommandCodeMessagesConversation => "COMMAND_CODE_MESSAGES_CONVERSATION",
        }
    }

    /// Select the current transient wire decoder for the frozen Channel API.
    pub fn for_channel_api(channel_api: &ChannelApiIdentity) -> Result<Self, WireProfileError> {
        let api =
            channel_api
                .definition()
                .map_err(|_| WireProfileError::UnsupportedChannelApi {
                    channel_api: *channel_api,
                })?;
        if channel_api.channel_type == ChannelType::Clinepass {
            return Ok(Self::ClinepassChatConversation);
        }
        if matches!(
            channel_api.channel_type,
            ChannelType::OpencodeGo | ChannelType::CommandCode
        ) {
            return match (channel_api.channel_type, channel_api.api_id) {
                (ChannelType::OpencodeGo, ChannelApiId::ChatCompletions) => {
                    Ok(Self::OpencodeGoChatConversation)
                }
                (ChannelType::OpencodeGo, ChannelApiId::Responses) => {
                    Ok(Self::OpencodeGoResponsesConversation)
                }
                (ChannelType::OpencodeGo, ChannelApiId::Messages) => {
                    Ok(Self::OpencodeGoMessagesConversation)
                }
                (ChannelType::OpencodeGo, ChannelApiId::GenerateContent) => {
                    Ok(Self::OpencodeGoGeminiConversation)
                }
                (ChannelType::CommandCode, ChannelApiId::ChatCompletions) => {
                    Ok(Self::CommandCodeChatConversation)
                }
                (ChannelType::CommandCode, ChannelApiId::Responses) => {
                    Ok(Self::CommandCodeResponsesConversation)
                }
                (ChannelType::CommandCode, ChannelApiId::Messages) => {
                    Ok(Self::CommandCodeMessagesConversation)
                }
                _ => Err(WireProfileError::UnsupportedChannelApi {
                    channel_api: *channel_api,
                }),
            };
        }
        if channel_api.channel_type == ChannelType::Xai {
            return match channel_api.api_id {
                ChannelApiId::ChatCompletions => Ok(Self::XaiChatConversation),
                ChannelApiId::Responses => Ok(Self::XaiResponsesConversation),
                ChannelApiId::ImagesGenerations | ChannelApiId::ImagesEdits => Ok(Self::XaiImages),
                _ => Err(WireProfileError::UnsupportedChannelApi {
                    channel_api: *channel_api,
                }),
            };
        }
        if channel_api.channel_type == ChannelType::NewApi {
            return match channel_api.api_id {
                ChannelApiId::ChatCompletions => Ok(Self::NewApiChatConversation),
                ChannelApiId::Responses => Ok(Self::NewApiResponsesConversation),
                ChannelApiId::Messages => Ok(Self::NewApiMessagesConversation),
                ChannelApiId::GenerateContent => Ok(Self::NewApiGeminiConversation),
                ChannelApiId::Embeddings => Ok(Self::NewApiEmbedding),
                ChannelApiId::Rerank => Ok(Self::NewApiRerank),
                ChannelApiId::ImagesGenerations | ChannelApiId::ImagesEdits => {
                    Ok(Self::NewApiImages)
                }
                _ => Err(WireProfileError::UnsupportedChannelApi {
                    channel_api: *channel_api,
                }),
            };
        }
        if channel_api.channel_type == ChannelType::Cliproxyapi {
            return match channel_api.api_id {
                ChannelApiId::ChatCompletions => Ok(Self::CliproxyapiChatConversation),
                ChannelApiId::Responses => Ok(Self::CliproxyapiResponsesConversation),
                ChannelApiId::Messages => Ok(Self::CliproxyapiMessagesConversation),
                ChannelApiId::GenerateContent => Ok(Self::CliproxyapiGeminiConversation),
                ChannelApiId::ImagesGenerations | ChannelApiId::ImagesEdits => {
                    Ok(Self::OpenAiImages)
                }
                _ => Err(WireProfileError::UnsupportedChannelApi {
                    channel_api: *channel_api,
                }),
            };
        }
        if channel_api.channel_type == ChannelType::Siliconflow {
            return match channel_api.api_id {
                ChannelApiId::ChatCompletions => Ok(Self::SiliconflowChatConversation),
                ChannelApiId::Messages => Ok(Self::SiliconflowMessagesConversation),
                ChannelApiId::Embeddings => Ok(Self::SiliconflowEmbedding),
                ChannelApiId::Rerank => Ok(Self::SiliconflowRerank),
                ChannelApiId::ImagesGenerations => Ok(Self::SiliconflowImages),
                _ => Err(WireProfileError::UnsupportedChannelApi {
                    channel_api: *channel_api,
                }),
            };
        }
        if channel_api.channel_type == ChannelType::Openrouter {
            return match channel_api.api_id {
                ChannelApiId::ChatCompletions => Ok(Self::OpenrouterChatConversation),
                ChannelApiId::Responses => Ok(Self::OpenrouterResponsesConversation),
                ChannelApiId::Messages => Ok(Self::OpenrouterMessagesConversation),
                ChannelApiId::ImagesGenerations | ChannelApiId::ImagesEdits => {
                    Ok(Self::OpenAiImages)
                }
                ChannelApiId::Embeddings => Ok(Self::OpenAiEmbedding),
                ChannelApiId::Rerank => Ok(Self::OpenAiRerank),
                _ => Err(WireProfileError::UnsupportedChannelApi {
                    channel_api: *channel_api,
                }),
            };
        }
        if channel_api.channel_type == ChannelType::OpencodeZen {
            return match channel_api.api_id {
                ChannelApiId::ChatCompletions => Ok(Self::OpencodeZenChatConversation),
                ChannelApiId::Responses => Ok(Self::OpencodeZenResponsesConversation),
                ChannelApiId::Messages => Ok(Self::OpencodeZenMessagesConversation),
                ChannelApiId::GenerateContent => Ok(Self::OpencodeZenGeminiConversation),
                _ => Err(WireProfileError::UnsupportedChannelApi {
                    channel_api: *channel_api,
                }),
            };
        }
        if channel_api.channel_type == ChannelType::Deepseek {
            return match channel_api.api_id {
                ChannelApiId::ChatCompletions => Ok(Self::DeepseekChatConversation),
                ChannelApiId::Responses => Ok(Self::DeepseekResponsesConversation),
                ChannelApiId::Messages => Ok(Self::DeepseekMessagesConversation),
                _ => Err(WireProfileError::UnsupportedChannelApi {
                    channel_api: *channel_api,
                }),
            };
        }
        Self::for_request(
            api.request_contract.wire_protocol(),
            api.implemented_operations()[0],
        )
    }

    pub fn for_request(
        protocol: UpstreamProtocol,
        operation: RequestOperation,
    ) -> Result<Self, WireProfileError> {
        let operation = WireUsageOperation::try_from(operation).map_err(|_| {
            WireProfileError::UnsupportedPair {
                protocol,
                operation,
            }
        })?;
        match (protocol, operation) {
            (UpstreamProtocol::Openai, WireUsageOperation::Conversation) => {
                Ok(Self::OpenAiConversation)
            }
            (UpstreamProtocol::Openai, WireUsageOperation::Images) => Ok(Self::OpenAiImages),
            (UpstreamProtocol::Openai, WireUsageOperation::Embedding) => Ok(Self::OpenAiEmbedding),
            (UpstreamProtocol::Openai, WireUsageOperation::Rerank) => Ok(Self::OpenAiRerank),
            (UpstreamProtocol::Responses, WireUsageOperation::Conversation) => {
                Ok(Self::ResponsesConversation)
            }
            (UpstreamProtocol::Anthropic, WireUsageOperation::Conversation) => {
                Ok(Self::AnthropicConversation)
            }
            (UpstreamProtocol::Gemini, WireUsageOperation::Conversation) => {
                Ok(Self::GeminiConversation)
            }
            (UpstreamProtocol::Gemini, WireUsageOperation::CountTokens) => {
                Ok(Self::GeminiCountTokens)
            }
            _ => Err(WireProfileError::UnsupportedPair {
                protocol,
                operation: match operation {
                    WireUsageOperation::Conversation => RequestOperation::Conversation,
                    WireUsageOperation::Images => RequestOperation::ImageGeneration,
                    WireUsageOperation::Embedding => RequestOperation::Embedding,
                    WireUsageOperation::Rerank => RequestOperation::Rerank,
                    WireUsageOperation::CountTokens => RequestOperation::CountTokens,
                },
            }),
        }
    }

    pub const fn protocol(self) -> UpstreamProtocol {
        match self {
            Self::OpencodeGoChatConversation | Self::CommandCodeChatConversation => {
                UpstreamProtocol::Openai
            }
            Self::OpencodeGoResponsesConversation | Self::CommandCodeResponsesConversation => {
                UpstreamProtocol::Responses
            }
            Self::OpencodeGoMessagesConversation | Self::CommandCodeMessagesConversation => {
                UpstreamProtocol::Anthropic
            }
            Self::OpencodeGoGeminiConversation => UpstreamProtocol::Gemini,
            Self::OpenAiConversation
            | Self::OpenAiImages
            | Self::OpenAiEmbedding
            | Self::OpenAiRerank
            | Self::DeepseekChatConversation
            | Self::ClinepassChatConversation
            | Self::CliproxyapiChatConversation
            | Self::SiliconflowChatConversation
            | Self::SiliconflowEmbedding
            | Self::SiliconflowRerank
            | Self::SiliconflowImages
            | Self::OpenrouterChatConversation
            | Self::OpencodeZenChatConversation => UpstreamProtocol::Openai,
            Self::XaiChatConversation
            | Self::XaiImages
            | Self::NewApiChatConversation
            | Self::NewApiEmbedding
            | Self::NewApiRerank => UpstreamProtocol::Openai,
            Self::NewApiImages => UpstreamProtocol::Openai,
            Self::ResponsesConversation
            | Self::DeepseekResponsesConversation
            | Self::CliproxyapiResponsesConversation
            | Self::OpenrouterResponsesConversation
            | Self::OpencodeZenResponsesConversation => UpstreamProtocol::Responses,
            Self::XaiResponsesConversation | Self::NewApiResponsesConversation => {
                UpstreamProtocol::Responses
            }
            Self::AnthropicConversation
            | Self::DeepseekMessagesConversation
            | Self::CliproxyapiMessagesConversation
            | Self::SiliconflowMessagesConversation
            | Self::OpenrouterMessagesConversation
            | Self::OpencodeZenMessagesConversation
            | Self::NewApiMessagesConversation => UpstreamProtocol::Anthropic,
            Self::GeminiConversation
            | Self::GeminiCountTokens
            | Self::CliproxyapiGeminiConversation
            | Self::OpencodeZenGeminiConversation
            | Self::NewApiGeminiConversation => UpstreamProtocol::Gemini,
        }
    }

    pub const fn operation(self) -> WireUsageOperation {
        match self {
            Self::OpencodeGoChatConversation
            | Self::CommandCodeChatConversation
            | Self::OpencodeGoResponsesConversation
            | Self::CommandCodeResponsesConversation
            | Self::OpencodeGoMessagesConversation
            | Self::CommandCodeMessagesConversation
            | Self::OpencodeGoGeminiConversation => WireUsageOperation::Conversation,
            Self::OpenAiConversation
            | Self::ResponsesConversation
            | Self::AnthropicConversation
            | Self::GeminiConversation
            | Self::DeepseekChatConversation
            | Self::DeepseekResponsesConversation
            | Self::DeepseekMessagesConversation
            | Self::ClinepassChatConversation
            | Self::CliproxyapiChatConversation
            | Self::CliproxyapiResponsesConversation
            | Self::CliproxyapiMessagesConversation
            | Self::CliproxyapiGeminiConversation
            | Self::SiliconflowChatConversation
            | Self::SiliconflowMessagesConversation
            | Self::OpenrouterChatConversation
            | Self::OpenrouterResponsesConversation
            | Self::OpenrouterMessagesConversation
            | Self::OpencodeZenChatConversation
            | Self::OpencodeZenResponsesConversation
            | Self::OpencodeZenMessagesConversation
            | Self::OpencodeZenGeminiConversation => WireUsageOperation::Conversation,
            Self::XaiChatConversation
            | Self::XaiResponsesConversation
            | Self::NewApiChatConversation
            | Self::NewApiResponsesConversation
            | Self::NewApiMessagesConversation
            | Self::NewApiGeminiConversation => WireUsageOperation::Conversation,
            Self::OpenAiEmbedding | Self::SiliconflowEmbedding | Self::NewApiEmbedding => {
                WireUsageOperation::Embedding
            }
            Self::OpenAiImages | Self::SiliconflowImages | Self::XaiImages | Self::NewApiImages => {
                WireUsageOperation::Images
            }
            Self::OpenAiRerank | Self::SiliconflowRerank | Self::NewApiRerank => {
                WireUsageOperation::Rerank
            }
            Self::GeminiCountTokens => WireUsageOperation::CountTokens,
        }
    }

    pub const fn billability(self) -> WireBillability {
        match self {
            Self::GeminiCountTokens => WireBillability::NotBillable,
            _ => WireBillability::Billable,
        }
    }

    pub const fn is_meter_applicable(self, meter: WireMeter) -> bool {
        // New API identities use ordinary wire semantics, with no Zen-specific fields.
        let ordinary = match self {
            Self::OpencodeGoChatConversation | Self::CommandCodeChatConversation => {
                Some(Self::OpenAiConversation)
            }
            Self::OpencodeGoResponsesConversation | Self::CommandCodeResponsesConversation => {
                Some(Self::ResponsesConversation)
            }
            Self::OpencodeGoMessagesConversation | Self::CommandCodeMessagesConversation => {
                Some(Self::AnthropicConversation)
            }
            Self::OpencodeGoGeminiConversation => Some(Self::GeminiConversation),
            _ => None,
        };
        if let Some(ordinary) = ordinary {
            return ordinary.is_meter_applicable(meter);
        }
        match meter {
            WireMeter::RequestCount | WireMeter::ImageInputCount => true,
            WireMeter::TokenUncachedInput => {
                !matches!(self, Self::GeminiCountTokens | Self::SiliconflowImages)
            }
            WireMeter::TokenCacheWrite => matches!(
                self,
                Self::AnthropicConversation
                    | Self::CliproxyapiMessagesConversation
                    | Self::SiliconflowMessagesConversation
                    | Self::OpenrouterChatConversation
                    | Self::OpenrouterMessagesConversation
                    | Self::OpencodeZenMessagesConversation
                    | Self::NewApiMessagesConversation
            ),
            WireMeter::TokenCacheRead => matches!(
                self,
                Self::XaiChatConversation
                    | Self::XaiResponsesConversation
                    | Self::NewApiChatConversation
                    | Self::NewApiResponsesConversation
                    | Self::NewApiMessagesConversation
                    | Self::NewApiGeminiConversation
                    | Self::OpenAiConversation
                    | Self::OpenAiImages
                    | Self::ResponsesConversation
                    | Self::AnthropicConversation
                    | Self::GeminiConversation
                    | Self::DeepseekChatConversation
                    | Self::ClinepassChatConversation
                    | Self::DeepseekResponsesConversation
                    | Self::DeepseekMessagesConversation
                    | Self::CliproxyapiChatConversation
                    | Self::CliproxyapiResponsesConversation
                    | Self::CliproxyapiMessagesConversation
                    | Self::CliproxyapiGeminiConversation
                    | Self::SiliconflowChatConversation
                    | Self::SiliconflowMessagesConversation
                    | Self::OpenrouterChatConversation
                    | Self::OpenrouterResponsesConversation
                    | Self::OpenrouterMessagesConversation
                    | Self::OpencodeZenChatConversation
                    | Self::OpencodeZenResponsesConversation
                    | Self::OpencodeZenMessagesConversation
                    | Self::OpencodeZenGeminiConversation
            ),
            WireMeter::TokenOutput => matches!(
                self,
                Self::XaiChatConversation
                    | Self::XaiResponsesConversation
                    | Self::NewApiChatConversation
                    | Self::NewApiResponsesConversation
                    | Self::NewApiMessagesConversation
                    | Self::NewApiGeminiConversation
                    | Self::OpenAiConversation
                    | Self::OpenAiImages
                    | Self::XaiImages
                    | Self::NewApiImages
                    | Self::ResponsesConversation
                    | Self::AnthropicConversation
                    | Self::GeminiConversation
                    | Self::DeepseekChatConversation
                    | Self::ClinepassChatConversation
                    | Self::DeepseekResponsesConversation
                    | Self::DeepseekMessagesConversation
                    | Self::CliproxyapiChatConversation
                    | Self::CliproxyapiResponsesConversation
                    | Self::CliproxyapiMessagesConversation
                    | Self::CliproxyapiGeminiConversation
                    | Self::SiliconflowChatConversation
                    | Self::SiliconflowMessagesConversation
                    | Self::OpenrouterChatConversation
                    | Self::OpenrouterResponsesConversation
                    | Self::OpenrouterMessagesConversation
                    | Self::OpencodeZenChatConversation
                    | Self::OpencodeZenResponsesConversation
                    | Self::OpencodeZenMessagesConversation
                    | Self::OpencodeZenGeminiConversation
            ),
            WireMeter::ImageOutputCount => matches!(
                self,
                Self::XaiResponsesConversation
                    | Self::NewApiChatConversation
                    | Self::NewApiResponsesConversation
                    | Self::NewApiGeminiConversation
                    | Self::OpenAiConversation
                    | Self::OpenAiImages
                    | Self::XaiImages
                    | Self::NewApiImages
                    | Self::ResponsesConversation
                    | Self::AnthropicConversation
                    | Self::GeminiConversation
                    | Self::CliproxyapiChatConversation
                    | Self::CliproxyapiResponsesConversation
                    | Self::CliproxyapiMessagesConversation
                    | Self::CliproxyapiGeminiConversation
                    | Self::SiliconflowImages
                    | Self::OpenrouterChatConversation
                    | Self::OpenrouterResponsesConversation
                    | Self::OpenrouterMessagesConversation
                    | Self::OpencodeZenChatConversation
                    | Self::OpencodeZenResponsesConversation
                    | Self::OpencodeZenMessagesConversation
                    | Self::OpencodeZenGeminiConversation
            ),
        }
    }

    pub const fn is_detail_applicable(self, detail: WireDetail) -> bool {
        let ordinary = match self {
            Self::OpencodeGoChatConversation | Self::CommandCodeChatConversation => {
                Some(Self::OpenAiConversation)
            }
            Self::OpencodeGoResponsesConversation | Self::CommandCodeResponsesConversation => {
                Some(Self::ResponsesConversation)
            }
            Self::OpencodeGoMessagesConversation | Self::CommandCodeMessagesConversation => {
                Some(Self::AnthropicConversation)
            }
            Self::OpencodeGoGeminiConversation => Some(Self::GeminiConversation),
            _ => None,
        };
        if let Some(ordinary) = ordinary {
            return ordinary.is_detail_applicable(detail);
        }
        match detail {
            WireDetail::ReasoningOutputTokens => matches!(
                self,
                Self::XaiChatConversation
                    | Self::XaiResponsesConversation
                    | Self::NewApiChatConversation
                    | Self::NewApiResponsesConversation
                    | Self::NewApiGeminiConversation
                    | Self::OpenAiConversation
                    | Self::ResponsesConversation
                    | Self::GeminiConversation
                    | Self::DeepseekChatConversation
                    | Self::ClinepassChatConversation
                    | Self::DeepseekResponsesConversation
                    | Self::CliproxyapiChatConversation
                    | Self::CliproxyapiResponsesConversation
                    | Self::CliproxyapiGeminiConversation
                    | Self::SiliconflowChatConversation
                    | Self::OpenrouterChatConversation
                    | Self::OpenrouterResponsesConversation
                    | Self::OpencodeZenChatConversation
                    | Self::OpencodeZenResponsesConversation
                    | Self::OpencodeZenGeminiConversation
            ),
            WireDetail::ImageInputTokens | WireDetail::ImageOutputTokens => {
                matches!(
                    self,
                    Self::GeminiConversation
                        | Self::OpenAiImages
                        | Self::CliproxyapiGeminiConversation
                        | Self::SiliconflowImages
                        | Self::OpencodeZenGeminiConversation
                        | Self::NewApiGeminiConversation
                )
            }
        }
    }
}

impl fmt::Display for WireUsageProfile {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("unsupported usage producer profile `{0}`")]
pub struct WireUsageProfileParseError(String);

impl FromStr for WireUsageProfile {
    type Err = WireUsageProfileParseError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|profile| profile.as_str() == value)
            .ok_or_else(|| WireUsageProfileParseError(value.to_owned()))
    }
}

impl Serialize for WireUsageProfile {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for WireUsageProfile {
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
pub enum WireProfileError {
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
        let profile = WireUsageProfile::for_channel_api(&ChannelApiIdentity {
            channel_type: ChannelType::Clinepass,
            api_id: ChannelApiId::ChatCompletions,
        })
        .unwrap();
        assert_eq!(profile, WireUsageProfile::ClinepassChatConversation);
        assert_eq!(profile.as_str(), "CLINEPASS_CHAT_CONVERSATION");
        assert_eq!(
            WireUsageProfile::for_request(UpstreamProtocol::Openai, RequestOperation::Conversation)
                .unwrap(),
            WireUsageProfile::OpenAiConversation
        );
        for meter in [
            WireMeter::RequestCount,
            WireMeter::ImageInputCount,
            WireMeter::TokenUncachedInput,
            WireMeter::TokenCacheRead,
            WireMeter::TokenOutput,
        ] {
            assert!(profile.is_meter_applicable(meter));
        }
        for meter in [WireMeter::TokenCacheWrite, WireMeter::ImageOutputCount] {
            assert!(!profile.is_meter_applicable(meter));
        }
        assert!(profile.is_detail_applicable(WireDetail::ReasoningOutputTokens));
        assert!(!profile.is_detail_applicable(WireDetail::ImageInputTokens));
    }
    #[test]
    fn deepseek_profiles_are_selected_by_channel_api_without_relabeling_legacy_wire_profiles() {
        for (api_id, profile) in [
            (
                ChannelApiId::ChatCompletions,
                WireUsageProfile::DeepseekChatConversation,
            ),
            (
                ChannelApiId::Responses,
                WireUsageProfile::DeepseekResponsesConversation,
            ),
            (
                ChannelApiId::Messages,
                WireUsageProfile::DeepseekMessagesConversation,
            ),
        ] {
            let identity = ChannelApiIdentity {
                channel_type: ChannelType::Deepseek,
                api_id,
            };
            assert_eq!(
                WireUsageProfile::for_channel_api(&identity).unwrap(),
                profile
            );
            let legacy =
                WireUsageProfile::for_request(profile.protocol(), RequestOperation::Conversation)
                    .unwrap();
            assert_ne!(profile, legacy);
            assert_eq!(
                WireUsageProfile::for_channel_api(&ChannelApiIdentity {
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
                serde_json::from_value::<WireUsageProfile>(serde_json::to_value(profile).unwrap())
                    .unwrap(),
                profile
            );
        }
        assert!(
            WireUsageProfile::for_channel_api(&ChannelApiIdentity {
                channel_type: ChannelType::Deepseek,
                api_id: ChannelApiId::Embeddings
            })
            .is_err()
        );
    }

    #[test]
    fn deepseek_meter_declarations_do_not_invent_cache_write_or_image_output() {
        for profile in [
            WireUsageProfile::DeepseekChatConversation,
            WireUsageProfile::DeepseekResponsesConversation,
            WireUsageProfile::DeepseekMessagesConversation,
        ] {
            assert_eq!(profile.billability(), WireBillability::Billable);
            assert_eq!(profile.operation(), WireUsageOperation::Conversation);
            for meter in [
                WireMeter::RequestCount,
                WireMeter::TokenUncachedInput,
                WireMeter::TokenCacheRead,
                WireMeter::TokenOutput,
                WireMeter::ImageInputCount,
            ] {
                assert!(profile.is_meter_applicable(meter), "{profile}/{meter:?}");
            }
            assert!(!profile.is_meter_applicable(WireMeter::TokenCacheWrite));
            assert!(!profile.is_meter_applicable(WireMeter::ImageOutputCount));
            assert!(!profile.is_detail_applicable(WireDetail::ImageInputTokens));
            assert!(!profile.is_detail_applicable(WireDetail::ImageOutputTokens));
            assert_eq!(
                profile.is_detail_applicable(WireDetail::ReasoningOutputTokens),
                profile != WireUsageProfile::DeepseekMessagesConversation
            );
        }
        assert!(
            WireUsageProfile::AnthropicConversation.is_meter_applicable(WireMeter::TokenCacheWrite)
        );
        assert!(
            WireUsageProfile::GeminiConversation.is_detail_applicable(WireDetail::ImageInputTokens)
        );
    }

    #[test]
    fn cliproxyapi_profiles_are_channel_owned_and_preserve_wire_specific_applicability() {
        for (api_id, profile, protocol) in [
            (
                ChannelApiId::ChatCompletions,
                WireUsageProfile::CliproxyapiChatConversation,
                UpstreamProtocol::Openai,
            ),
            (
                ChannelApiId::Responses,
                WireUsageProfile::CliproxyapiResponsesConversation,
                UpstreamProtocol::Responses,
            ),
            (
                ChannelApiId::Messages,
                WireUsageProfile::CliproxyapiMessagesConversation,
                UpstreamProtocol::Anthropic,
            ),
            (
                ChannelApiId::GenerateContent,
                WireUsageProfile::CliproxyapiGeminiConversation,
                UpstreamProtocol::Gemini,
            ),
        ] {
            let identity = ChannelApiIdentity {
                channel_type: ChannelType::Cliproxyapi,
                api_id,
            };
            assert_eq!(
                WireUsageProfile::for_channel_api(&identity).unwrap(),
                profile
            );
            assert_eq!(profile.protocol(), protocol);
            assert_ne!(
                profile,
                WireUsageProfile::for_request(protocol, RequestOperation::Conversation).unwrap()
            );
            assert_eq!(profile.operation(), WireUsageOperation::Conversation);
            assert_eq!(
                profile.is_meter_applicable(WireMeter::TokenCacheWrite),
                api_id == ChannelApiId::Messages
            );
            assert_eq!(
                profile.is_detail_applicable(WireDetail::ReasoningOutputTokens),
                api_id != ChannelApiId::Messages
            );
        }
    }
}
#[test]
fn ollama_cloud_usage_uses_the_selected_wire_without_brand_extensions() {
    for (api_id, wire) in [
        (
            ChannelApiId::ChatCompletions,
            WireUsageProfile::OpenAiConversation,
        ),
        (
            ChannelApiId::Responses,
            WireUsageProfile::ResponsesConversation,
        ),
        (
            ChannelApiId::Messages,
            WireUsageProfile::AnthropicConversation,
        ),
    ] {
        let api = ChannelApiIdentity {
            channel_type: ChannelType::OllamaCloud,
            api_id,
        };
        assert_eq!(WireUsageProfile::for_channel_api(&api).unwrap(), wire);
    }
}
