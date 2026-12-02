use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::enums::{RequestOperation, UpstreamProtocol};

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
    Cliproxyapi,
    Siliconflow,
    Openrouter,
    OpencodeZen,
    Xai,
    NewApi,
    OpencodeGo,
    CommandCode,
    OllamaCloud,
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
            Self::Cliproxyapi => "CLIPROXYAPI",
            Self::Siliconflow => "SILICONFLOW",
            Self::Openrouter => "OPENROUTER",
            Self::OpencodeZen => "OPENCODE_ZEN",
            Self::Xai => "XAI",
            Self::NewApi => "NEW_API",
            Self::OpencodeGo => "OPENCODE_GO",
            Self::CommandCode => "COMMAND_CODE",
            Self::OllamaCloud => "OLLAMA_CLOUD",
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
    ImagesGenerations,
    ImagesEdits,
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
            Self::ImagesGenerations => "images_generations",
            Self::ImagesEdits => "images_edits",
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
    ImagesGenerations,
    ImagesEdits,
    AnthropicMessages,
    GeminiGenerateContent,
    GeminiCountTokens,
    OpenaiEmbeddings,
    CompatibleRerank,
    SiliconflowImages,
    OpenrouterImages,
    XaiImagesGenerations,
    XaiImagesEdits,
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
    DeploymentRoot,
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
    CliproxyapiChat,
    CliproxyapiResponses,
    CliproxyapiMessages,
    CliproxyapiGemini,
    CliproxyapiImages,
    SiliconflowChat,
    SiliconflowMessages,
    SiliconflowImages,
    SiliconflowUtility,
    OpenrouterChat,
    OpenrouterResponses,
    OpenrouterMessages,
    OpenrouterImages,
    OpenrouterUtility,
    OpencodeZenChat,
    OpencodeZenResponses,
    OpencodeZenMessages,
    OpencodeZenGemini,
    XaiChat,
    XaiResponses,
    XaiImages,
    NewApiChat,
    NewApiResponses,
    NewApiMessages,
    NewApiGemini,
    NewApiImages,
    NewApiUtility,
    OllamaCloud,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ChannelEndpoint {
    Responses,
    ChatCompletions,
    ImagesGenerations,
    ImagesEdits,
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
    CliproxyapiResponses,
    CliproxyapiChatCompletions,
    CliproxyapiImagesGenerations,
    CliproxyapiImagesEdits,
    CliproxyapiMessages,
    CliproxyapiGeminiGenerateContent,
    OpenrouterImages,
    NewApiResponses,
    NewApiChatCompletions,
    NewApiMessages,
    NewApiGeminiGenerateContent,
    NewApiImagesGenerations,
    NewApiImagesEdits,
    NewApiEmbeddings,
    NewApiRerank,
    OpencodeGoChatCompletions,
    OpencodeGoResponses,
    OpencodeGoMessages,
    OpencodeGoGeminiGenerateContent,
}

/// Response, streaming and usage projection recipes reuse the existing codecs;
/// supplier constraints and authentication remain independently channel-owned.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ChannelResponseAdapter {
    OpenaiChatCompletions,
    Responses,
    OpenaiImages,
    AnthropicMessages,
    GeminiGenerateContent,
    GeminiCountTokens,
    OpenaiEmbeddings,
    CompatibleRerank,
    SiliconflowImages,
    OpenrouterImages,
}

