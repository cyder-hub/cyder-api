use std::fmt;

use axum::http::{HeaderMap, Method};
use reqwest::Url;

use cyder_domain::channel::{
    ApiRequestContractId, ChannelApiAuth, ChannelApiIdentity, ChannelConfig, ChannelConfigError,
    ChannelContractError, ChannelEndpoint, ChannelResponseAdapter,
};
use cyder_domain::enums::UpstreamProtocol;

use super::{
    provider_credential::{
        ProviderCredential, ProviderCredentialError, apply_channel_api_auth_header,
    },
    provider_http::{
        ANTHROPIC_VERSION, ANTHROPIC_VERSION_HEADER, ProviderHttpUrlError, validate_gemini_model_id,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChannelRequestMode {
    NonStream,
    Stream,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ChannelAdapterError {
    InvalidChannelConfig(ChannelConfigError),
    InvalidApi(ChannelContractError),
    ConfigChannelMismatch,
    StreamingUnsupported,
    UpstreamModelRequired,
    InvalidGeminiModel(ProviderHttpUrlError),
    InvalidApiRoot,
    InvalidCredential(ProviderCredentialError),
}

impl fmt::Display for ChannelAdapterError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidChannelConfig(_) => "channel configuration is invalid",
            Self::InvalidApi(_) => "channel API is invalid",
            Self::ConfigChannelMismatch => {
                "channel configuration does not match the selected channel API"
            }
            Self::StreamingUnsupported => "channel API does not support streaming",
            Self::UpstreamModelRequired => "upstream model is required",
            Self::InvalidGeminiModel(_) => "Gemini upstream model is invalid",
            Self::InvalidApiRoot => "channel API root cannot be used as a URL base",
            Self::InvalidCredential(_) => "provider credential cannot satisfy channel API auth",
        })
    }
}

impl std::error::Error for ChannelAdapterError {}

/// A request-local, code-owned transport contract. It contains no secret and
/// cannot carry a user path override or a legacy Source/Profile identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ChannelRequestTarget {
    identity: ChannelApiIdentity,
    request_contract: ApiRequestContractId,
    upstream_protocol: UpstreamProtocol,
    response_adapter: ChannelResponseAdapter,
    auth: ChannelApiAuth,
    method: Method,
    mode: ChannelRequestMode,
    url: Url,
    use_proxy: bool,
}

impl ChannelRequestTarget {
    pub(crate) const fn identity(&self) -> ChannelApiIdentity {
        self.identity
    }

    pub(crate) const fn request_contract(&self) -> ApiRequestContractId {
        self.request_contract
    }

    pub(crate) const fn upstream_protocol(&self) -> UpstreamProtocol {
        self.upstream_protocol
    }

    #[cfg(test)]
    pub(crate) const fn response_adapter(&self) -> ChannelResponseAdapter {
        self.response_adapter
    }

    pub(crate) const fn auth(&self) -> ChannelApiAuth {
        self.auth
    }

    pub(crate) fn method(&self) -> &Method {
        &self.method
    }

    #[cfg(test)]
    pub(crate) const fn mode(&self) -> ChannelRequestMode {
        self.mode
    }

    pub(crate) fn url(&self) -> &Url {
        &self.url
    }

    pub(crate) const fn use_proxy(&self) -> bool {
        self.use_proxy
    }
}

pub(crate) fn append_segments(
    root: &mut Url,
    segments: &[&str],
) -> Result<(), ChannelAdapterError> {
    let mut path = root
        .path_segments_mut()
        .map_err(|_| ChannelAdapterError::InvalidApiRoot)?;
    path.pop_if_empty();
    for segment in segments {
        path.push(segment);
    }
    Ok(())
}

fn gemini_action(mode: ChannelRequestMode) -> &'static str {
    match mode {
        ChannelRequestMode::NonStream => "generateContent",
        ChannelRequestMode::Stream => "streamGenerateContent",
    }
}

fn append_model_action(
    root: &mut Url,
    upstream_model: &str,
    action: &str,
) -> Result<(), ChannelAdapterError> {
    validate_gemini_model_id(upstream_model).map_err(ChannelAdapterError::InvalidGeminiModel)?;
    let terminal = format!("{upstream_model}:{action}");
    append_segments(root, &["models", &terminal])
}

