//! Versioned identity authority. Historical rules never consult live channel
//! defaults, API lists or credential policy when interpreting retained facts.

use super::{
    ApiRequestContractId, CHANNEL_RULES_VERSION, ChannelApiId, ChannelCredentialForm,
    ChannelRulesVersion, ChannelType,
};
use thiserror::Error;

pub const HISTORICAL_CHANNEL_RULES_V1: ChannelRulesVersion = ChannelRulesVersion(1);
pub const HISTORICAL_CHANNEL_RULES_V2: ChannelRulesVersion = ChannelRulesVersion(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChannelRulesApi {
    pub api_id: ChannelApiId,
    pub request_contract: ApiRequestContractId,
    pub supports_streaming: bool,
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
        self.apis.iter().any(|api| {
            api.request_contract
                .implemented_operations()
                .contains(&operation)
        })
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
            .copied()
            .ok_or(ChannelRulesRegistryError::UnknownApi)
    }
}

/// The V1 declarations are literal, independent of ChannelType::definition().
/// New channel types must be explicitly excluded from V1 when introduced.
pub fn channel_rules_definition(
    channel: ChannelType,
    rules: ChannelRulesVersion,
) -> Result<ChannelRulesDefinition, ChannelRulesRegistryError> {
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
            ChannelType::Deepseek | ChannelType::Clinepass => {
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
                })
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
}
