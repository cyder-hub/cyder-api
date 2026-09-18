use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::enums::{ModelKind, RequestOperation, UpstreamProtocol};
use crate::model::{ModelOperationCapabilityError, validate_model_operation};

/// Persisted names are stable; order is never an API selection tie breaker.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    bincode::Encode,
    bincode::Decode,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ChannelType {
    Openai,
    Anthropic,
    Gemini,
    VertexAi,
    OpenaiCompatible,
    ResponsesCompatible,
    AnthropicCompatible,
    GeminiCompatible,
    Deepseek,
    Clinepass,
}

impl ChannelType {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Openai => "OPENAI",
            Self::Anthropic => "ANTHROPIC",
            Self::Gemini => "GEMINI",
            Self::VertexAi => "VERTEX_AI",
            Self::OpenaiCompatible => "OPENAI_COMPATIBLE",
            Self::ResponsesCompatible => "RESPONSES_COMPATIBLE",
            Self::AnthropicCompatible => "ANTHROPIC_COMPATIBLE",
            Self::GeminiCompatible => "GEMINI_COMPATIBLE",
            Self::Deepseek => "DEEPSEEK",
            Self::Clinepass => "CLINEPASS",
        }
    }
}

#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    bincode::Encode,
    bincode::Decode,
)]
#[serde(rename_all = "snake_case")]
pub enum ChannelApiId {
    Responses,
    ChatCompletions,
    Embeddings,
    Messages,
    GenerateContent,
    CountTokens,
    OpenaiChat,
    OpenaiEmbeddings,
    Rerank,
}

impl ChannelApiId {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Responses => "responses",
            Self::ChatCompletions => "chat_completions",
            Self::Embeddings => "embeddings",
            Self::Messages => "messages",
            Self::GenerateContent => "generate_content",
            Self::CountTokens => "count_tokens",
            Self::OpenaiChat => "openai_chat",
            Self::OpenaiEmbeddings => "openai_embeddings",
            Self::Rerank => "rerank",
        }
    }
}

/// A request shape can be reused by different APIs and different channels.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    bincode::Encode,
    bincode::Decode,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ApiRequestContractId {
    ChatCompletions,
    Responses,
    AnthropicMessages,
    GeminiGenerateContent,
    GeminiCountTokens,
    OpenaiEmbeddings,
    CompatibleRerank,
}

#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    bincode::Encode,
    bincode::Decode,
)]
#[serde(deny_unknown_fields)]
pub struct ChannelApiIdentity {
    pub channel_type: ChannelType,
    pub api_id: ChannelApiId,
}

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, bincode::Encode, bincode::Decode,
)]
#[serde(transparent)]
pub struct ChannelRulesVersion(pub u32);

pub const CHANNEL_RULES_VERSION: ChannelRulesVersion = ChannelRulesVersion(2);

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, bincode::Encode, bincode::Decode,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ChannelCredentialForm {
    ApiKey,
    VertexServiceAccount,
}

/// Selects the closed, strongly typed connection form rendered by Manager.
/// Field requiredness remains owned by the corresponding `ChannelConfig`
/// variant; the frontend never infers it from supplier names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ChannelConfigShape {
    KnownApiRoot,
    CompatibleApiRoot,
    VertexDeployment,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ChannelApiAuth {
    BearerApiKey,
    AnthropicApiKey,
    GeminiApiKey,
    VertexOauthBearer,
}

/// Selects a code-owned parameter policy, not an administrator-authored DSL.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ChannelConstraintPolicy {
    Openai,
    Anthropic,
    GeminiNative,
    GeminiOpenai,
    VertexGemini,
    OpenaiCompatible,
    ResponsesCompatible,
    AnthropicCompatible,
    GeminiCompatible,
    DeepseekChat,
    DeepseekResponses,
    DeepseekMessages,
    ClinepassChat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ChannelEndpoint {
    Responses,
    ChatCompletions,
    Embeddings,
    Messages,
    GeminiGenerateContent,
    GeminiCountTokens,
    GeminiOpenaiChat,
    GeminiOpenaiEmbeddings,
    VertexGenerateContent,
    VertexCountTokens,
    Rerank,
    DeepseekMessages,
}