pub(crate) fn resolve_channel_request_target(
    config: &ChannelConfig,
    identity: ChannelApiIdentity,
    upstream_model: &str,
    mode: ChannelRequestMode,
) -> Result<ChannelRequestTarget, ChannelAdapterError> {
    config
        .validate()
        .map_err(ChannelAdapterError::InvalidChannelConfig)?;
    if config.channel_type() != identity.channel_type {
        return Err(ChannelAdapterError::ConfigChannelMismatch);
    }
    let api = identity
        .definition()
        .map_err(ChannelAdapterError::InvalidApi)?;
    if mode == ChannelRequestMode::Stream && !api.supports_streaming {
        return Err(ChannelAdapterError::StreamingUnsupported);
    }
    if upstream_model.is_empty() {
        return Err(ChannelAdapterError::UpstreamModelRequired);
    }

    let mut url = config
        .resolved_api_root()
        .map_err(ChannelAdapterError::InvalidChannelConfig)?;
    use ChannelEndpoint as E;
    match api.endpoint {
        E::Responses => append_segments(&mut url, &["responses"]),
        E::ChatCompletions => append_segments(&mut url, &["chat", "completions"]),
        E::ImagesGenerations => append_segments(&mut url, &["images", "generations"]),
        E::ImagesEdits => append_segments(&mut url, &["images", "edits"]),
        // OpenRouter serves generation and reference-image editing from one
        // `/images` route; Cyder never fabricates an upstream `/images/edits`.
        E::OpenrouterImages => append_segments(&mut url, &["images"]),
        E::Embeddings => append_segments(&mut url, &["embeddings"]),
        E::Messages => append_segments(&mut url, &["messages"]),
        E::DeepseekMessages => append_segments(&mut url, &["anthropic", "v1", "messages"]),
        E::CliproxyapiResponses | E::NewApiResponses => {
            append_segments(&mut url, &["v1", "responses"])
        }
        E::CliproxyapiChatCompletions | E::NewApiChatCompletions => {
            append_segments(&mut url, &["v1", "chat", "completions"])
        }
        E::CliproxyapiImagesGenerations | E::NewApiImagesGenerations => {
            append_segments(&mut url, &["v1", "images", "generations"])
        }
        E::CliproxyapiImagesEdits | E::NewApiImagesEdits => {
            append_segments(&mut url, &["v1", "images", "edits"])
        }
        E::CliproxyapiMessages | E::NewApiMessages => {
            append_segments(&mut url, &["v1", "messages"])
        }
        E::CliproxyapiGeminiGenerateContent | E::NewApiGeminiGenerateContent => {
            append_segments(&mut url, &["v1beta"])?;
            append_model_action(&mut url, upstream_model, gemini_action(mode))?;
            if mode == ChannelRequestMode::Stream {
                url.query_pairs_mut().append_pair("alt", "sse");
            }
            Ok(())
        }
        E::GeminiGenerateContent | E::VertexGenerateContent => {
            append_model_action(&mut url, upstream_model, gemini_action(mode))?;
            if mode == ChannelRequestMode::Stream {
                url.query_pairs_mut().append_pair("alt", "sse");
            }
            Ok(())
        }
        E::GeminiCountTokens | E::VertexCountTokens => {
            append_model_action(&mut url, upstream_model, "countTokens")
        }
        E::GeminiOpenaiChat => append_segments(&mut url, &["openai", "chat", "completions"]),
        E::GeminiOpenaiEmbeddings => append_segments(&mut url, &["openai", "embeddings"]),
        E::Rerank => append_segments(&mut url, &["rerank"]),
        E::NewApiEmbeddings => append_segments(&mut url, &["v1", "embeddings"]),
        E::NewApiRerank => append_segments(&mut url, &["v1", "rerank"]),
        E::OpencodeGoChatCompletions => {
            append_segments(&mut url, &["openai", "v1", "chat", "completions"])
        }
        E::OpencodeGoResponses => append_segments(&mut url, &["openai", "v1", "responses"]),
        E::OpencodeGoMessages => append_segments(&mut url, &["anthropic", "v1", "messages"]),
        E::OpencodeGoGeminiGenerateContent => {
            append_segments(&mut url, &["google", "v1beta"])?;
            append_model_action(&mut url, upstream_model, gemini_action(mode))?;
            if mode == ChannelRequestMode::Stream {
                url.query_pairs_mut().append_pair("alt", "sse");
            }
            Ok(())
        }
    }?;

    Ok(ChannelRequestTarget {
        identity,
        request_contract: api.request_contract,
        upstream_protocol: api.request_contract.wire_protocol(),
        response_adapter: api.response_adapter,
        auth: api.auth,
        method: Method::POST,
        mode,
        url,
        use_proxy: config.use_proxy(),
    })
}