/// Selects a closed, code-owned channel option set. Concrete default values
/// live in the matching `ChannelConfig` variant, so Manager renders a typed
/// control instead of inventing a default or exposing a JSON editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ChannelOptionsShape {
    None,
    OpenrouterParameterSupport,
    OpencodeGoFixedSession,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ChannelApiDefinition {
    pub id: ChannelApiId,
    pub request_contract: ApiRequestContractId,
    pub operations: &'static [RequestOperation],
    pub supports_streaming: bool,
    pub is_default_generation: bool,
    pub auth: ChannelApiAuth,
    pub endpoint: ChannelEndpoint,
    pub constraint_policy: ChannelConstraintPolicy,
    pub response_adapter: ChannelResponseAdapter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ModelDiscoveryCapability {
    pub supported: bool,
    pub public_catalog: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ChannelDefinition {
    pub channel_type: ChannelType,
    pub credential_form: ChannelCredentialForm,
    pub config_shape: ChannelConfigShape,
    pub options_shape: ChannelOptionsShape,
    pub default_base_url: Option<&'static str>,
    pub allows_base_url_override: bool,
    pub model_discovery: ModelDiscoveryCapability,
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
}

impl ApiRequestContractId {
    pub const fn implemented_operations(self) -> &'static [RequestOperation] {
        const CONVERSATION: [RequestOperation; 1] = [RequestOperation::Conversation];
        const IMAGE_GENERATION: [RequestOperation; 1] = [RequestOperation::ImageGeneration];
        const IMAGE_EDIT: [RequestOperation; 1] = [RequestOperation::ImageEdit];
        const GEMINI_GENERATE_CONTENT: [RequestOperation; 3] = [
            RequestOperation::Conversation,
            RequestOperation::ImageGeneration,
            RequestOperation::ImageEdit,
        ];
        const COUNT_TOKENS: [RequestOperation; 1] = [RequestOperation::CountTokens];
        const EMBEDDING: [RequestOperation; 1] = [RequestOperation::Embedding];
        const RERANK: [RequestOperation; 1] = [RequestOperation::Rerank];
        const SILICONFLOW_IMAGES: [RequestOperation; 2] = [
            RequestOperation::ImageGeneration,
            RequestOperation::ImageEdit,
        ];
        const OPENROUTER_IMAGES: [RequestOperation; 2] = [
            RequestOperation::ImageGeneration,
            RequestOperation::ImageEdit,
        ];
        match self {
            Self::ChatCompletions | Self::Responses | Self::AnthropicMessages => &CONVERSATION,
            Self::ImagesGenerations => &IMAGE_GENERATION,
            Self::ImagesEdits => &IMAGE_EDIT,
            Self::XaiImagesGenerations => &IMAGE_GENERATION,
            Self::XaiImagesEdits => &IMAGE_EDIT,
            Self::GeminiGenerateContent => &GEMINI_GENERATE_CONTENT,
            Self::GeminiCountTokens => &COUNT_TOKENS,
            Self::OpenaiEmbeddings => &EMBEDDING,
            Self::CompatibleRerank => &RERANK,
            Self::SiliconflowImages => &SILICONFLOW_IMAGES,
            Self::OpenrouterImages => &OPENROUTER_IMAGES,
        }
    }

    pub const fn response_adapter(self) -> ChannelResponseAdapter {
        match self {
            Self::ChatCompletions => ChannelResponseAdapter::OpenaiChatCompletions,
            Self::Responses => ChannelResponseAdapter::Responses,
            Self::ImagesGenerations | Self::ImagesEdits => ChannelResponseAdapter::OpenaiImages,
            Self::AnthropicMessages => ChannelResponseAdapter::AnthropicMessages,
            Self::GeminiGenerateContent => ChannelResponseAdapter::GeminiGenerateContent,
            Self::GeminiCountTokens => ChannelResponseAdapter::GeminiCountTokens,
            Self::OpenaiEmbeddings => ChannelResponseAdapter::OpenaiEmbeddings,
            Self::CompatibleRerank => ChannelResponseAdapter::CompatibleRerank,
            Self::SiliconflowImages => ChannelResponseAdapter::SiliconflowImages,
            Self::OpenrouterImages => ChannelResponseAdapter::OpenrouterImages,
            Self::XaiImagesGenerations | Self::XaiImagesEdits => {
                ChannelResponseAdapter::OpenaiImages
            }
        }
    }

    /// Codec identity is intentionally only four-way; it is not channel identity.
    pub const fn wire_protocol(self) -> UpstreamProtocol {
        match self {
            Self::ChatCompletions
            | Self::ImagesGenerations
            | Self::ImagesEdits
            | Self::OpenaiEmbeddings
            | Self::CompatibleRerank
            | Self::SiliconflowImages
            | Self::OpenrouterImages => UpstreamProtocol::Openai,
            Self::XaiImagesGenerations | Self::XaiImagesEdits => UpstreamProtocol::Openai,
            Self::Responses => UpstreamProtocol::Responses,
            Self::AnthropicMessages => UpstreamProtocol::Anthropic,
            Self::GeminiGenerateContent | Self::GeminiCountTokens => UpstreamProtocol::Gemini,
        }
    }

    pub const fn accepts_patch(self) -> bool {
        matches!(
            self,
            Self::ChatCompletions
                | Self::Responses
                | Self::ImagesGenerations
                | Self::ImagesEdits
                | Self::AnthropicMessages
                | Self::GeminiGenerateContent
                | Self::SiliconflowImages
                | Self::OpenrouterImages
        )
    }
}

impl ChannelApiIdentity {
    pub fn definition(self) -> Result<&'static ChannelApiDefinition, ChannelContractError> {
        self.channel_type.definition().api(self.api_id)
    }
}