/// Response, streaming and usage projection recipes reuse the existing codecs;
/// supplier constraints and authentication remain independently channel-owned.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ChannelResponseAdapter {
    OpenaiChatCompletions,
    Responses,
    AnthropicMessages,
    GeminiGenerateContent,
    GeminiCountTokens,
    OpenaiEmbeddings,
    CompatibleRerank,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ChannelApiDefinition {
    pub id: ChannelApiId,
    pub request_contract: ApiRequestContractId,
    pub operation: RequestOperation,
    pub supports_streaming: bool,
    pub is_default_generation: bool,
    pub auth: ChannelApiAuth,
    pub endpoint: ChannelEndpoint,
    pub constraint_policy: ChannelConstraintPolicy,
    pub response_adapter: ChannelResponseAdapter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ChannelDefinition {
    pub channel_type: ChannelType,
    pub rules_version: ChannelRulesVersion,
    pub credential_form: ChannelCredentialForm,
    pub config_shape: ChannelConfigShape,
    pub default_base_url: Option<&'static str>,
    pub allows_base_url_override: bool,
    pub apis: &'static [ChannelApiDefinition],
    pub generation_api_priority: &'static [ChannelApiId],
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum ChannelContractError {
    #[error("channel API is not defined for this channel")]
    UnknownApi,
    #[error("channel does not support this operation")]
    UnsupportedOperation,
    #[error("credential form is not applicable to this channel")]
    IncompatibleCredential,
    #[error("channel definition has invalid or ambiguous API declarations")]
    InvalidDefinition,
    #[error(transparent)]
    InvalidModelOperation(#[from] ModelOperationCapabilityError),
}

impl ApiRequestContractId {
    pub const fn response_adapter(self) -> ChannelResponseAdapter {
        match self {
            Self::ChatCompletions => ChannelResponseAdapter::OpenaiChatCompletions,
            Self::Responses => ChannelResponseAdapter::Responses,
            Self::AnthropicMessages => ChannelResponseAdapter::AnthropicMessages,
            Self::GeminiGenerateContent => ChannelResponseAdapter::GeminiGenerateContent,
            Self::GeminiCountTokens => ChannelResponseAdapter::GeminiCountTokens,
            Self::OpenaiEmbeddings => ChannelResponseAdapter::OpenaiEmbeddings,
            Self::CompatibleRerank => ChannelResponseAdapter::CompatibleRerank,
        }
    }

    /// Codec identity is intentionally only four-way; it is not channel identity.
    pub const fn wire_protocol(self) -> UpstreamProtocol {
        match self {
            Self::ChatCompletions | Self::OpenaiEmbeddings | Self::CompatibleRerank => {
                UpstreamProtocol::Openai
            }
            Self::Responses => UpstreamProtocol::Responses,
            Self::AnthropicMessages => UpstreamProtocol::Anthropic,
            Self::GeminiGenerateContent | Self::GeminiCountTokens => UpstreamProtocol::Gemini,
        }
    }

    pub const fn operation(self) -> RequestOperation {
        match self {
            Self::ChatCompletions
            | Self::Responses
            | Self::AnthropicMessages
            | Self::GeminiGenerateContent => RequestOperation::Generation,
            Self::GeminiCountTokens => RequestOperation::CountTokens,
            Self::OpenaiEmbeddings => RequestOperation::Embedding,
            Self::CompatibleRerank => RequestOperation::Rerank,
        }
    }

    pub const fn accepts_patch(self) -> bool {
        matches!(self.operation(), RequestOperation::Generation)
    }
}

impl ChannelApiIdentity {
    pub fn definition(self) -> Result<&'static ChannelApiDefinition, ChannelContractError> {
        self.channel_type.definition().api(self.api_id)
    }
}

impl ChannelDefinition {
    pub fn api(
        &self,
        id: ChannelApiId,
    ) -> Result<&'static ChannelApiDefinition, ChannelContractError> {
        self.apis
            .iter()
            .find(|api| api.id == id)
            .ok_or(ChannelContractError::UnknownApi)
    }

    pub fn default_generation_api(
        &self,
    ) -> Result<&'static ChannelApiDefinition, ChannelContractError> {
        self.validate()?;
        self.apis
            .iter()
            .find(|api| api.is_default_generation)
            .ok_or(ChannelContractError::InvalidDefinition)
    }

    pub fn supports_operation(&self, operation: RequestOperation) -> bool {
        // ModelsList is a local catalog operation, not a supplier API.
        self.apis.iter().any(|api| api.operation == operation)
    }

    pub fn validate_model_operation(
        &self,
        kind: ModelKind,
        operation: RequestOperation,
    ) -> Result<(), ChannelContractError> {
        validate_model_operation(kind, operation)?;
        if !self.supports_operation(operation) {
            return Err(ChannelContractError::UnsupportedOperation);
        }
        Ok(())
    }

    pub fn validate_credential(
        &self,
        form: ChannelCredentialForm,
    ) -> Result<(), ChannelContractError> {
        if self.credential_form != form {
            return Err(ChannelContractError::IncompatibleCredential);
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<(), ChannelContractError> {
        let mut ids = std::collections::BTreeSet::new();
        let mut contracts = std::collections::BTreeSet::new();
        let mut defaults = 0;
        for api in self.apis {
            if !ids.insert(api.id)
                || !contracts.insert(api.request_contract)
                || api.operation != api.request_contract.operation()
                || api.response_adapter != api.request_contract.response_adapter()
                || (api.supports_streaming && api.operation != RequestOperation::Generation)
                || (api.is_default_generation && api.operation != RequestOperation::Generation)
                || match (self.credential_form, api.auth) {
                    (
                        ChannelCredentialForm::VertexServiceAccount,
                        ChannelApiAuth::VertexOauthBearer,
                    ) => false,
                    (ChannelCredentialForm::ApiKey, ChannelApiAuth::VertexOauthBearer)
                    | (ChannelCredentialForm::VertexServiceAccount, _) => true,
                    _ => false,
                }
            {
                return Err(ChannelContractError::InvalidDefinition);
            }
            defaults += usize::from(api.is_default_generation);
        }
        let declared_generation: std::collections::BTreeSet<_> = self
            .apis
            .iter()
            .filter(|api| api.operation == RequestOperation::Generation)
            .map(|api| api.id)
            .collect();
        let priority: std::collections::BTreeSet<_> =
            self.generation_api_priority.iter().copied().collect();
        if priority != declared_generation
            || priority.len() != self.generation_api_priority.len()
            || self.generation_api_priority.first().copied()
                != self
                    .apis
                    .iter()
                    .find(|api| api.is_default_generation)
                    .map(|api| api.id)
            || defaults != 1
            || self.rules_version != CHANNEL_RULES_VERSION
            || *self != self.channel_type.definition()
        {
            return Err(ChannelContractError::InvalidDefinition);
        }
        Ok(())
    }
}

const fn api(
    id: ChannelApiId,
    request_contract: ApiRequestContractId,
    is_default_generation: bool,
    auth: ChannelApiAuth,
    endpoint: ChannelEndpoint,
    constraint_policy: ChannelConstraintPolicy,
) -> ChannelApiDefinition {
    ChannelApiDefinition {
        id,
        request_contract,
        operation: request_contract.operation(),
        supports_streaming: matches!(request_contract.operation(), RequestOperation::Generation),
        is_default_generation,
        auth,
        endpoint,
        constraint_policy,
        response_adapter: request_contract.response_adapter(),
    }
}

impl ChannelType {
    pub const ALL: [Self; 10] = [
        Self::Openai,
        Self::Anthropic,
        Self::Gemini,
        Self::VertexAi,
        Self::OpenaiCompatible,
        Self::ResponsesCompatible,
        Self::AnthropicCompatible,
        Self::GeminiCompatible,
        Self::Deepseek,
        Self::Clinepass,
    ];

    pub const fn definition(self) -> ChannelDefinition {
        use ApiRequestContractId as C;
        use ChannelApiAuth as A;
        use ChannelApiId as I;
        use ChannelConstraintPolicy as P;
        use ChannelEndpoint as E;

        let (default_base_url, allows_base_url_override, credential_form, config_shape, apis): (
            Option<&'static str>,
            bool,
            ChannelCredentialForm,
            ChannelConfigShape,
            &'static [ChannelApiDefinition],
        ) = match self {
            Self::Openai => (
                Some("https://api.openai.com/v1"),
                true,
                ChannelCredentialForm::ApiKey,
                ChannelConfigShape::KnownApiRoot,
                const {
                    &[
                        api(
                            I::Responses,
                            C::Responses,
                            true,
                            A::BearerApiKey,
                            E::Responses,
                            P::Openai,
                        ),
                        api(
                            I::ChatCompletions,
                            C::ChatCompletions,
                            false,
                            A::BearerApiKey,
                            E::ChatCompletions,
                            P::Openai,
                        ),
                        api(
                            I::Embeddings,
                            C::OpenaiEmbeddings,
                            false,
                            A::BearerApiKey,
                            E::Embeddings,
                            P::Openai,
                        ),
                    ]
                },
            ),
            Self::Clinepass => (
                Some("https://api.cline.bot/api/v1"),
                true,
                ChannelCredentialForm::ApiKey,
                ChannelConfigShape::KnownApiRoot,
                const {
                    &[api(
                        I::ChatCompletions,
                        C::ChatCompletions,
                        true,
                        A::BearerApiKey,
                        E::ChatCompletions,
                        P::ClinepassChat,
                    )]
                },
            ),
            Self::Deepseek => (
                Some("https://api.deepseek.com"),
                true,
                ChannelCredentialForm::ApiKey,
                ChannelConfigShape::KnownApiRoot,
                const {
                    &[
                        api(
                            I::ChatCompletions,
                            C::ChatCompletions,
                            true,
                            A::BearerApiKey,
                            E::ChatCompletions,
                            P::DeepseekChat,
                        ),
                        api(
                            I::Responses,
                            C::Responses,
                            false,
                            A::BearerApiKey,
                            E::Responses,
                            P::DeepseekResponses,
                        ),
                        api(
                            I::Messages,
                            C::AnthropicMessages,
                            false,
                            A::AnthropicApiKey,
                            E::DeepseekMessages,
                            P::DeepseekMessages,
                        ),
                    ]
                },
            ),
            Self::Anthropic => (
                Some("https://api.anthropic.com/v1"),
                true,
                ChannelCredentialForm::ApiKey,
                ChannelConfigShape::KnownApiRoot,
                const {
                    &[api(
                        I::Messages,
                        C::AnthropicMessages,
                        true,
                        A::AnthropicApiKey,
                        E::Messages,
                        P::Anthropic,
                    )]
                },
            ),
            Self::Gemini => (
                Some("https://generativelanguage.googleapis.com/v1beta"),
                true,
                ChannelCredentialForm::ApiKey,
                ChannelConfigShape::KnownApiRoot,
                const {
                    &[
                        api(
                            I::GenerateContent,
                            C::GeminiGenerateContent,
                            true,
                            A::GeminiApiKey,
                            E::GeminiGenerateContent,
                            P::GeminiNative,
                        ),
                        api(
                            I::CountTokens,
                            C::GeminiCountTokens,
                            false,
                            A::GeminiApiKey,
                            E::GeminiCountTokens,
                            P::GeminiNative,
                        ),
                        api(
                            I::OpenaiChat,
                            C::ChatCompletions,
                            false,
                            A::BearerApiKey,
                            E::GeminiOpenaiChat,
                            P::GeminiOpenai,
                        ),
                        api(
                            I::OpenaiEmbeddings,
                            C::OpenaiEmbeddings,
                            false,
                            A::BearerApiKey,
                            E::GeminiOpenaiEmbeddings,
                            P::GeminiOpenai,
                        ),
                    ]
                },
            ),
            Self::VertexAi => (
                None,
                false,
                ChannelCredentialForm::VertexServiceAccount,
                ChannelConfigShape::VertexDeployment,
                const {
                    &[
                        api(
                            I::GenerateContent,
                            C::GeminiGenerateContent,
                            true,
                            A::VertexOauthBearer,
                            E::VertexGenerateContent,
                            P::VertexGemini,
                        ),
                        api(
                            I::CountTokens,
                            C::GeminiCountTokens,
                            false,
                            A::VertexOauthBearer,
                            E::VertexCountTokens,
                            P::VertexGemini,
                        ),
                    ]
                },
            ),
            Self::OpenaiCompatible => (
                None,
                true,
                ChannelCredentialForm::ApiKey,
                ChannelConfigShape::CompatibleApiRoot,
                const {
                    &[
                        api(
                            I::ChatCompletions,
                            C::ChatCompletions,
                            true,
                            A::BearerApiKey,
                            E::ChatCompletions,
                            P::OpenaiCompatible,
                        ),
                        api(
                            I::Embeddings,
                            C::OpenaiEmbeddings,
                            false,
                            A::BearerApiKey,
                            E::Embeddings,
                            P::OpenaiCompatible,
                        ),
                        api(
                            I::Rerank,
                            C::CompatibleRerank,
                            false,
                            A::BearerApiKey,
                            E::Rerank,
                            P::OpenaiCompatible,
                        ),
                    ]
                },
            ),
            Self::ResponsesCompatible => (
                None,
                true,
                ChannelCredentialForm::ApiKey,
                ChannelConfigShape::CompatibleApiRoot,
                const {
                    &[api(
                        I::Responses,
                        C::Responses,
                        true,
                        A::BearerApiKey,
                        E::Responses,
                        P::ResponsesCompatible,
                    )]
                },
            ),
            Self::AnthropicCompatible => (
                None,
                true,
                ChannelCredentialForm::ApiKey,
                ChannelConfigShape::CompatibleApiRoot,
                const {
                    &[api(
                        I::Messages,
                        C::AnthropicMessages,
                        true,
                        A::AnthropicApiKey,
                        E::Messages,
                        P::AnthropicCompatible,
                    )]
                },
            ),
            Self::GeminiCompatible => (
                None,
                true,
                ChannelCredentialForm::ApiKey,
                ChannelConfigShape::CompatibleApiRoot,
                const {
                    &[
                        api(
                            I::GenerateContent,
                            C::GeminiGenerateContent,
                            true,
                            A::GeminiApiKey,
                            E::GeminiGenerateContent,
                            P::GeminiCompatible,
                        ),
                        api(
                            I::CountTokens,
                            C::GeminiCountTokens,
                            false,
                            A::GeminiApiKey,
                            E::GeminiCountTokens,
                            P::GeminiCompatible,
                        ),
                    ]
                },
            ),
        };
        ChannelDefinition {
            channel_type: self,
            rules_version: CHANNEL_RULES_VERSION,
            credential_form,
            config_shape,
            default_base_url,
            allows_base_url_override,
            apis,
            generation_api_priority: self.generation_api_priority(),
        }
    }
}
