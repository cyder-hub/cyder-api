//! Versioned identity authority. Historical rules never consult live channel
//! defaults, API lists or credential policy when interpreting retained facts.

use super::{
    ApiRequestContractId, CHANNEL_RULES_VERSION, ChannelApiId, ChannelCredentialForm,
    ChannelRulesVersion, ChannelType,
};
use thiserror::Error;

mod v6;

pub const HISTORICAL_CHANNEL_RULES_V1: ChannelRulesVersion = ChannelRulesVersion(1);
pub const HISTORICAL_CHANNEL_RULES_V2: ChannelRulesVersion = ChannelRulesVersion(2);
pub const HISTORICAL_CHANNEL_RULES_V3: ChannelRulesVersion = ChannelRulesVersion(3);
pub const HISTORICAL_CHANNEL_RULES_V4: ChannelRulesVersion = ChannelRulesVersion(4);
pub const HISTORICAL_CHANNEL_RULES_V5: ChannelRulesVersion = ChannelRulesVersion(5);
pub const HISTORICAL_CHANNEL_RULES_V6: ChannelRulesVersion = ChannelRulesVersion(6);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelRulesApi {
    pub api_id: ChannelApiId,
    pub request_contract: ApiRequestContractId,
    pub supports_streaming: bool,
    pub operations: Vec<crate::enums::RequestOperation>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelRulesDefinition {
    channel_type: ChannelType,
    rules_version: ChannelRulesVersion,
    credential_form: ChannelCredentialForm,
    initial_default_api: ChannelApiId,
    apis: Vec<ChannelRulesApi>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum ChannelRulesRegistryError {
    #[error("channel rules version is not supported")]
    UnsupportedRulesVersion,
    #[error("channel API is not declared by the frozen rules version")]
    UnknownApi,
}

impl ChannelRulesDefinition {
    pub fn supports_operation(&self, operation: crate::enums::RequestOperation) -> bool {
        self.apis
            .iter()
            .any(|api| api.operations.contains(&operation))
    }
    pub const fn channel_type(&self) -> ChannelType {
        self.channel_type
    }
    pub const fn rules_version(&self) -> ChannelRulesVersion {
        self.rules_version
    }
    pub const fn credential_form(&self) -> ChannelCredentialForm {
        self.credential_form
    }
    pub const fn initial_default_api(&self) -> ChannelApiId {
        self.initial_default_api
    }
    pub fn apis(&self) -> &[ChannelRulesApi] {
        &self.apis
    }
    pub fn api(&self, api: ChannelApiId) -> Result<ChannelRulesApi, ChannelRulesRegistryError> {
        self.apis
            .iter()
            .find(|entry| entry.api_id == api)
            .cloned()
            .ok_or(ChannelRulesRegistryError::UnknownApi)
    }
}

/// The V1 declarations are literal, independent of ChannelType::definition().
/// New channel types must be explicitly excluded from V1 when introduced.
pub fn channel_rules_definition(
    channel: ChannelType,
    rules: ChannelRulesVersion,
) -> Result<ChannelRulesDefinition, ChannelRulesRegistryError> {
    if rules == HISTORICAL_CHANNEL_RULES_V6 {
        return v6::definition(channel);
    }
    if rules == HISTORICAL_CHANNEL_RULES_V1 {
        use ApiRequestContractId as C;
        use ChannelApiId as I;
        let (credential_form, initial_default_api, apis): (
            _,
            _,
            &[(ChannelApiId, ApiRequestContractId)],
        ) = match channel {
            ChannelType::Openai => (
                ChannelCredentialForm::ApiKey,
                I::Responses,
                &[
                    (I::Responses, C::Responses),
                    (I::ChatCompletions, C::ChatCompletions),
                    (I::Embeddings, C::OpenaiEmbeddings),
                ],
            ),
            ChannelType::Anthropic => (
                ChannelCredentialForm::ApiKey,
                I::Messages,
                &[(I::Messages, C::AnthropicMessages)],
            ),
            ChannelType::Gemini => (
                ChannelCredentialForm::ApiKey,
                I::GenerateContent,
                &[
                    (I::GenerateContent, C::GeminiGenerateContent),
                    (I::CountTokens, C::GeminiCountTokens),
                    (I::OpenaiChat, C::ChatCompletions),
                    (I::OpenaiEmbeddings, C::OpenaiEmbeddings),
                ],
            ),
            ChannelType::VertexAi => (
                ChannelCredentialForm::VertexServiceAccount,
                I::GenerateContent,
                &[
                    (I::GenerateContent, C::GeminiGenerateContent),
                    (I::CountTokens, C::GeminiCountTokens),
                ],
            ),
            ChannelType::OpenaiCompatible => (
                ChannelCredentialForm::ApiKey,
                I::ChatCompletions,
                &[
                    (I::ChatCompletions, C::ChatCompletions),
                    (I::Embeddings, C::OpenaiEmbeddings),
                    (I::Rerank, C::CompatibleRerank),
                ],
            ),
            ChannelType::ResponsesCompatible => (
                ChannelCredentialForm::ApiKey,
                I::Responses,
                &[(I::Responses, C::Responses)],
            ),
            ChannelType::AnthropicCompatible => (
                ChannelCredentialForm::ApiKey,
                I::Messages,
                &[(I::Messages, C::AnthropicMessages)],
            ),
            ChannelType::GeminiCompatible => (
                ChannelCredentialForm::ApiKey,
                I::GenerateContent,
                &[
                    (I::GenerateContent, C::GeminiGenerateContent),
                    (I::CountTokens, C::GeminiCountTokens),
                ],
            ),
            ChannelType::Deepseek
            | ChannelType::Clinepass
            | ChannelType::Cliproxyapi
            | ChannelType::Siliconflow
            | ChannelType::Openrouter
            | ChannelType::OpencodeZen
            | ChannelType::Xai
            | ChannelType::NewApi
            | ChannelType::OpencodeGo
            | ChannelType::CommandCode => {
                return Err(ChannelRulesRegistryError::UnsupportedRulesVersion);
            }
        };
        return Ok(ChannelRulesDefinition {
            channel_type: channel,
            rules_version: rules,
            credential_form,
            initial_default_api,
            apis: apis
                .iter()
                .map(|&(api_id, request_contract)| ChannelRulesApi {
                    api_id,
                    request_contract,
                    supports_streaming: request_contract
                        .implemented_operations()
                        .contains(&crate::enums::RequestOperation::Conversation),
                    operations: request_contract.implemented_operations().to_vec(),
                })
                .collect(),
        });
    }
    if rules == HISTORICAL_CHANNEL_RULES_V2 {
        use ApiRequestContractId as C;
        use ChannelApiId as I;
        let (credential_form, initial_default_api, apis): (
            _,
            _,
            &[(ChannelApiId, ApiRequestContractId)],
        ) = match channel {
            ChannelType::Openai => (
                ChannelCredentialForm::ApiKey,
                I::Responses,
                &[
                    (I::Responses, C::Responses),
                    (I::ChatCompletions, C::ChatCompletions),
                    (I::Embeddings, C::OpenaiEmbeddings),
                ],
            ),
            ChannelType::Anthropic => (
                ChannelCredentialForm::ApiKey,
                I::Messages,
                &[(I::Messages, C::AnthropicMessages)],
            ),
            ChannelType::Gemini => (
                ChannelCredentialForm::ApiKey,
                I::GenerateContent,
                &[
                    (I::GenerateContent, C::GeminiGenerateContent),
                    (I::CountTokens, C::GeminiCountTokens),
                    (I::OpenaiChat, C::ChatCompletions),
                    (I::OpenaiEmbeddings, C::OpenaiEmbeddings),
                ],
            ),
            ChannelType::VertexAi => (
                ChannelCredentialForm::VertexServiceAccount,
                I::GenerateContent,
                &[
                    (I::GenerateContent, C::GeminiGenerateContent),
                    (I::CountTokens, C::GeminiCountTokens),
                ],
            ),
            ChannelType::OpenaiCompatible => (
                ChannelCredentialForm::ApiKey,
                I::ChatCompletions,
                &[
                    (I::ChatCompletions, C::ChatCompletions),
                    (I::Embeddings, C::OpenaiEmbeddings),
                    (I::Rerank, C::CompatibleRerank),
                ],
            ),
            ChannelType::ResponsesCompatible => (
                ChannelCredentialForm::ApiKey,
                I::Responses,
                &[(I::Responses, C::Responses)],
            ),
            ChannelType::AnthropicCompatible => (
                ChannelCredentialForm::ApiKey,
                I::Messages,
                &[(I::Messages, C::AnthropicMessages)],
            ),
            ChannelType::GeminiCompatible => (
                ChannelCredentialForm::ApiKey,
                I::GenerateContent,
                &[
                    (I::GenerateContent, C::GeminiGenerateContent),
                    (I::CountTokens, C::GeminiCountTokens),
                ],
            ),
            ChannelType::Deepseek => (
                ChannelCredentialForm::ApiKey,
                I::ChatCompletions,
                &[
                    (I::ChatCompletions, C::ChatCompletions),
                    (I::Responses, C::Responses),
                    (I::Messages, C::AnthropicMessages),
                ],
            ),
            ChannelType::Clinepass => (
                ChannelCredentialForm::ApiKey,
                I::ChatCompletions,
                &[(I::ChatCompletions, C::ChatCompletions)],
            ),
            ChannelType::Cliproxyapi
            | ChannelType::Siliconflow
            | ChannelType::Openrouter
            | ChannelType::OpencodeZen
            | ChannelType::Xai
            | ChannelType::NewApi
            | ChannelType::OpencodeGo
            | ChannelType::CommandCode => {
                return Err(ChannelRulesRegistryError::UnsupportedRulesVersion);
            }
        };
        return Ok(ChannelRulesDefinition {
            channel_type: channel,
            rules_version: rules,
            credential_form,
            initial_default_api,
            apis: apis
                .iter()
                .map(|&(api_id, request_contract)| ChannelRulesApi {
                    api_id,
                    request_contract,
                    supports_streaming: request_contract
                        .implemented_operations()
                        .contains(&crate::enums::RequestOperation::Conversation),
                    operations: request_contract.implemented_operations().to_vec(),
                })
                .collect(),
        });
    }
    if rules == HISTORICAL_CHANNEL_RULES_V3 {
        use ApiRequestContractId as C;
        use ChannelApiId as I;
        let (credential_form, initial_default_api, apis): (
            _,
            _,
            &[(ChannelApiId, ApiRequestContractId, bool)],
        ) = match channel {
            ChannelType::Openai => (
                ChannelCredentialForm::ApiKey,
                I::Responses,
                &[
                    (I::Responses, C::Responses, true),
                    (I::ChatCompletions, C::ChatCompletions, true),
                    (I::ImagesGenerations, C::ImagesGenerations, true),
                    (I::ImagesEdits, C::ImagesEdits, true),
                    (I::Embeddings, C::OpenaiEmbeddings, false),
                ],
            ),
            ChannelType::Anthropic => (
                ChannelCredentialForm::ApiKey,
                I::Messages,
                &[(I::Messages, C::AnthropicMessages, true)],
            ),
            ChannelType::Gemini => (
                ChannelCredentialForm::ApiKey,
                I::GenerateContent,
                &[
                    (I::GenerateContent, C::GeminiGenerateContent, true),
                    (I::CountTokens, C::GeminiCountTokens, false),
                    (I::OpenaiChat, C::ChatCompletions, true),
                    (I::OpenaiEmbeddings, C::OpenaiEmbeddings, false),
                ],
            ),
            ChannelType::VertexAi => (
                ChannelCredentialForm::VertexServiceAccount,
                I::GenerateContent,
                &[
                    (I::GenerateContent, C::GeminiGenerateContent, true),
                    (I::CountTokens, C::GeminiCountTokens, false),
                ],
            ),
            ChannelType::OpenaiCompatible => (
                ChannelCredentialForm::ApiKey,
                I::ChatCompletions,
                &[
                    (I::ChatCompletions, C::ChatCompletions, true),
                    (I::ImagesGenerations, C::ImagesGenerations, true),
                    (I::ImagesEdits, C::ImagesEdits, true),
                    (I::Embeddings, C::OpenaiEmbeddings, false),
                    (I::Rerank, C::CompatibleRerank, false),
                ],
            ),
            ChannelType::ResponsesCompatible => (
                ChannelCredentialForm::ApiKey,
                I::Responses,
                &[(I::Responses, C::Responses, true)],
            ),
            ChannelType::AnthropicCompatible => (
                ChannelCredentialForm::ApiKey,
                I::Messages,
                &[(I::Messages, C::AnthropicMessages, true)],
            ),
            ChannelType::GeminiCompatible => (
                ChannelCredentialForm::ApiKey,
                I::GenerateContent,
                &[
                    (I::GenerateContent, C::GeminiGenerateContent, true),
                    (I::CountTokens, C::GeminiCountTokens, false),
                ],
            ),
            ChannelType::Deepseek => (
                ChannelCredentialForm::ApiKey,
                I::ChatCompletions,
                &[
                    (I::ChatCompletions, C::ChatCompletions, true),
                    (I::Responses, C::Responses, true),
                    (I::Messages, C::AnthropicMessages, true),
                ],
            ),
            ChannelType::Clinepass => (
                ChannelCredentialForm::ApiKey,
                I::ChatCompletions,
                &[(I::ChatCompletions, C::ChatCompletions, true)],
            ),
            ChannelType::Cliproxyapi
            | ChannelType::Siliconflow
            | ChannelType::Openrouter
            | ChannelType::OpencodeZen
            | ChannelType::Xai
            | ChannelType::NewApi
            | ChannelType::OpencodeGo
            | ChannelType::CommandCode => {
                return Err(ChannelRulesRegistryError::UnsupportedRulesVersion);
            }
        };
        return Ok(ChannelRulesDefinition {
            channel_type: channel,
            rules_version: rules,
            credential_form,
            initial_default_api,
            apis: apis
                .iter()
                .map(
                    |&(api_id, request_contract, supports_streaming)| ChannelRulesApi {
                        api_id,
                        request_contract,
                        supports_streaming,
                        operations: request_contract.implemented_operations().to_vec(),
                    },
                )
                .collect(),
        });
    }
    if matches!(
        rules,
        HISTORICAL_CHANNEL_RULES_V4 | HISTORICAL_CHANNEL_RULES_V5
    ) {
        use crate::enums::RequestOperation;
        use crate::enums::RequestOperation as O;
        use ApiRequestContractId as C;
        use ChannelApiId as I;
        // The last tuple member is an explicit operation subset; `None` means
        // the request contract's own declared operations. V4 declared
        // CLIProxyAPI's Gemini entry as conversation-only, so deriving every
        // row from its contract would misreport retained V4 evidence.
        type FrozenApi = (
            ChannelApiId,
            ApiRequestContractId,
            bool,
            Option<&'static [RequestOperation]>,
        );
        const CONVERSATION_ONLY: &[RequestOperation] = &[O::Conversation];
        const IMAGE_GENERATION_ONLY: &[RequestOperation] = &[O::ImageGeneration];
        const IMAGE_EDIT_ONLY: &[RequestOperation] = &[O::ImageEdit];
        const BOTH_IMAGE_OPERATIONS: &[RequestOperation] = &[O::ImageGeneration, O::ImageEdit];
        const GEMINI_OPERATIONS: &[RequestOperation] =
            &[O::Conversation, O::ImageGeneration, O::ImageEdit];
        const COUNT_TOKENS_ONLY: &[RequestOperation] = &[O::CountTokens];
        const EMBEDDING_ONLY: &[RequestOperation] = &[O::Embedding];
        const RERANK_ONLY: &[RequestOperation] = &[O::Rerank];
        let frozen_operations = |contract| -> &'static [RequestOperation] {
            match contract {
                C::ChatCompletions | C::Responses | C::AnthropicMessages => CONVERSATION_ONLY,
                C::ImagesGenerations | C::XaiImagesGenerations => IMAGE_GENERATION_ONLY,
                C::ImagesEdits | C::XaiImagesEdits => IMAGE_EDIT_ONLY,
                C::GeminiGenerateContent => GEMINI_OPERATIONS,
                C::GeminiCountTokens => COUNT_TOKENS_ONLY,
                C::OpenaiEmbeddings => EMBEDDING_ONLY,
                C::CompatibleRerank => RERANK_ONLY,
                C::SiliconflowImages | C::OpenrouterImages => BOTH_IMAGE_OPERATIONS,
            }
        };
        let (credential_form, initial_default_api, apis): (_, _, &'static [FrozenApi]) =
            match channel {
                ChannelType::Openai => (
                    ChannelCredentialForm::ApiKey,
                    I::Responses,
                    &[
                        (I::Responses, C::Responses, true, None),
                        (I::ChatCompletions, C::ChatCompletions, true, None),
                        (I::ImagesGenerations, C::ImagesGenerations, true, None),
                        (I::ImagesEdits, C::ImagesEdits, true, None),
                        (I::Embeddings, C::OpenaiEmbeddings, false, None),
                    ],
                ),
                ChannelType::Anthropic => (
                    ChannelCredentialForm::ApiKey,
                    I::Messages,
                    &[(I::Messages, C::AnthropicMessages, true, None)],
                ),
                ChannelType::Gemini => (
                    ChannelCredentialForm::ApiKey,
                    I::GenerateContent,
                    &[
                        (I::GenerateContent, C::GeminiGenerateContent, true, None),
                        (I::CountTokens, C::GeminiCountTokens, false, None),
                        (I::OpenaiChat, C::ChatCompletions, true, None),
                        (I::OpenaiEmbeddings, C::OpenaiEmbeddings, false, None),
                    ],
                ),
                ChannelType::VertexAi => (
                    ChannelCredentialForm::VertexServiceAccount,
                    I::GenerateContent,
                    &[
                        (I::GenerateContent, C::GeminiGenerateContent, true, None),
                        (I::CountTokens, C::GeminiCountTokens, false, None),
                    ],
                ),
                ChannelType::OpenaiCompatible => (
                    ChannelCredentialForm::ApiKey,
                    I::ChatCompletions,
                    &[
                        (I::ChatCompletions, C::ChatCompletions, true, None),
                        (I::ImagesGenerations, C::ImagesGenerations, true, None),
                        (I::ImagesEdits, C::ImagesEdits, true, None),
                        (I::Embeddings, C::OpenaiEmbeddings, false, None),
                        (I::Rerank, C::CompatibleRerank, false, None),
                    ],
                ),
                ChannelType::ResponsesCompatible => (
                    ChannelCredentialForm::ApiKey,
                    I::Responses,
                    &[(I::Responses, C::Responses, true, None)],
                ),
                ChannelType::AnthropicCompatible => (
                    ChannelCredentialForm::ApiKey,
                    I::Messages,
                    &[(I::Messages, C::AnthropicMessages, true, None)],
                ),
                ChannelType::GeminiCompatible => (
                    ChannelCredentialForm::ApiKey,
                    I::GenerateContent,
                    &[
                        (I::GenerateContent, C::GeminiGenerateContent, true, None),
                        (I::CountTokens, C::GeminiCountTokens, false, None),
                    ],
                ),
                ChannelType::Deepseek => (
                    ChannelCredentialForm::ApiKey,
                    I::ChatCompletions,
                    &[
                        (I::ChatCompletions, C::ChatCompletions, true, None),
                        (I::Responses, C::Responses, true, None),
                        (I::Messages, C::AnthropicMessages, true, None),
                    ],
                ),
                ChannelType::Clinepass => (
                    ChannelCredentialForm::ApiKey,
                    I::ChatCompletions,
                    &[(I::ChatCompletions, C::ChatCompletions, true, None)],
                ),
                ChannelType::Cliproxyapi => (
                    ChannelCredentialForm::ApiKey,
                    I::ChatCompletions,
                    &[
                        (I::ChatCompletions, C::ChatCompletions, true, None),
                        (I::Responses, C::Responses, true, None),
                        (I::Messages, C::AnthropicMessages, true, None),
                        (
                            I::GenerateContent,
                            C::GeminiGenerateContent,
                            true,
                            Some(CONVERSATION_ONLY),
                        ),
                        (I::ImagesGenerations, C::ImagesGenerations, true, None),
                        (I::ImagesEdits, C::ImagesEdits, true, None),
                    ],
                ),
                ChannelType::Siliconflow => (
                    ChannelCredentialForm::ApiKey,
                    I::ChatCompletions,
                    &[
                        (I::ChatCompletions, C::ChatCompletions, true, None),
                        (I::Messages, C::AnthropicMessages, true, None),
                        (I::ImagesGenerations, C::SiliconflowImages, false, None),
                        (I::Embeddings, C::OpenaiEmbeddings, false, None),
                        (I::Rerank, C::CompatibleRerank, false, None),
                    ],
                ),
                ChannelType::Openrouter if rules == HISTORICAL_CHANNEL_RULES_V5 => (
                    ChannelCredentialForm::ApiKey,
                    I::ChatCompletions,
                    &[
                        (I::ChatCompletions, C::ChatCompletions, true, None),
                        (I::Responses, C::Responses, true, None),
                        (I::Messages, C::AnthropicMessages, true, None),
                        (I::ImagesGenerations, C::OpenrouterImages, true, None),
                        (I::Embeddings, C::OpenaiEmbeddings, false, None),
                        (I::Rerank, C::CompatibleRerank, false, None),
                    ],
                ),
                ChannelType::OpencodeZen if rules == HISTORICAL_CHANNEL_RULES_V5 => (
                    ChannelCredentialForm::ApiKey,
                    I::ChatCompletions,
                    &[
                        (I::ChatCompletions, C::ChatCompletions, true, None),
                        (I::Responses, C::Responses, true, None),
                        (I::Messages, C::AnthropicMessages, true, None),
                        (
                            I::GenerateContent,
                            C::GeminiGenerateContent,
                            true,
                            Some(CONVERSATION_ONLY),
                        ),
                    ],
                ),
                ChannelType::Openrouter
                | ChannelType::OpencodeZen
                | ChannelType::Xai
                | ChannelType::NewApi
                | ChannelType::OpencodeGo
                | ChannelType::CommandCode => {
                    return Err(ChannelRulesRegistryError::UnsupportedRulesVersion);
                }
            };
        return Ok(ChannelRulesDefinition {
            channel_type: channel,
            rules_version: rules,
            credential_form,
            initial_default_api,
            apis: apis
                .iter()
                .map(
                    |&(api_id, request_contract, supports_streaming, operations)| ChannelRulesApi {
                        api_id,
                        request_contract,
                        supports_streaming,
                        operations: operations.map_or_else(
                            || frozen_operations(request_contract).to_vec(),
                            <[RequestOperation]>::to_vec,
                        ),
                    },
                )
                .collect(),
        });
    }
    if rules != CHANNEL_RULES_VERSION {
        return Err(ChannelRulesRegistryError::UnsupportedRulesVersion);
    }
    let definition = channel.definition();
    Ok(ChannelRulesDefinition {
        channel_type: channel,
        rules_version: rules,
        credential_form: definition.credential_form,
        initial_default_api: definition
            .default_generation_api()
            .map_err(|_| ChannelRulesRegistryError::UnknownApi)?
            .id,
        apis: definition
            .apis
            .iter()
            .map(|api| ChannelRulesApi {
                api_id: api.id,
                request_contract: api.request_contract,
                supports_streaming: api.supports_streaming,
                operations: api.operations.to_vec(),
            })
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frozen_v1_identity_registry_has_exact_original_eight_channels_and_seventeen_apis() {
        use ChannelApiId as I;
        let expected = [
            (
                ChannelType::Openai,
                I::Responses,
                vec![I::Responses, I::ChatCompletions, I::Embeddings],
            ),
            (ChannelType::Anthropic, I::Messages, vec![I::Messages]),
            (
                ChannelType::Gemini,
                I::GenerateContent,
                vec![
                    I::GenerateContent,
                    I::CountTokens,
                    I::OpenaiChat,
                    I::OpenaiEmbeddings,
                ],
            ),
            (
                ChannelType::VertexAi,
                I::GenerateContent,
                vec![I::GenerateContent, I::CountTokens],
            ),
            (
                ChannelType::OpenaiCompatible,
                I::ChatCompletions,
                vec![I::ChatCompletions, I::Embeddings, I::Rerank],
            ),
            (
                ChannelType::ResponsesCompatible,
                I::Responses,
                vec![I::Responses],
            ),
            (
                ChannelType::AnthropicCompatible,
                I::Messages,
                vec![I::Messages],
            ),
            (
                ChannelType::GeminiCompatible,
                I::GenerateContent,
                vec![I::GenerateContent, I::CountTokens],
            ),
        ];
        let mut count = 0;
        for (channel, default, ids) in expected {
            let frozen = channel_rules_definition(channel, HISTORICAL_CHANNEL_RULES_V1).unwrap();
            assert_eq!(frozen.initial_default_api(), default);
            assert_eq!(
                frozen
                    .apis()
                    .iter()
                    .map(|api| api.api_id)
                    .collect::<Vec<_>>(),
                ids
            );
            assert_eq!(
                frozen.credential_form(),
                if channel == ChannelType::VertexAi {
                    ChannelCredentialForm::VertexServiceAccount
                } else {
                    ChannelCredentialForm::ApiKey
                }
            );
            assert!(frozen.api(default).is_ok());
            assert!(frozen.api(I::Rerank).is_err() || channel == ChannelType::OpenaiCompatible);
            count += frozen.apis().len();
        }
        assert_eq!(count, 17);
        assert_eq!(
            channel_rules_definition(ChannelType::Openai, ChannelRulesVersion(99)),
            Err(ChannelRulesRegistryError::UnsupportedRulesVersion)
        );
    }

    #[test]
    fn frozen_v4_registry_keeps_twelve_channels_and_excludes_the_two_new_ones() {
        use crate::enums::RequestOperation as O;
        use ChannelApiId as I;

        let mut api_count = 0;
        for channel in ChannelType::ALL.into_iter().take(12) {
            let frozen = channel_rules_definition(channel, HISTORICAL_CHANNEL_RULES_V4).unwrap();
            assert_eq!(frozen.rules_version(), HISTORICAL_CHANNEL_RULES_V4);
            assert_eq!(
                frozen.initial_default_api(),
                channel.definition().default_generation_api().unwrap().id,
                "{channel:?} V4 default must match the frozen definition"
            );
            for api in frozen.apis() {
                let live = channel.definition().api(api.api_id).unwrap();
                assert_eq!(api.request_contract, live.request_contract, "{channel:?}");
                assert_eq!(
                    api.supports_streaming, live.supports_streaming,
                    "{channel:?}"
                );
                assert_eq!(
                    api.operations,
                    live.operations.to_vec(),
                    "{channel:?} V4 operations must match the frozen declaration"
                );
            }
            api_count += frozen.apis().len();
        }
        assert_eq!(api_count, 36);
        for channel in [ChannelType::Openrouter, ChannelType::OpencodeZen] {
            assert_eq!(
                channel_rules_definition(channel, HISTORICAL_CHANNEL_RULES_V4),
                Err(ChannelRulesRegistryError::UnsupportedRulesVersion)
            );
        }

        // CLIProxyAPI declares its Gemini entry conversation-only even though
        // the shared Gemini contract also implements image operations, so the
        // frozen registry must record the explicit subset rather than derive
        // every row from its request contract.
        for version in [HISTORICAL_CHANNEL_RULES_V4, CHANNEL_RULES_VERSION] {
            let cli = channel_rules_definition(ChannelType::Cliproxyapi, version).unwrap();
            let gemini = cli.api(I::GenerateContent).unwrap();
            assert_eq!(
                gemini.operations,
                vec![O::Conversation],
                "rules {version:?}"
            );
            assert!(!frozen_operations_include_image(I::GenerateContent, &cli));
        }

        let siliconflow =
            channel_rules_definition(ChannelType::Siliconflow, HISTORICAL_CHANNEL_RULES_V4)
                .unwrap();
        assert!(
            !siliconflow
                .api(I::ImagesGenerations)
                .unwrap()
                .supports_streaming
        );
        assert!(siliconflow.supports_operation(O::ImageEdit));
        let openai =
            channel_rules_definition(ChannelType::Openai, HISTORICAL_CHANNEL_RULES_V4).unwrap();
        assert!(openai.supports_operation(O::ImageGeneration));
        assert!(!openai.supports_operation(O::Rerank));
    }

    #[test]
    fn r105_r109_v5_registry_keeps_fourteen_literal_channel_definitions() {
        use crate::enums::RequestOperation as O;
        use ChannelApiId as I;
        let mut api_count = 0;
        for channel in ChannelType::ALL.into_iter().take(14) {
            let frozen = channel_rules_definition(channel, HISTORICAL_CHANNEL_RULES_V5).unwrap();
            assert_eq!(frozen.rules_version(), HISTORICAL_CHANNEL_RULES_V5);
            assert_eq!(
                frozen.initial_default_api(),
                channel.generation_api_priority()[0]
            );
            api_count += frozen.apis().len();
        }
        assert_eq!(api_count, 46);
        let openrouter =
            channel_rules_definition(ChannelType::Openrouter, HISTORICAL_CHANNEL_RULES_V5).unwrap();
        assert_eq!(openrouter.apis().len(), 6);
        assert_eq!(
            openrouter.api(I::ImagesGenerations).unwrap().operations,
            vec![O::ImageGeneration, O::ImageEdit]
        );
        let zen = channel_rules_definition(ChannelType::OpencodeZen, HISTORICAL_CHANNEL_RULES_V5)
            .unwrap();
        assert_eq!(zen.apis().len(), 4);
        assert_eq!(
            zen.api(I::GenerateContent).unwrap().operations,
            vec![O::Conversation]
        );
        for channel in [ChannelType::Xai, ChannelType::NewApi] {
            assert_eq!(
                channel_rules_definition(channel, HISTORICAL_CHANNEL_RULES_V5),
                Err(ChannelRulesRegistryError::UnsupportedRulesVersion)
            );
        }
    }

    fn frozen_operations_include_image(api: ChannelApiId, rules: &ChannelRulesDefinition) -> bool {
        rules
            .api(api)
            .unwrap()
            .operations
            .contains(&crate::enums::RequestOperation::ImageGeneration)
    }

    #[test]
    fn frozen_v3_registry_keeps_ten_channels_and_rejects_new_v4_identities() {
        use crate::enums::RequestOperation as O;
        use ChannelApiId as I;

        let mut api_count = 0;
        for channel in ChannelType::ALL.into_iter().take(10) {
            let frozen = channel_rules_definition(channel, HISTORICAL_CHANNEL_RULES_V3).unwrap();
            assert_eq!(frozen.rules_version(), HISTORICAL_CHANNEL_RULES_V3);
            api_count += frozen.apis().len();
        }
        assert_eq!(api_count, 25);
        for channel in [ChannelType::Cliproxyapi, ChannelType::Siliconflow] {
            assert_eq!(
                channel_rules_definition(channel, HISTORICAL_CHANNEL_RULES_V3),
                Err(ChannelRulesRegistryError::UnsupportedRulesVersion)
            );
        }

        let openai =
            channel_rules_definition(ChannelType::Openai, HISTORICAL_CHANNEL_RULES_V3).unwrap();
        assert!(openai.supports_operation(O::ImageGeneration));
        assert!(openai.api(I::ImagesGenerations).unwrap().supports_streaming);

        let cli =
            channel_rules_definition(ChannelType::Cliproxyapi, CHANNEL_RULES_VERSION).unwrap();
        assert!(
            !cli.api(I::GenerateContent)
                .unwrap()
                .operations
                .contains(&O::ImageGeneration)
        );
        let siliconflow =
            channel_rules_definition(ChannelType::Siliconflow, CHANNEL_RULES_VERSION).unwrap();
        assert!(siliconflow.supports_operation(O::ImageEdit));
        assert!(
            !siliconflow
                .api(I::ImagesGenerations)
                .unwrap()
                .supports_streaming
        );
    }
}