impl ChannelApiDefinition {
    pub const fn implemented_operations(&self) -> &'static [RequestOperation] {
        self.operations
    }

    pub fn implements_operation(&self, operation: RequestOperation) -> bool {
        self.implemented_operations().contains(&operation)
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
        self.implements_request_operation(operation)
    }

    pub fn implements_request_operation(&self, operation: RequestOperation) -> bool {
        self.apis
            .iter()
            .any(|api| api.implements_operation(operation))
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
                || api.operations.is_empty()
                || api.operations.iter().any(|operation| {
                    !api.request_contract
                        .implemented_operations()
                        .contains(operation)
                })
                || api.response_adapter != api.request_contract.response_adapter()
                || (api.supports_streaming
                    && !api.implemented_operations().iter().any(|operation| {
                        matches!(
                            operation,
                            RequestOperation::Conversation
                                | RequestOperation::ImageGeneration
                                | RequestOperation::ImageEdit
                        )
                    }))
                || (api.is_default_generation
                    && !api.implements_operation(RequestOperation::Conversation))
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
            .filter(|api| api.implements_operation(RequestOperation::Conversation))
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
    api_with_options(
        id,
        request_contract,
        request_contract.implemented_operations(),
        matches!(
            request_contract,
            ApiRequestContractId::ChatCompletions
                | ApiRequestContractId::Responses
                | ApiRequestContractId::ImagesGenerations
                | ApiRequestContractId::ImagesEdits
                | ApiRequestContractId::AnthropicMessages
                | ApiRequestContractId::GeminiGenerateContent
                | ApiRequestContractId::OpenrouterImages
        ),
        is_default_generation,
        auth,
        endpoint,
        constraint_policy,
    )
}

const fn api_with_options(
    id: ChannelApiId,
    request_contract: ApiRequestContractId,
    operations: &'static [RequestOperation],
    supports_streaming: bool,
    is_default_generation: bool,
    auth: ChannelApiAuth,
    endpoint: ChannelEndpoint,
    constraint_policy: ChannelConstraintPolicy,
) -> ChannelApiDefinition {
    ChannelApiDefinition {
        id,
        request_contract,
        operations,
        supports_streaming,
        is_default_generation,
        auth,
        endpoint,
        constraint_policy,
        response_adapter: request_contract.response_adapter(),
    }
}

impl ChannelType {
    /// The typed option set is owned here, never inferred by a client.
    pub const fn options_shape(self) -> ChannelOptionsShape {
        match self {
            Self::Openrouter => ChannelOptionsShape::OpenrouterParameterSupport,
            Self::OpencodeGo => ChannelOptionsShape::OpencodeGoFixedSession,
            _ => ChannelOptionsShape::None,
        }
    }