/// Installs the selected API's exact auth contract and its code-owned headers.
/// Every other auth form is removed first, so credentials cannot cross APIs.
pub(crate) fn apply_channel_request_authentication(
    headers: &mut HeaderMap,
    target: &ChannelRequestTarget,
    credential: &ProviderCredential,
) -> Result<(), ChannelAdapterError> {
    apply_channel_api_auth_header(headers, target.auth, credential)
        .map_err(ChannelAdapterError::InvalidCredential)?;
    headers.remove(ANTHROPIC_VERSION_HEADER);
    if target.auth == ChannelApiAuth::AnthropicApiKey
        || (matches!(
            target.identity.channel_type,
            cyder_domain::channel::ChannelType::OpencodeGo
                | cyder_domain::channel::ChannelType::CommandCode
                | cyder_domain::channel::ChannelType::OllamaCloud
        ) && target.request_contract == ApiRequestContractId::AnthropicMessages)
    {
        headers.insert(
            ANTHROPIC_VERSION_HEADER,
            ANTHROPIC_VERSION
                .parse()
                .expect("the code-owned Anthropic version is a valid header value"),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;
    use cyder_domain::channel::{
        ChannelApiId, ChannelType, CompatibleApiRootConfig, DeploymentRootConfig,
        KnownApiRootConfig, OpenrouterChannelConfig, VertexChannelConfig,
    };

    use super::*;

    fn config(channel_type: ChannelType) -> ChannelConfig {
        let known = || KnownApiRootConfig {
            generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                channel_type,
            ),
            base_url_override: Some("https://gateway.example/root".to_string()),
            use_proxy: true,
        };
        let compatible = || CompatibleApiRootConfig {
            generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                channel_type,
            ),
            base_url: "https://compatible.example/api/v9".to_string(),
            use_proxy: false,
        };
        match channel_type {
            ChannelType::Openai => ChannelConfig::Openai(known()),
            ChannelType::Anthropic => ChannelConfig::Anthropic(known()),
            ChannelType::Gemini => ChannelConfig::Gemini(known()),
            ChannelType::Deepseek => ChannelConfig::Deepseek(known()),
            ChannelType::Clinepass => ChannelConfig::Clinepass(known()),
            ChannelType::Siliconflow => ChannelConfig::Siliconflow(known()),
            ChannelType::Cliproxyapi => ChannelConfig::Cliproxyapi(DeploymentRootConfig {
                generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                    channel_type,
                ),
                base_url: "https://gateway.example/cli".to_string(),
                use_proxy: true,
            }),
            ChannelType::VertexAi => ChannelConfig::VertexAi(VertexChannelConfig {
                generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                    cyder_domain::channel::ChannelType::VertexAi,
                ),
                project: "project-1".to_string(),
                location: "us-central1".to_string(),
                use_proxy: true,
            }),
            ChannelType::OpenaiCompatible => ChannelConfig::OpenaiCompatible(compatible()),
            ChannelType::ResponsesCompatible => ChannelConfig::ResponsesCompatible(compatible()),
            ChannelType::AnthropicCompatible => ChannelConfig::AnthropicCompatible(compatible()),
            ChannelType::GeminiCompatible => ChannelConfig::GeminiCompatible(compatible()),
            ChannelType::Openrouter => ChannelConfig::Openrouter(OpenrouterChannelConfig {
                generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                    channel_type,
                ),
                base_url_override: Some("https://gateway.example/openrouter".to_string()),
                use_proxy: true,
                options: cyder_domain::channel::OpenRouterOptions::default(),
            }),
            ChannelType::OpencodeZen => ChannelConfig::OpencodeZen(known()),
            ChannelType::CommandCode => ChannelConfig::CommandCode(known()),
            ChannelType::OllamaCloud => ChannelConfig::OllamaCloud(known()),
            ChannelType::OpencodeGo => {
                ChannelConfig::OpencodeGo(cyder_domain::channel::OpencodeGoChannelConfig {
                    base_url_override: Some("https://gateway.example/root".into()),
                    use_proxy: true,
                    ..cyder_domain::channel::OpencodeGoChannelConfig::for_channel()
                })
            }
            ChannelType::Xai => ChannelConfig::Xai(known()),
            ChannelType::NewApi => ChannelConfig::NewApi(DeploymentRootConfig {
                generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                    channel_type,
                ),
                base_url: "https://gateway.example/new-api".to_string(),
                use_proxy: true,
            }),
        }
    }

    fn id(channel_type: ChannelType, api_id: ChannelApiId) -> ChannelApiIdentity {
        ChannelApiIdentity {
            channel_type,
            api_id,
        }
    }

    #[test]
    fn all_seventeen_channel_apis_have_fixed_non_stream_targets() {
        use ChannelApiId as I;
        use ChannelType as C;
        let cases = [
            (
                C::Openai,
                I::Responses,
                "https://gateway.example/root/responses",
            ),
            (
                C::Openai,
                I::ChatCompletions,
                "https://gateway.example/root/chat/completions",
            ),
            (
                C::Openai,
                I::Embeddings,
                "https://gateway.example/root/embeddings",
            ),
            (
                C::Anthropic,
                I::Messages,
                "https://gateway.example/root/messages",
            ),
            (
                C::Gemini,
                I::GenerateContent,
                "https://gateway.example/root/models/model-1:generateContent",
            ),
            (
                C::Gemini,
                I::CountTokens,
                "https://gateway.example/root/models/model-1:countTokens",
            ),
            (
                C::Gemini,
                I::OpenaiChat,
                "https://gateway.example/root/openai/chat/completions",
            ),
            (
                C::Gemini,
                I::OpenaiEmbeddings,
                "https://gateway.example/root/openai/embeddings",
            ),
            (
                C::VertexAi,
                I::GenerateContent,
                "https://us-central1-aiplatform.googleapis.com/v1/projects/project-1/locations/us-central1/publishers/google/models/model-1:generateContent",
            ),
            (
                C::VertexAi,
                I::CountTokens,
                "https://us-central1-aiplatform.googleapis.com/v1/projects/project-1/locations/us-central1/publishers/google/models/model-1:countTokens",
            ),
            (
                C::OpenaiCompatible,
                I::ChatCompletions,
                "https://compatible.example/api/v9/chat/completions",
            ),
            (
                C::OpenaiCompatible,
                I::Embeddings,
                "https://compatible.example/api/v9/embeddings",
            ),
            (
                C::OpenaiCompatible,
                I::Rerank,
                "https://compatible.example/api/v9/rerank",
            ),
            (
                C::ResponsesCompatible,
                I::Responses,
                "https://compatible.example/api/v9/responses",
            ),
            (
                C::AnthropicCompatible,
                I::Messages,
                "https://compatible.example/api/v9/messages",
            ),
            (
                C::GeminiCompatible,
                I::GenerateContent,
                "https://compatible.example/api/v9/models/model-1:generateContent",
            ),
            (
                C::GeminiCompatible,
                I::CountTokens,
                "https://compatible.example/api/v9/models/model-1:countTokens",
            ),
        ];
        assert_eq!(cases.len(), 17);
        for (channel, api, expected) in cases {
            let target = resolve_channel_request_target(
                &config(channel),
                id(channel, api),
                "model-1",
                ChannelRequestMode::NonStream,
            )
            .unwrap();
            assert_eq!(
                target.url().as_str(),
                expected,
                "channel={channel:?} api={api:?}"
            );
            assert_eq!(target.identity(), id(channel, api));
            assert_eq!(
                target.request_contract(),
                id(channel, api).definition().unwrap().request_contract
            );
            assert_eq!(
                target.response_adapter(),
                id(channel, api).definition().unwrap().response_adapter
            );
            assert_eq!(
                target.upstream_protocol(),
                target.request_contract().wire_protocol()
            );
            assert_eq!(target.use_proxy(), config(channel).use_proxy());
            assert_eq!(target.method(), Method::POST);
            assert_eq!(target.mode(), ChannelRequestMode::NonStream);
        }
    }

    #[test]
    fn known_channels_use_code_owned_default_roots_and_vertex_global_host() {
        use ChannelApiId as I;
        use ChannelType as C;
        for (config, identity, expected) in [
            (
                ChannelConfig::Openai(KnownApiRootConfig::default()),
                id(C::Openai, I::Responses),
                "https://api.openai.com/v1/responses",
            ),
            (
                ChannelConfig::Anthropic(KnownApiRootConfig::for_channel(
                    cyder_domain::channel::ChannelType::Anthropic,
                )),
                id(C::Anthropic, I::Messages),
                "https://api.anthropic.com/v1/messages",
            ),
            (
                ChannelConfig::Gemini(KnownApiRootConfig::for_channel(
                    cyder_domain::channel::ChannelType::Gemini,
                )),
                id(C::Gemini, I::GenerateContent),
                "https://generativelanguage.googleapis.com/v1beta/models/model-1:generateContent",
            ),
            (
                ChannelConfig::VertexAi(VertexChannelConfig {
                    generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                        cyder_domain::channel::ChannelType::VertexAi,
                    ),
                    project: "project-1".to_string(),
                    location: "global".to_string(),
                    use_proxy: false,
                }),
                id(C::VertexAi, I::GenerateContent),
                "https://aiplatform.googleapis.com/v1/projects/project-1/locations/global/publishers/google/models/model-1:generateContent",
            ),
        ] {
            assert_eq!(
                resolve_channel_request_target(
                    &config,
                    identity,
                    "model-1",
                    ChannelRequestMode::NonStream,
                )
                .unwrap()
                .url()
                .as_str(),
                expected,
            );
        }
    }

    #[test]
    fn new_channels_preserve_prefixes_append_exact_paths_and_use_bearer() {
        use ChannelApiId as I;
        use ChannelType as C;

        let cases = [
            (
                C::Cliproxyapi,
                I::ChatCompletions,
                ChannelRequestMode::NonStream,
                "https://gateway.example/cli/v1/chat/completions",
            ),
            (
                C::Cliproxyapi,
                I::Responses,
                ChannelRequestMode::NonStream,
                "https://gateway.example/cli/v1/responses",
            ),
            (
                C::Cliproxyapi,
                I::Messages,
                ChannelRequestMode::NonStream,
                "https://gateway.example/cli/v1/messages",
            ),
            (
                C::Cliproxyapi,
                I::GenerateContent,
                ChannelRequestMode::NonStream,
                "https://gateway.example/cli/v1beta/models/model-1:generateContent",
            ),
            (
                C::Cliproxyapi,
                I::GenerateContent,
                ChannelRequestMode::Stream,
                "https://gateway.example/cli/v1beta/models/model-1:streamGenerateContent?alt=sse",
            ),
            (
                C::Cliproxyapi,
                I::ImagesGenerations,
                ChannelRequestMode::NonStream,
                "https://gateway.example/cli/v1/images/generations",
            ),
            (
                C::Cliproxyapi,
                I::ImagesEdits,
                ChannelRequestMode::NonStream,
                "https://gateway.example/cli/v1/images/edits",
            ),
            (
                C::Siliconflow,
                I::ChatCompletions,
                ChannelRequestMode::NonStream,
                "https://gateway.example/root/chat/completions",
            ),
            (
                C::Siliconflow,
                I::Messages,
                ChannelRequestMode::NonStream,
                "https://gateway.example/root/messages",
            ),
            (
                C::Siliconflow,
                I::ImagesGenerations,
                ChannelRequestMode::NonStream,
                "https://gateway.example/root/images/generations",
            ),
            (
                C::Siliconflow,
                I::Embeddings,
                ChannelRequestMode::NonStream,
                "https://gateway.example/root/embeddings",
            ),
            (
                C::Siliconflow,
                I::Rerank,
                ChannelRequestMode::NonStream,
                "https://gateway.example/root/rerank",
            ),
        ];
        let credential = ProviderCredential::for_test(7, "private-provider-secret");
        for (channel, api, mode, expected) in cases {
            let target =
                resolve_channel_request_target(&config(channel), id(channel, api), "model-1", mode)
                    .unwrap();
            assert_eq!(target.url().as_str(), expected);
            assert_eq!(target.auth(), ChannelApiAuth::BearerApiKey);
            let mut headers = HeaderMap::new();
            headers.insert("x-api-key", HeaderValue::from_static("downstream-secret"));
            headers.insert(
                "x-goog-api-key",
                HeaderValue::from_static("downstream-secret"),
            );
            apply_channel_request_authentication(&mut headers, &target, &credential).unwrap();
            assert_eq!(
                headers.get("authorization").unwrap(),
                "Bearer private-provider-secret"
            );
            assert!(!headers.contains_key("x-api-key"));
            assert!(!headers.contains_key("x-goog-api-key"));
            assert!(!headers.contains_key(ANTHROPIC_VERSION_HEADER));
        }
    }

    #[test]
    fn twelve_targets_preserve_roots_proxy_and_single_bearer() {
        use ChannelApiId as I;
        use ChannelType as C;
        let cases = [
            (
                C::Xai,
                I::Responses,
                "https://gateway.example/root/responses",
            ),
            (
                C::Xai,
                I::ChatCompletions,
                "https://gateway.example/root/chat/completions",
            ),
            (
                C::Xai,
                I::ImagesGenerations,
                "https://gateway.example/root/images/generations",
            ),
            (
                C::Xai,
                I::ImagesEdits,
                "https://gateway.example/root/images/edits",
            ),
            (
                C::NewApi,
                I::Responses,
                "https://gateway.example/new-api/v1/responses",
            ),
            (
                C::NewApi,
                I::ChatCompletions,
                "https://gateway.example/new-api/v1/chat/completions",
            ),
            (
                C::NewApi,
                I::Messages,
                "https://gateway.example/new-api/v1/messages",
            ),
            (
                C::NewApi,
                I::GenerateContent,
                "https://gateway.example/new-api/v1beta/models/model-1:generateContent",
            ),
            (
                C::NewApi,
                I::ImagesGenerations,
                "https://gateway.example/new-api/v1/images/generations",
            ),
            (
                C::NewApi,
                I::ImagesEdits,
                "https://gateway.example/new-api/v1/images/edits",
            ),
            (
                C::NewApi,
                I::Embeddings,
                "https://gateway.example/new-api/v1/embeddings",
            ),
            (
                C::NewApi,
                I::Rerank,
                "https://gateway.example/new-api/v1/rerank",
            ),
        ];
        assert_eq!(cases.len(), 12);
        let credential = ProviderCredential::for_test(7, "private-provider-secret");
        for (channel, api, expected) in cases {
            let target = resolve_channel_request_target(
                &config(channel),
                id(channel, api),
                "model-1",
                ChannelRequestMode::NonStream,
            )
            .unwrap();
            assert_eq!(target.url().as_str(), expected);
            assert_eq!(target.method(), Method::POST);
            assert!(target.use_proxy());
            assert_eq!(target.auth(), ChannelApiAuth::BearerApiKey);
            let mut headers = HeaderMap::new();
            headers.insert("authorization", HeaderValue::from_static("Bearer stale"));
            headers.insert("x-api-key", HeaderValue::from_static("stale"));
            headers.insert("x-goog-api-key", HeaderValue::from_static("stale"));
            headers.insert(ANTHROPIC_VERSION_HEADER, HeaderValue::from_static("stale"));
            apply_channel_request_authentication(&mut headers, &target, &credential).unwrap();
            assert_eq!(
                headers.get("authorization").unwrap(),
                "Bearer private-provider-secret"
            );
            assert_eq!(headers.len(), 1, "channel={channel:?} api={api:?}");
        }
    }

    #[test]
    fn stream_gemini_escaping_and_invalid_roots() {
        use ChannelApiId as I;
        use ChannelType as C;
        let default_xai = ChannelConfig::Xai(KnownApiRootConfig::for_channel(C::Xai));
        assert_eq!(
            resolve_channel_request_target(
                &default_xai,
                id(C::Xai, I::Responses),
                "grok",
                ChannelRequestMode::Stream
            )
            .unwrap()
            .url()
            .as_str(),
            "https://api.x.ai/v1/responses"
        );
        let new_api = config(C::NewApi);
        let gemini = resolve_channel_request_target(
            &new_api,
            id(C::NewApi, I::GenerateContent),
            "model 1",
            ChannelRequestMode::Stream,
        )
        .unwrap();
        assert_eq!(
            gemini.url().as_str(),
            "https://gateway.example/new-api/v1beta/models/model%201:streamGenerateContent?alt=sse"
        );
        for (channel, api) in [
            (C::Xai, I::Responses),
            (C::Xai, I::ChatCompletions),
            (C::NewApi, I::Responses),
            (C::NewApi, I::ChatCompletions),
            (C::NewApi, I::Messages),
        ] {
            let target = resolve_channel_request_target(
                &config(channel),
                id(channel, api),
                "model-1",
                ChannelRequestMode::Stream,
            )
            .unwrap();
            assert!(!target.url().query_pairs().any(|(key, _)| key == "alt"));
        }
        for api in [I::Embeddings, I::Rerank] {
            assert_eq!(
                resolve_channel_request_target(
                    &new_api,
                    id(C::NewApi, api),
                    "model-1",
                    ChannelRequestMode::Stream
                ),
                Err(ChannelAdapterError::StreamingUnsupported)
            );
        }
        for model in ["models/a", "a%2fb", " a"] {
            assert!(
                resolve_channel_request_target(
                    &new_api,
                    id(C::NewApi, I::GenerateContent),
                    model,
                    ChannelRequestMode::NonStream
                )
                .is_err()
            );
        }
        let invalid = ChannelConfig::NewApi(DeploymentRootConfig {
            generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(C::NewApi),
            base_url: "https://gateway.example/new-api/v1?unsafe=1".into(),
            use_proxy: false,
        });
        assert!(matches!(
            resolve_channel_request_target(
                &invalid,
                id(C::NewApi, I::Responses),
                "model-1",
                ChannelRequestMode::NonStream
            ),
            Err(ChannelAdapterError::InvalidChannelConfig(_))
        ));
    }

    #[test]
    fn all_ten_generation_apis_have_explicit_stream_targets() {
        use ChannelApiId as I;
        use ChannelType as C;
        let cases = [
            (
                C::Openai,
                I::Responses,
                "https://gateway.example/root/responses",
            ),
            (
                C::Openai,
                I::ChatCompletions,
                "https://gateway.example/root/chat/completions",
            ),
            (
                C::Anthropic,
                I::Messages,
                "https://gateway.example/root/messages",
            ),
            (
                C::Gemini,
                I::GenerateContent,
                "https://gateway.example/root/models/model-1:streamGenerateContent?alt=sse",
            ),
            (
                C::Gemini,
                I::OpenaiChat,
                "https://gateway.example/root/openai/chat/completions",
            ),
            (
                C::VertexAi,
                I::GenerateContent,
                "https://us-central1-aiplatform.googleapis.com/v1/projects/project-1/locations/us-central1/publishers/google/models/model-1:streamGenerateContent?alt=sse",
            ),
            (
                C::OpenaiCompatible,
                I::ChatCompletions,
                "https://compatible.example/api/v9/chat/completions",
            ),
            (
                C::ResponsesCompatible,
                I::Responses,
                "https://compatible.example/api/v9/responses",
            ),
            (
                C::AnthropicCompatible,
                I::Messages,
                "https://compatible.example/api/v9/messages",
            ),
            (
                C::GeminiCompatible,
                I::GenerateContent,
                "https://compatible.example/api/v9/models/model-1:streamGenerateContent?alt=sse",
            ),
        ];
        assert_eq!(cases.len(), 10);
        for (channel, api, expected) in cases {
            let target = resolve_channel_request_target(
                &config(channel),
                id(channel, api),
                "model-1",
                ChannelRequestMode::Stream,
            )
            .unwrap();
            assert_eq!(
                target.url().as_str(),
                expected,
                "channel={channel:?} api={api:?}"
            );
            assert_eq!(target.method(), Method::POST);
            assert_eq!(target.mode(), ChannelRequestMode::Stream);
        }
    }

    #[test]
    fn utility_apis_reject_stream_and_gemini_models_are_safe_terminal_segments() {
        use ChannelApiId as I;
        use ChannelType as C;
        for (channel, api) in [
            (C::Openai, I::Embeddings),
            (C::Gemini, I::CountTokens),
            (C::Gemini, I::OpenaiEmbeddings),
            (C::VertexAi, I::CountTokens),
            (C::OpenaiCompatible, I::Embeddings),
            (C::OpenaiCompatible, I::Rerank),
            (C::GeminiCompatible, I::CountTokens),
        ] {
            assert_eq!(
                resolve_channel_request_target(
                    &config(channel),
                    id(channel, api),
                    "model-1",
                    ChannelRequestMode::Stream
                ),
                Err(ChannelAdapterError::StreamingUnsupported),
            );
        }
        for model in [
            "",
            " model",
            "models/model",
            "model/private",
            "model%2fprivate",
        ] {
            assert!(
                resolve_channel_request_target(
                    &config(C::Gemini),
                    id(C::Gemini, I::GenerateContent),
                    model,
                    ChannelRequestMode::NonStream,
                )
                .is_err(),
                "model={model:?}"
            );
        }
    }

    #[test]
    fn config_identity_mismatch_and_unknown_api_fail_before_target_construction() {
        use ChannelApiId as I;
        use ChannelType as C;
        assert_eq!(
            resolve_channel_request_target(
                &config(C::Openai),
                id(C::Anthropic, I::Messages),
                "model",
                ChannelRequestMode::NonStream
            ),
            Err(ChannelAdapterError::ConfigChannelMismatch),
        );
        assert!(matches!(
            resolve_channel_request_target(
                &config(C::Anthropic),
                id(C::Anthropic, I::Responses),
                "model",
                ChannelRequestMode::NonStream
            ),
            Err(ChannelAdapterError::InvalidApi(
                ChannelContractError::UnknownApi
            )),
        ));
    }

    #[test]
    fn every_api_installs_exactly_one_auth_form_and_only_anthropic_version() {
        let credential = ProviderCredential::for_test(7, "private-provider-secret");
        for channel in cyder_domain::channel::ChannelType::ALL {
            for api in channel.definition().apis {
                let target = resolve_channel_request_target(
                    &config(channel),
                    id(channel, api.id),
                    "model-1",
                    ChannelRequestMode::NonStream,
                )
                .unwrap();
                let mut headers = HeaderMap::new();
                headers.insert("authorization", HeaderValue::from_static("Bearer stale"));
                headers.insert("x-api-key", HeaderValue::from_static("stale"));
                headers.insert("x-goog-api-key", HeaderValue::from_static("stale"));
                headers.insert(ANTHROPIC_VERSION_HEADER, HeaderValue::from_static("stale"));
                apply_channel_request_authentication(&mut headers, &target, &credential).unwrap();
                let values = ["authorization", "x-api-key", "x-goog-api-key"]
                    .into_iter()
                    .filter_map(|name| headers.get(name))
                    .collect::<Vec<_>>();
                assert_eq!(values.len(), 1, "channel={channel:?} api={:?}", api.id);
                assert_eq!(
                    values[0],
                    if api.auth == ChannelApiAuth::BearerApiKey
                        || api.auth == ChannelApiAuth::VertexOauthBearer
                    {
                        "Bearer private-provider-secret"
                    } else {
                        "private-provider-secret"
                    }
                );
                assert_eq!(
                    headers
                        .get(ANTHROPIC_VERSION_HEADER)
                        .and_then(|value| value.to_str().ok()),
                    (api.auth == ChannelApiAuth::AnthropicApiKey
                        || (matches!(
                            channel,
                            ChannelType::OpencodeGo
                                | ChannelType::CommandCode
                                | ChannelType::OllamaCloud
                        ) && api.request_contract == ApiRequestContractId::AnthropicMessages))
                        .then_some(ANTHROPIC_VERSION),
                );
            }
        }
    }

    #[test]
    fn channel_go_command_seven_targets_keep_paths_bearer_auth_and_stream_actions() {
        use ChannelApiId as I;
        use ChannelType as C;
        let credential = ProviderCredential::for_test(7, "synthetic-go-command");
        for (channel, api, path) in [
            (
                C::OpencodeGo,
                I::ChatCompletions,
                "/root/openai/v1/chat/completions",
            ),
            (C::OpencodeGo, I::Responses, "/root/openai/v1/responses"),
            (C::OpencodeGo, I::Messages, "/root/anthropic/v1/messages"),
            (
                C::OpencodeGo,
                I::GenerateContent,
                "/root/google/v1beta/models/model-1:generateContent",
            ),
            (C::CommandCode, I::ChatCompletions, "/root/chat/completions"),
            (C::CommandCode, I::Responses, "/root/responses"),
            (C::CommandCode, I::Messages, "/root/messages"),
        ] {
            let (default_config, root) = if channel == C::OpencodeGo {
                (
                    ChannelConfig::OpencodeGo(
                        cyder_domain::channel::OpencodeGoChannelConfig::for_channel(),
                    ),
                    "https://opencode.ai/inference/go",
                )
            } else {
                (
                    ChannelConfig::CommandCode(KnownApiRootConfig::for_channel(C::CommandCode)),
                    "https://api.commandcode.ai/provider/v1",
                )
            };
            let default_target = resolve_channel_request_target(
                &default_config,
                id(channel, api),
                "model-1",
                ChannelRequestMode::NonStream,
            )
            .unwrap();
            assert_eq!(
                default_target.url().as_str(),
                format!("{root}{}", path.strip_prefix("/root").unwrap())
            );
            for mode in [ChannelRequestMode::NonStream, ChannelRequestMode::Stream] {
                let target = resolve_channel_request_target(
                    &config(channel),
                    id(channel, api),
                    "model-1",
                    mode,
                )
                .unwrap();
                let expected = if api == I::GenerateContent && mode == ChannelRequestMode::Stream {
                    path.replace(":generateContent", ":streamGenerateContent")
                } else {
                    path.into()
                };
                assert_eq!(target.url().path(), expected);
                assert_eq!(
                    target.url().query(),
                    (api == I::GenerateContent && mode == ChannelRequestMode::Stream)
                        .then_some("alt=sse")
                );
                assert_eq!(target.auth(), ChannelApiAuth::BearerApiKey);
                let mut headers = HeaderMap::new();
                apply_channel_request_authentication(&mut headers, &target, &credential).unwrap();
                assert_eq!(headers["authorization"], "Bearer synthetic-go-command");
                assert!(!headers.contains_key("x-api-key"));
                assert!(!headers.contains_key("x-goog-api-key"));
                assert_eq!(
                    headers.get(ANTHROPIC_VERSION_HEADER).is_some(),
                    api == I::Messages
                );
            }
        }
    }

    #[test]
    fn ollama_cloud_targets_keep_the_exact_default_and_override_prefixes() {
        use ChannelApiId as Api;
        let channel = ChannelType::OllamaCloud;
        let default = ChannelConfig::OllamaCloud(KnownApiRootConfig::for_channel(channel));
        let override_config = ChannelConfig::OllamaCloud(KnownApiRootConfig {
            base_url_override: Some("https://gateway.example/nested/ollama/v1/".into()),
            use_proxy: true,
            ..KnownApiRootConfig::for_channel(channel)
        });
        for (config, root, use_proxy) in [
            (default, "https://ollama.com/v1", false),
            (
                override_config,
                "https://gateway.example/nested/ollama/v1",
                true,
            ),
        ] {
            for (api, path) in [
                (Api::ChatCompletions, "chat/completions"),
                (Api::Responses, "responses"),
                (Api::Messages, "messages"),
            ] {
                for mode in [ChannelRequestMode::NonStream, ChannelRequestMode::Stream] {
                    let target = resolve_channel_request_target(
                        &config,
                        id(channel, api),
                        "deepseek-v4-pro:0813",
                        mode,
                    )
                    .unwrap();
                    assert_eq!(target.method(), Method::POST);
                    assert_eq!(target.url().as_str(), format!("{root}/{path}"));
                    assert_eq!(target.use_proxy(), use_proxy);
                    assert_eq!(target.auth(), ChannelApiAuth::BearerApiKey);
                }
            }
        }
    }

    #[test]
    fn targets_auth_and_stream_actions_are_exact_and_secret_free() {
        use ChannelApiId as I;
        use ChannelType as C;
        let credential = ProviderCredential::for_test(9, "provider-secret");

        for (channel, api, mode, expected) in [
            (
                C::Openrouter,
                I::ChatCompletions,
                ChannelRequestMode::NonStream,
                "https://gateway.example/openrouter/chat/completions",
            ),
            (
                C::Openrouter,
                I::Responses,
                ChannelRequestMode::NonStream,
                "https://gateway.example/openrouter/responses",
            ),
            (
                C::Openrouter,
                I::Messages,
                ChannelRequestMode::NonStream,
                "https://gateway.example/openrouter/messages",
            ),
            (
                C::Openrouter,
                I::ImagesGenerations,
                ChannelRequestMode::NonStream,
                "https://gateway.example/openrouter/images",
            ),
            (
                C::Openrouter,
                I::ImagesGenerations,
                ChannelRequestMode::Stream,
                "https://gateway.example/openrouter/images",
            ),
            (
                C::Openrouter,
                I::Embeddings,
                ChannelRequestMode::NonStream,
                "https://gateway.example/openrouter/embeddings",
            ),
            (
                C::Openrouter,
                I::Rerank,
                ChannelRequestMode::NonStream,
                "https://gateway.example/openrouter/rerank",
            ),
            (
                C::OpencodeZen,
                I::ChatCompletions,
                ChannelRequestMode::NonStream,
                "https://gateway.example/root/chat/completions",
            ),
            (
                C::OpencodeZen,
                I::Responses,
                ChannelRequestMode::Stream,
                "https://gateway.example/root/responses",
            ),
            (
                C::OpencodeZen,
                I::Messages,
                ChannelRequestMode::NonStream,
                "https://gateway.example/root/messages",
            ),
            (
                C::OpencodeZen,
                I::GenerateContent,
                ChannelRequestMode::NonStream,
                "https://gateway.example/root/models/model-1:generateContent",
            ),
            (
                C::OpencodeZen,
                I::GenerateContent,
                ChannelRequestMode::Stream,
                "https://gateway.example/root/models/model-1:streamGenerateContent?alt=sse",
            ),
        ] {
            let target =
                resolve_channel_request_target(&config(channel), id(channel, api), "model-1", mode)
                    .unwrap();
            assert_eq!(
                target.url().as_str(),
                expected,
                "{channel:?}/{api:?}/{mode:?}"
            );
            assert_eq!(target.method(), Method::POST);
            assert_eq!(
                target.request_contract().accepts_patch(),
                api != I::Embeddings && api != I::Rerank,
                "{channel:?}/{api:?} Patch acceptance"
            );
            assert!(
                !target.url().as_str().contains("provider-secret")
                    && !target.url().as_str().contains("sk-")
                    && target.url().username().is_empty()
                    && target.url().password().is_none(),
                "no credential may be placed in the target URL"
            );
        }

        // OpenRouter authenticates every entry, including Messages, with the
        // platform Bearer key. Zen splits its carriers per entry.
        for (channel, api, expected_header) in [
            (C::OpencodeZen, I::ChatCompletions, "authorization"),
            (C::OpencodeZen, I::Responses, "authorization"),
            (C::OpencodeZen, I::Messages, "x-api-key"),
            (C::OpencodeZen, I::GenerateContent, "x-goog-api-key"),
        ] {
            let target = resolve_channel_request_target(
                &config(channel),
                id(channel, api),
                "model-1",
                ChannelRequestMode::NonStream,
            )
            .unwrap();
            let mut headers = HeaderMap::new();
            headers.insert("authorization", HeaderValue::from_static("Bearer stale"));
            headers.insert("x-api-key", HeaderValue::from_static("stale"));
            headers.insert("x-goog-api-key", HeaderValue::from_static("stale"));
            apply_channel_request_authentication(&mut headers, &target, &credential).unwrap();
            let present = ["authorization", "x-api-key", "x-goog-api-key"]
                .into_iter()
                .filter(|name| headers.contains_key(*name))
                .collect::<Vec<_>>();
            assert_eq!(present, [expected_header], "{channel:?}/{api:?}");
            assert_eq!(
                headers[expected_header],
                if api == I::Messages {
                    "provider-secret"
                } else if api == I::GenerateContent {
                    "provider-secret"
                } else {
                    "Bearer provider-secret"
                }
            );
            assert_eq!(
                headers.contains_key(ANTHROPIC_VERSION_HEADER),
                api == I::Messages,
                "{channel:?}/{api:?}"
            );
        }
        for api in [
            I::ChatCompletions,
            I::Responses,
            I::Messages,
            I::ImagesGenerations,
            I::Embeddings,
            I::Rerank,
        ] {
            let target = resolve_channel_request_target(
                &config(C::Openrouter),
                id(C::Openrouter, api),
                "model-1",
                ChannelRequestMode::NonStream,
            )
            .unwrap();
            assert_eq!(target.auth(), ChannelApiAuth::BearerApiKey, "{api:?}");
            let mut headers = HeaderMap::new();
            headers.insert("x-api-key", HeaderValue::from_static("stale"));
            headers.insert("x-goog-api-key", HeaderValue::from_static("stale"));
            apply_channel_request_authentication(&mut headers, &target, &credential).unwrap();
            assert_eq!(
                headers.get("authorization").unwrap(),
                "Bearer provider-secret"
            );
            assert!(!headers.contains_key("x-api-key"));
            assert!(!headers.contains_key("x-goog-api-key"));
            assert!(!headers.contains_key(ANTHROPIC_VERSION_HEADER));
        }

        // Utility entries never stream.
        for (channel, api) in [(C::Openrouter, I::Embeddings), (C::Openrouter, I::Rerank)] {
            assert_eq!(
                resolve_channel_request_target(
                    &config(channel),
                    id(channel, api),
                    "model-1",
                    ChannelRequestMode::Stream
                ),
                Err(ChannelAdapterError::StreamingUnsupported),
            );
        }
    }

    #[test]
    fn default_roots_do_not_duplicate_a_version_segment_or_keep_a_trailing_slash() {
        use ChannelApiId as I;
        use ChannelType as C;
        for (channel, api, expected) in [
            (
                C::Openrouter,
                I::ChatCompletions,
                "https://openrouter.ai/api/v1/chat/completions",
            ),
            (
                C::Openrouter,
                I::ImagesGenerations,
                "https://openrouter.ai/api/v1/images",
            ),
            (
                C::Openrouter,
                I::Rerank,
                "https://openrouter.ai/api/v1/rerank",
            ),
            (
                C::OpencodeZen,
                I::ChatCompletions,
                "https://opencode.ai/zen/v1/chat/completions",
            ),
            (
                C::OpencodeZen,
                I::Messages,
                "https://opencode.ai/zen/v1/messages",
            ),
            (
                C::OpencodeZen,
                I::GenerateContent,
                "https://opencode.ai/zen/v1/models/model-1:generateContent",
            ),
        ] {
            let default_config = if channel == C::Openrouter {
                ChannelConfig::Openrouter(OpenrouterChannelConfig::for_channel())
            } else {
                ChannelConfig::OpencodeZen(KnownApiRootConfig::for_channel(C::OpencodeZen))
            };
            let target = resolve_channel_request_target(
                &default_config,
                id(channel, api),
                "model-1",
                ChannelRequestMode::NonStream,
            )
            .unwrap();
            assert_eq!(target.url().as_str(), expected);
            assert_eq!(
                target.url().as_str().matches("/v1/").count(),
                1,
                "the platform root keeps exactly one /v1 and the path adds none"
            );
        }
        // A trailing slash and an already versioned override both stay single.
        for root in [
            "https://mock.example/service/nested/",
            "https://mock.example/service/nested",
        ] {
            let mut openrouter = OpenrouterChannelConfig::for_channel();
            openrouter.base_url_override = Some(root.to_string());
            let target = resolve_channel_request_target(
                &ChannelConfig::Openrouter(openrouter),
                id(C::Openrouter, I::ChatCompletions),
                "model-1",
                ChannelRequestMode::NonStream,
            )
            .unwrap();
            assert_eq!(
                target.url().as_str(),
                format!("{}/chat/completions", root.trim_end_matches('/'))
            );
        }
    }

    #[test]
    fn deepseek_targets_preserve_service_prefix_and_select_per_api_auth() {
        let credential = ProviderCredential::for_test(7, "synthetic-deepseek-key");
        for (api, path, auth) in [
            (
                ChannelApiId::ChatCompletions,
                "chat/completions",
                ChannelApiAuth::BearerApiKey,
            ),
            (
                ChannelApiId::Responses,
                "responses",
                ChannelApiAuth::BearerApiKey,
            ),
            (
                ChannelApiId::Messages,
                "anthropic/v1/messages",
                ChannelApiAuth::AnthropicApiKey,
            ),
        ] {
            for root in [
                None,
                Some("https://mock.example/service/nested/"),
                Some("https://mock.example/service/nested"),
            ] {
                let mut config = KnownApiRootConfig::for_channel(ChannelType::Deepseek);
                config.base_url_override = root.map(str::to_owned);
                config.use_proxy = true;
                for mode in [ChannelRequestMode::NonStream, ChannelRequestMode::Stream] {
                    let target = resolve_channel_request_target(
                        &ChannelConfig::Deepseek(config.clone()),
                        id(ChannelType::Deepseek, api),
                        "manual-model-without-brand-rewrite",
                        mode,
                    )
                    .unwrap();
                    assert_eq!(
                        target.url().as_str(),
                        format!(
                            "{}/{path}",
                            root.unwrap_or("https://api.deepseek.com")
                                .trim_end_matches('/')
                        )
                    );
                    assert_eq!(target.identity(), id(ChannelType::Deepseek, api));
                    assert_eq!(target.mode(), mode);
                    assert_eq!(target.auth(), auth);
                    assert!(target.use_proxy());
                    let mut headers = HeaderMap::new();
                    headers.insert("authorization", HeaderValue::from_static("Bearer stale"));
                    headers.insert("x-api-key", HeaderValue::from_static("stale"));
                    headers.insert("x-goog-api-key", HeaderValue::from_static("stale"));
                    apply_channel_request_authentication(&mut headers, &target, &credential)
                        .unwrap();
                    if auth == ChannelApiAuth::BearerApiKey {
                        assert_eq!(headers["authorization"], "Bearer synthetic-deepseek-key");
                        assert!(!headers.contains_key("x-api-key"));
                    } else {
                        assert_eq!(headers["x-api-key"], "synthetic-deepseek-key");
                        assert!(!headers.contains_key("authorization"));
                    }
                    assert!(!headers.contains_key("x-goog-api-key"));
                }
            }
        }
    }
    #[test]
    fn clinepass_targets_use_exact_known_api_root_bearer_and_no_optional_client_headers() {
        let credential = ProviderCredential::for_test(7, "synthetic-clinepass-key");
        for root in [
            None,
            Some("https://mock.example/service/nested/"),
            Some("https://mock.example/service/nested"),
        ] {
            let mut config = KnownApiRootConfig::for_channel(ChannelType::Clinepass);
            config.base_url_override = root.map(str::to_owned);
            config.use_proxy = true;
            for mode in [ChannelRequestMode::NonStream, ChannelRequestMode::Stream] {
                let target = resolve_channel_request_target(
                    &ChannelConfig::Clinepass(config.clone()),
                    id(ChannelType::Clinepass, ChannelApiId::ChatCompletions),
                    "cline-pass/future-model",
                    mode,
                )
                .unwrap();
                assert_eq!(
                    target.url().as_str(),
                    format!(
                        "{}/chat/completions",
                        root.unwrap_or("https://api.cline.bot/api/v1")
                            .trim_end_matches('/')
                    )
                );
                assert_eq!(
                    target.identity(),
                    id(ChannelType::Clinepass, ChannelApiId::ChatCompletions)
                );
                assert_eq!(target.mode(), mode);
                assert!(target.use_proxy());
                let mut headers = HeaderMap::new();
                headers.insert("x-api-key", HeaderValue::from_static("stale"));
                headers.insert("x-goog-api-key", HeaderValue::from_static("stale"));
                apply_channel_request_authentication(&mut headers, &target, &credential).unwrap();
                assert_eq!(headers["authorization"], "Bearer synthetic-clinepass-key");
                for name in ["x-api-key", "x-goog-api-key", "http-referer", "x-title"] {
                    assert!(!headers.contains_key(name));
                }
            }
        }
    }
}