    pub const ALL: [Self; 19] = [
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
        Self::Cliproxyapi,
        Self::Siliconflow,
        Self::Openrouter,
        Self::OpencodeZen,
        Self::Xai,
        Self::NewApi,
        Self::OpencodeGo,
        Self::CommandCode,
        Self::OllamaCloud,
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
                            I::ImagesGenerations,
                            C::ImagesGenerations,
                            false,
                            A::BearerApiKey,
                            E::ImagesGenerations,
                            P::Openai,
                        ),
                        api(
                            I::ImagesEdits,
                            C::ImagesEdits,
                            false,
                            A::BearerApiKey,
                            E::ImagesEdits,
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
            Self::Cliproxyapi => (
                None,
                true,
                ChannelCredentialForm::ApiKey,
                ChannelConfigShape::DeploymentRoot,
                const {
                    &[
                        api(
                            I::ChatCompletions,
                            C::ChatCompletions,
                            true,
                            A::BearerApiKey,
                            E::CliproxyapiChatCompletions,
                            P::CliproxyapiChat,
                        ),
                        api(
                            I::Responses,
                            C::Responses,
                            false,
                            A::BearerApiKey,
                            E::CliproxyapiResponses,
                            P::CliproxyapiResponses,
                        ),
                        api(
                            I::Messages,
                            C::AnthropicMessages,
                            false,
                            A::BearerApiKey,
                            E::CliproxyapiMessages,
                            P::CliproxyapiMessages,
                        ),
                        api_with_options(
                            I::GenerateContent,
                            C::GeminiGenerateContent,
                            &[RequestOperation::Conversation],
                            true,
                            false,
                            A::BearerApiKey,
                            E::CliproxyapiGeminiGenerateContent,
                            P::CliproxyapiGemini,
                        ),
                        api(
                            I::ImagesGenerations,
                            C::ImagesGenerations,
                            false,
                            A::BearerApiKey,
                            E::CliproxyapiImagesGenerations,
                            P::CliproxyapiImages,
                        ),
                        api(
                            I::ImagesEdits,
                            C::ImagesEdits,
                            false,
                            A::BearerApiKey,
                            E::CliproxyapiImagesEdits,
                            P::CliproxyapiImages,
                        ),
                    ]
                },
            ),
            Self::Siliconflow => (
                Some("https://api.siliconflow.cn/v1"),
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
                            P::SiliconflowChat,
                        ),
                        api(
                            I::Messages,
                            C::AnthropicMessages,
                            false,
                            A::BearerApiKey,
                            E::Messages,
                            P::SiliconflowMessages,
                        ),
                        api_with_options(
                            I::ImagesGenerations,
                            C::SiliconflowImages,
                            C::SiliconflowImages.implemented_operations(),
                            false,
                            false,
                            A::BearerApiKey,
                            E::ImagesGenerations,
                            P::SiliconflowImages,
                        ),
                        api(
                            I::Embeddings,
                            C::OpenaiEmbeddings,
                            false,
                            A::BearerApiKey,
                            E::Embeddings,
                            P::SiliconflowUtility,
                        ),
                        api(
                            I::Rerank,
                            C::CompatibleRerank,
                            false,
                            A::BearerApiKey,
                            E::Rerank,
                            P::SiliconflowUtility,
                        ),
                    ]
                },
            ),
            Self::Openrouter => (
                Some("https://openrouter.ai/api/v1"),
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
                            P::OpenrouterChat,
                        ),
                        api(
                            I::Responses,
                            C::Responses,
                            false,
                            A::BearerApiKey,
                            E::Responses,
                            P::OpenrouterResponses,
                        ),
                        api(
                            I::Messages,
                            C::AnthropicMessages,
                            false,
                            A::BearerApiKey,
                            E::Messages,
                            P::OpenrouterMessages,
                        ),
                        api_with_options(
                            I::ImagesGenerations,
                            C::OpenrouterImages,
                            C::OpenrouterImages.implemented_operations(),
                            true,
                            false,
                            A::BearerApiKey,
                            E::OpenrouterImages,
                            P::OpenrouterImages,
                        ),
                        api(
                            I::Embeddings,
                            C::OpenaiEmbeddings,
                            false,
                            A::BearerApiKey,
                            E::Embeddings,
                            P::OpenrouterUtility,
                        ),
                        api(
                            I::Rerank,
                            C::CompatibleRerank,
                            false,
                            A::BearerApiKey,
                            E::Rerank,
                            P::OpenrouterUtility,
                        ),
                    ]
                },
            ),
            Self::OpencodeZen => (
                Some("https://opencode.ai/zen/v1"),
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
                            P::OpencodeZenChat,
                        ),
                        api(
                            I::Responses,
                            C::Responses,
                            false,
                            A::BearerApiKey,
                            E::Responses,
                            P::OpencodeZenResponses,
                        ),
                        api(
                            I::Messages,
                            C::AnthropicMessages,
                            false,
                            A::AnthropicApiKey,
                            E::Messages,
                            P::OpencodeZenMessages,
                        ),
                        // The Gemini request contract also describes image
                        // generation and editing. OpenCode Zen publishes this
                        // entry for Conversation only, exactly like
                        // CLIProxyAPI's Gemini entry, so no independent image
                        // operation can ever select it.
                        api_with_options(
                            I::GenerateContent,
                            C::GeminiGenerateContent,
                            &[RequestOperation::Conversation],
                            true,
                            false,
                            A::GeminiApiKey,
                            E::GeminiGenerateContent,
                            P::OpencodeZenGemini,
                        ),
                    ]
                },
            ),
            Self::Xai => (
                Some("https://api.x.ai/v1"),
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
                            P::XaiResponses,
                        ),
                        api(
                            I::ChatCompletions,
                            C::ChatCompletions,
                            false,
                            A::BearerApiKey,
                            E::ChatCompletions,
                            P::XaiChat,
                        ),
                        api_with_options(
                            I::ImagesGenerations,
                            C::XaiImagesGenerations,
                            C::XaiImagesGenerations.implemented_operations(),
                            false,
                            false,
                            A::BearerApiKey,
                            E::ImagesGenerations,
                            P::XaiImages,
                        ),
                        api_with_options(
                            I::ImagesEdits,
                            C::XaiImagesEdits,
                            C::XaiImagesEdits.implemented_operations(),
                            false,
                            false,
                            A::BearerApiKey,
                            E::ImagesEdits,
                            P::XaiImages,
                        ),
                    ]
                },
            ),
            Self::NewApi => (
                None,
                true,
                ChannelCredentialForm::ApiKey,
                ChannelConfigShape::DeploymentRoot,
                const {
                    &[
                        api(
                            I::ChatCompletions,
                            C::ChatCompletions,
                            true,
                            A::BearerApiKey,
                            E::NewApiChatCompletions,
                            P::NewApiChat,
                        ),
                        api(
                            I::Responses,
                            C::Responses,
                            false,
                            A::BearerApiKey,
                            E::NewApiResponses,
                            P::NewApiResponses,
                        ),
                        api(
                            I::Messages,
                            C::AnthropicMessages,
                            false,
                            A::BearerApiKey,
                            E::NewApiMessages,
                            P::NewApiMessages,
                        ),
                        api_with_options(
                            I::GenerateContent,
                            C::GeminiGenerateContent,
                            &[RequestOperation::Conversation],
                            true,
                            false,
                            A::BearerApiKey,
                            E::NewApiGeminiGenerateContent,
                            P::NewApiGemini,
                        ),
                        api(
                            I::ImagesGenerations,
                            C::ImagesGenerations,
                            false,
                            A::BearerApiKey,
                            E::NewApiImagesGenerations,
                            P::NewApiImages,
                        ),
                        api(
                            I::ImagesEdits,
                            C::ImagesEdits,
                            false,
                            A::BearerApiKey,
                            E::NewApiImagesEdits,
                            P::NewApiImages,
                        ),
                        api(
                            I::Embeddings,
                            C::OpenaiEmbeddings,
                            false,
                            A::BearerApiKey,
                            E::NewApiEmbeddings,
                            P::NewApiUtility,
                        ),
                        api(
                            I::Rerank,
                            C::CompatibleRerank,
                            false,
                            A::BearerApiKey,
                            E::NewApiRerank,
                            P::NewApiUtility,
                        ),
                    ]
                },
            ),
            Self::OpencodeGo => (
                Some("https://opencode.ai/inference/go"),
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
                            E::OpencodeGoChatCompletions,
                            P::OpenaiCompatible,
                        ),
                        api(
                            I::Responses,
                            C::Responses,
                            false,
                            A::BearerApiKey,
                            E::OpencodeGoResponses,
                            P::ResponsesCompatible,
                        ),
                        api(
                            I::Messages,
                            C::AnthropicMessages,
                            false,
                            A::BearerApiKey,
                            E::OpencodeGoMessages,
                            P::AnthropicCompatible,
                        ),
                        api_with_options(
                            I::GenerateContent,
                            C::GeminiGenerateContent,
                            &[RequestOperation::Conversation],
                            true,
                            false,
                            A::BearerApiKey,
                            E::OpencodeGoGeminiGenerateContent,
                            P::GeminiCompatible,
                        ),
                    ]
                },
            ),
            Self::CommandCode => (
                Some("https://api.commandcode.ai/provider/v1"),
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
                            P::OpenaiCompatible,
                        ),
                        api(
                            I::Responses,
                            C::Responses,
                            false,
                            A::BearerApiKey,
                            E::Responses,
                            P::ResponsesCompatible,
                        ),
                        api(
                            I::Messages,
                            C::AnthropicMessages,
                            false,
                            A::BearerApiKey,
                            E::Messages,
                            P::AnthropicCompatible,
                        ),
                    ]
                },
            ),
            Self::OllamaCloud => (
                Some("https://ollama.com/v1"),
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
                            P::OllamaCloud,
                        ),
                        api(
                            I::Responses,
                            C::Responses,
                            false,
                            A::BearerApiKey,
                            E::Responses,
                            P::OllamaCloud,
                        ),
                        api(
                            I::Messages,
                            C::AnthropicMessages,
                            false,
                            A::BearerApiKey,
                            E::Messages,
                            P::OllamaCloud,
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
                            I::ImagesGenerations,
                            C::ImagesGenerations,
                            false,
                            A::BearerApiKey,
                            E::ImagesGenerations,
                            P::OpenaiCompatible,
                        ),
                        api(
                            I::ImagesEdits,
                            C::ImagesEdits,
                            false,
                            A::BearerApiKey,
                            E::ImagesEdits,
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
            credential_form,
            config_shape,
            options_shape: self.options_shape(),
            default_base_url,
            allows_base_url_override,
            model_discovery: ModelDiscoveryCapability {
                supported: !matches!(self, ChannelType::VertexAi),
                public_catalog: matches!(
                    self,
                    Self::Clinepass | Self::CommandCode | Self::OllamaCloud
                ),
            },
            apis,
            generation_api_priority: self.generation_api_priority(),
        }
    }
}
