use std::sync::Arc;

use axum::{body::Body, http::HeaderMap, response::Response};
use serde_json::Value;

use super::{
    ExecutionStage, ProxyError, ProxyErrorCode, ResponseVisibility,
    cancellation::ProxyCancellationContext,
    request::ParsedProxyRequest,
    request_context::ProxyRequestContext,
    runtime::{
        facade::{UtilityOrchestrationInput, execute_utility},
        route_resolver::ExecutionPlan,
    },
};
use {
    crate::service::{app_state::AppState, cache::types::CacheApiKey},
    cyder_domain::{
        channel::{ChannelApiId, ChannelApiIdentity, ChannelType},
        enums::{DownstreamProtocol, RequestOperation},
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::proxy) enum UtilityResponseKind {
    Embeddings,
    Rerank,
    GeminiCountTokens,
}

#[derive(Clone, Debug)]
pub(crate) struct UtilityOperation {
    pub name: String,
    pub request_operation: RequestOperation,
    pub downstream_protocol: DownstreamProtocol,
    pub downstream_path: String,
}

impl UtilityOperation {
    pub(in crate::proxy) fn response_kind(&self) -> UtilityResponseKind {
        match self.request_operation {
            RequestOperation::Embedding => UtilityResponseKind::Embeddings,
            RequestOperation::Rerank => UtilityResponseKind::Rerank,
            RequestOperation::CountTokens => UtilityResponseKind::GeminiCountTokens,
            RequestOperation::Conversation
            | RequestOperation::ImageGeneration
            | RequestOperation::ImageEdit => {
                unreachable!("registered utility operation must use a utility request operation")
            }
        }
    }
}

pub(super) struct UtilityExecutionInput {
    pub cancellation: ProxyCancellationContext,
    pub api_key: Arc<CacheApiKey>,
    pub operation: UtilityOperation,
    pub execution_plan: ExecutionPlan,
    pub original_headers: HeaderMap,
    pub request_context: Arc<ProxyRequestContext>,
    pub parsed_request: ParsedProxyRequest,
}

const MAX_COUNT_TOKENS_MODALITY_DETAILS: usize = 32;

fn invalid_count_tokens_request(path: &'static str, reason: &'static str) -> ProxyError {
    let message = format!("Invalid countTokens request at {path}: {reason}.");
    ProxyError::gateway(
        ProxyErrorCode::InvalidRequestError,
        ExecutionStage::Parse,
        ResponseVisibility::NotVisible,
        Some(message.clone()),
        message,
    )
}

fn validate_gemini_contents(value: &Value, path: &'static str) -> Result<(), ProxyError> {
    let contents = value
        .as_array()
        .ok_or_else(|| invalid_count_tokens_request(path, "contents must be a non-empty array"))?;
    if contents.is_empty() {
        return Err(invalid_count_tokens_request(
            path,
            "contents must be a non-empty array",
        ));
    }
    for content in contents {
        let parts = content
            .as_object()
            .and_then(|content| content.get("parts"))
            .and_then(Value::as_array)
            .filter(|parts| !parts.is_empty())
            .ok_or_else(|| {
                invalid_count_tokens_request("/contents/*/parts", "parts must be a non-empty array")
            })?;
        if parts
            .iter()
            .any(|part| !part.as_object().is_some_and(|part| !part.is_empty()))
        {
            return Err(invalid_count_tokens_request(
                "/contents/*/parts/*",
                "each part must be a non-empty object",
            ));
        }
    }
    Ok(())
}

pub(super) fn validate_gemini_count_tokens_request(data: &Value) -> Result<(), ProxyError> {
    let object = data.as_object().ok_or_else(|| {
        invalid_count_tokens_request("/", "the request body must be a JSON object")
    })?;
    if object.contains_key("model") {
        return Err(invalid_count_tokens_request(
            "/model",
            "the model is owned by the request path",
        ));
    }
    match (object.get("contents"), object.get("generateContentRequest")) {
        (Some(contents), None) => validate_gemini_contents(contents, "/contents"),
        (None, Some(request)) => {
            let request = request
                .as_object()
                .filter(|request| !request.is_empty())
                .ok_or_else(|| {
                    invalid_count_tokens_request(
                        "/generateContentRequest",
                        "generateContentRequest must be a non-empty object",
                    )
                })?;
            if request.contains_key("model") {
                return Err(invalid_count_tokens_request(
                    "/generateContentRequest/model",
                    "the model is owned by the request path",
                ));
            }
            let contents = request.get("contents").ok_or_else(|| {
                invalid_count_tokens_request(
                    "/generateContentRequest/contents",
                    "contents is required",
                )
            })?;
            validate_gemini_contents(contents, "/generateContentRequest/contents")
        }
        (Some(_), Some(_)) => Err(invalid_count_tokens_request(
            "/",
            "provide exactly one of contents or generateContentRequest",
        )),
        (None, None) => Err(invalid_count_tokens_request(
            "/",
            "provide exactly one of contents or generateContentRequest",
        )),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::proxy) enum GeminiTokenModality {
    Unspecified,
    Text,
    Image,
    Video,
    Audio,
    Document,
    Unknown,
}

impl GeminiTokenModality {
    pub(in crate::proxy) const fn as_key(self) -> &'static str {
        match self {
            Self::Unspecified => "unspecified",
            Self::Text => "text",
            Self::Image => "image",
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Document => "document",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::proxy) struct GeminiModalityTokenObservation {
    pub modality: GeminiTokenModality,
    pub token_count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::proxy) struct GeminiCountTokensObservation {
    pub total_tokens: u64,
    pub cached_content_token_count: Option<u64>,
    pub prompt_token_details: Vec<GeminiModalityTokenObservation>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::proxy) enum GeminiCountTokensObservationError {
    InvalidEnvelope,
    InvalidTotalTokens,
    InvalidCachedContentTokenCount,
    InvalidPromptTokenDetails,
    TooManyPromptTokenDetails,
    InvalidPromptTokenDetail,
}

impl GeminiCountTokensObservationError {
    pub(in crate::proxy) const fn as_key(self) -> &'static str {
        match self {
            Self::InvalidEnvelope => "invalid_envelope",
            Self::InvalidTotalTokens => "invalid_total_tokens",
            Self::InvalidCachedContentTokenCount => "invalid_cached_content_token_count",
            Self::InvalidPromptTokenDetails => "invalid_prompt_token_details",
            Self::TooManyPromptTokenDetails => "too_many_prompt_token_details",
            Self::InvalidPromptTokenDetail => "invalid_prompt_token_detail",
        }
    }
}

fn observe_gemini_modality(value: &str) -> GeminiTokenModality {
    match value {
        "MODALITY_UNSPECIFIED" => GeminiTokenModality::Unspecified,
        "TEXT" => GeminiTokenModality::Text,
        "IMAGE" => GeminiTokenModality::Image,
        "VIDEO" => GeminiTokenModality::Video,
        "AUDIO" => GeminiTokenModality::Audio,
        "DOCUMENT" => GeminiTokenModality::Document,
        _ => GeminiTokenModality::Unknown,
    }
}

pub(in crate::proxy) fn observe_gemini_count_tokens_response(
    data: &Value,
) -> Result<GeminiCountTokensObservation, GeminiCountTokensObservationError> {
    let object = data
        .as_object()
        .ok_or(GeminiCountTokensObservationError::InvalidEnvelope)?;
    let total_tokens = object
        .get("totalTokens")
        .and_then(Value::as_u64)
        .ok_or(GeminiCountTokensObservationError::InvalidTotalTokens)?;
    let cached_content_token_count = object
        .get("cachedContentTokenCount")
        .map(|value| {
            value
                .as_u64()
                .ok_or(GeminiCountTokensObservationError::InvalidCachedContentTokenCount)
        })
        .transpose()?;
    let prompt_token_details = object
        .get("promptTokensDetails")
        .map(|value| {
            let details = value
                .as_array()
                .ok_or(GeminiCountTokensObservationError::InvalidPromptTokenDetails)?;
            if details.len() > MAX_COUNT_TOKENS_MODALITY_DETAILS {
                return Err(GeminiCountTokensObservationError::TooManyPromptTokenDetails);
            }
            details
                .iter()
                .map(|detail| {
                    let detail = detail
                        .as_object()
                        .ok_or(GeminiCountTokensObservationError::InvalidPromptTokenDetail)?;
                    let modality = detail
                        .get("modality")
                        .and_then(Value::as_str)
                        .filter(|modality| !modality.is_empty())
                        .ok_or(GeminiCountTokensObservationError::InvalidPromptTokenDetail)?;
                    let token_count = detail
                        .get("tokenCount")
                        .and_then(Value::as_u64)
                        .ok_or(GeminiCountTokensObservationError::InvalidPromptTokenDetail)?;
                    Ok(GeminiModalityTokenObservation {
                        modality: observe_gemini_modality(modality),
                        token_count,
                    })
                })
                .collect()
        })
        .transpose()?
        .unwrap_or_default();

    Ok(GeminiCountTokensObservation {
        total_tokens,
        cached_content_token_count,
        prompt_token_details,
    })
}

const MAX_EMBEDDING_INPUT_ARRAY_LENGTH: usize = 2_048;
const MAX_SILICONFLOW_TEXT_INPUT_ARRAY_LENGTH: usize = 32;
const MAX_SILICONFLOW_RERANK_DOCUMENTS: usize = 2_048;

fn invalid_embedding_request(path: &'static str, reason: &'static str) -> ProxyError {
    let message = format!("Invalid embeddings request at {path}: {reason}.");
    ProxyError::gateway(
        ProxyErrorCode::InvalidRequestError,
        ExecutionStage::Parse,
        ResponseVisibility::NotVisible,
        Some(message.clone()),
        message,
    )
}

fn validate_non_empty_embedding_text(value: &Value) -> bool {
    value.as_str().is_some_and(|text| !text.trim().is_empty())
}

fn validate_embedding_token(value: &Value) -> bool {
    value.as_u64().is_some()
}

fn validate_embedding_token_array(values: &[Value]) -> bool {
    !values.is_empty()
        && values.len() <= MAX_EMBEDDING_INPUT_ARRAY_LENGTH
        && values.iter().all(validate_embedding_token)
}

fn validate_openai_embedding_input(input: &Value) -> bool {
    match input {
        Value::String(_) => validate_non_empty_embedding_text(input),
        Value::Array(values)
            if !values.is_empty() && values.len() <= MAX_EMBEDDING_INPUT_ARRAY_LENGTH =>
        {
            if values.iter().all(Value::is_string) {
                values.iter().all(validate_non_empty_embedding_text)
            } else if values.iter().all(Value::is_number) {
                validate_embedding_token_array(values)
            } else if values.iter().all(Value::is_array) {
                values.iter().all(|value| {
                    value
                        .as_array()
                        .is_some_and(|tokens| validate_embedding_token_array(tokens))
                })
            } else {
                false
            }
        }
        _ => false,
    }
}

pub(super) fn validate_embeddings_request(
    data: &Value,
    api: ChannelApiIdentity,
) -> Result<(), ProxyError> {
    let object = data
        .as_object()
        .ok_or_else(|| invalid_embedding_request("/", "the request body must be a JSON object"))?;
    if !object
        .get("model")
        .and_then(Value::as_str)
        .is_some_and(|model| !model.trim().is_empty())
    {
        return Err(invalid_embedding_request(
            "/model",
            "model must be a non-empty string",
        ));
    }
    let input = object
        .get("input")
        .ok_or_else(|| invalid_embedding_request("/input", "input is required"))?;

    match (api.channel_type, api.api_id) {
        (ChannelType::Openai, ChannelApiId::Embeddings) => {
            if !validate_openai_embedding_input(input) {
                return Err(invalid_embedding_request(
                    "/input",
                    "input must be a non-empty string, string array, token array, or token-array array",
                ));
            }
            if let Some(encoding_format) = object.get("encoding_format")
                && !matches!(encoding_format.as_str(), Some("float" | "base64"))
            {
                return Err(invalid_embedding_request(
                    "/encoding_format",
                    "encoding_format must be 'float' or 'base64'",
                ));
            }
            if let Some(dimensions) = object.get("dimensions")
                && !dimensions.as_u64().is_some_and(|dimensions| dimensions > 0)
            {
                return Err(invalid_embedding_request(
                    "/dimensions",
                    "dimensions must be a positive integer",
                ));
            }
            if object.get("user").is_some_and(|user| !user.is_string()) {
                return Err(invalid_embedding_request("/user", "user must be a string"));
            }
        }
        (ChannelType::Openrouter, ChannelApiId::Embeddings) => {
            // The platform's declared text/token contract. Multimodal objects,
            // heterogeneous arrays, non-integer tokens and `stream` are refused
            // before dispatch instead of being forwarded or coerced.
            if !validate_openai_embedding_input(input) {
                return Err(invalid_embedding_request(
                    "/input",
                    "input must be a non-empty string, string array, token array, or token-array array",
                ));
            }
            if let Some(encoding_format) = object.get("encoding_format")
                && !matches!(encoding_format.as_str(), Some("float" | "base64"))
            {
                return Err(invalid_embedding_request(
                    "/encoding_format",
                    "encoding_format must be 'float' or 'base64'",
                ));
            }
            if let Some(dimensions) = object.get("dimensions")
                && !dimensions.as_u64().is_some_and(|dimensions| dimensions > 0)
            {
                return Err(invalid_embedding_request(
                    "/dimensions",
                    "dimensions must be a positive integer",
                ));
            }
            if object.get("input_type").is_some_and(|input_type| {
                !input_type
                    .as_str()
                    .is_some_and(|value| !value.trim().is_empty())
            }) {
                return Err(invalid_embedding_request(
                    "/input_type",
                    "input_type must be a non-empty string",
                ));
            }
            if object.get("user").is_some_and(|user| !user.is_string()) {
                return Err(invalid_embedding_request("/user", "user must be a string"));
            }
            if object.keys().any(|field| {
                !matches!(
                    field.as_str(),
                    "model" | "input" | "encoding_format" | "dimensions" | "input_type" | "user"
                )
            }) {
                return Err(invalid_embedding_request(
                    "/<unknown>",
                    "the field is not part of the OpenRouter text embeddings contract",
                ));
            }
        }
        (ChannelType::NewApi, ChannelApiId::Embeddings) => {
            let valid_input = validate_non_empty_embedding_text(input)
                || input.as_array().is_some_and(|values| {
                    !values.is_empty()
                        && values.len() <= MAX_EMBEDDING_INPUT_ARRAY_LENGTH
                        && values.iter().all(validate_non_empty_embedding_text)
                });
            if !valid_input {
                return Err(invalid_embedding_request(
                    "/input",
                    "New API text embeddings require a non-empty string or non-empty string array",
                ));
            }
            if object
                .get("encoding_format")
                .is_some_and(|value| !matches!(value.as_str(), Some("float" | "base64")))
            {
                return Err(invalid_embedding_request(
                    "/encoding_format",
                    "encoding_format must be 'float' or 'base64'",
                ));
            }
            if object
                .get("dimensions")
                .is_some_and(|value| !value.as_u64().is_some_and(|dimensions| dimensions > 0))
            {
                return Err(invalid_embedding_request(
                    "/dimensions",
                    "dimensions must be a positive integer",
                ));
            }
            if object.get("user").is_some_and(|value| !value.is_string()) {
                return Err(invalid_embedding_request("/user", "user must be a string"));
            }
            if object.keys().any(|field| {
                !matches!(
                    field.as_str(),
                    "model"
                        | "input"
                        | "encoding_format"
                        | "dimensions"
                        | "user"
                        | "seed"
                        | "temperature"
                        | "top_p"
                        | "frequency_penalty"
                        | "presence_penalty"
                )
            }) {
                return Err(invalid_embedding_request(
                    "/<unknown>",
                    "the field is not part of the New API text embeddings contract",
                ));
            }
            for field in [
                "seed",
                "temperature",
                "top_p",
                "frequency_penalty",
                "presence_penalty",
            ] {
                if object
                    .get(field)
                    .is_some_and(|value| !value.as_f64().is_some_and(f64::is_finite))
                {
                    return Err(invalid_embedding_request(
                        "/<numeric>",
                        "numeric embedding options must be finite",
                    ));
                }
            }
        }
        (ChannelType::OpenaiCompatible, ChannelApiId::Embeddings) => {
            if !validate_openai_embedding_input(input) {
                return Err(invalid_embedding_request(
                    "/input",
                    "input must be a non-empty string, string array, token array, or token-array array",
                ));
            }
        }
        (ChannelType::Siliconflow, ChannelApiId::Embeddings) => {
            let valid_input = validate_non_empty_embedding_text(input)
                || input.as_array().is_some_and(|values| {
                    !values.is_empty()
                        && values.len() <= MAX_SILICONFLOW_TEXT_INPUT_ARRAY_LENGTH
                        && values.iter().all(validate_non_empty_embedding_text)
                });
            if !valid_input {
                return Err(invalid_embedding_request(
                    "/input",
                    "SiliconFlow text embeddings require a non-empty string or one to 32 non-empty strings",
                ));
            }
            if let Some(encoding_format) = object.get("encoding_format")
                && !matches!(encoding_format.as_str(), Some("float" | "base64"))
            {
                return Err(invalid_embedding_request(
                    "/encoding_format",
                    "encoding_format must be 'float' or 'base64'",
                ));
            }
            if let Some(dimensions) = object.get("dimensions")
                && !dimensions.as_u64().is_some_and(|value| value > 0)
            {
                return Err(invalid_embedding_request(
                    "/dimensions",
                    "dimensions must be a positive integer",
                ));
            }
            if object.keys().any(|field| {
                !matches!(
                    field.as_str(),
                    "model" | "input" | "encoding_format" | "dimensions"
                )
            }) {
                return Err(invalid_embedding_request(
                    "/<unknown>",
                    "the field is not part of the SiliconFlow text embeddings contract",
                ));
            }
        }
        (ChannelType::Gemini, ChannelApiId::OpenaiEmbeddings) => {
            if !validate_non_empty_embedding_text(input) {
                return Err(invalid_embedding_request(
                    "/input",
                    "GEMINI_OPENAI only supports a non-empty string input",
                ));
            }
            if let Some(field) = object
                .keys()
                .find(|field| !matches!(field.as_str(), "model" | "input"))
            {
                let path = if field == "encoding_format" {
                    "/encoding_format"
                } else if field == "dimensions" {
                    "/dimensions"
                } else if field == "user" {
                    "/user"
                } else {
                    "/<unknown>"
                };
                return Err(invalid_embedding_request(
                    path,
                    "the field is not verified for the GEMINI_OPENAI embeddings contract",
                ));
            }
        }
        _ => {
            let message = "The selected Channel API does not support embeddings.";
            return Err(ProxyError::gateway(
                ProxyErrorCode::UnsupportedCapabilityError,
                ExecutionStage::Capability,
                ResponseVisibility::NotVisible,
                Some(message.to_string()),
                message,
            ));
        }
    }

    Ok(())
}

pub(super) fn validate_rerank_request(
    data: &Value,
    api: ChannelApiIdentity,
) -> Result<(), ProxyError> {
    let compatible =
        (api.channel_type, api.api_id) == (ChannelType::OpenaiCompatible, ChannelApiId::Rerank);
    let siliconflow =
        (api.channel_type, api.api_id) == (ChannelType::Siliconflow, ChannelApiId::Rerank);
    let openrouter =
        (api.channel_type, api.api_id) == (ChannelType::Openrouter, ChannelApiId::Rerank);
    let newapi = (api.channel_type, api.api_id) == (ChannelType::NewApi, ChannelApiId::Rerank);
    if !compatible && !siliconflow && !openrouter && !newapi {
        let message = "The selected Channel API does not support rerank.";
        return Err(ProxyError::gateway(
            ProxyErrorCode::UnsupportedCapabilityError,
            ExecutionStage::Capability,
            ResponseVisibility::NotVisible,
            Some(message.to_string()),
            message,
        ));
    }
    let object = data.as_object().ok_or_else(|| {
        let message = "Invalid rerank request at /: the request body must be a JSON object.";
        ProxyError::gateway(
            ProxyErrorCode::InvalidRequestError,
            ExecutionStage::Parse,
            ResponseVisibility::NotVisible,
            Some(message.to_string()),
            message,
        )
    })?;
    if !object
        .get("model")
        .and_then(Value::as_str)
        .is_some_and(|model| !model.trim().is_empty())
    {
        let message = "Invalid rerank request at /model: model must be a non-empty string.";
        return Err(ProxyError::gateway(
            ProxyErrorCode::InvalidRequestError,
            ExecutionStage::Parse,
            ResponseVisibility::NotVisible,
            Some(message.to_string()),
            message,
        ));
    }
    if openrouter {
        // Text-only documents: the gateway does not resolve document images or
        // remote references for rerank.
        if object.keys().any(|field| {
            !matches!(
                field.as_str(),
                "model" | "query" | "documents" | "top_n" | "return_documents"
            )
        }) {
            return Err(invalid_rerank_request(
                "/<unknown>",
                "the field is not part of the OpenRouter text rerank contract",
            ));
        }
        if !object
            .get("query")
            .is_some_and(validate_non_empty_embedding_text)
        {
            return Err(invalid_rerank_request(
                "/query",
                "query must be a non-empty string",
            ));
        }
        let documents = object
            .get("documents")
            .ok_or_else(|| invalid_rerank_request("/documents", "documents is required"))?;
        let valid_documents = documents.as_array().is_some_and(|documents| {
            !documents.is_empty()
                && documents.len() <= MAX_SILICONFLOW_RERANK_DOCUMENTS
                && documents.iter().all(validate_non_empty_embedding_text)
        });
        if !valid_documents {
            return Err(invalid_rerank_request(
                "/documents",
                "documents must be a non-empty array of non-empty strings",
            ));
        }
        if object
            .get("top_n")
            .is_some_and(|value| !value.is_null() && !value.as_u64().is_some_and(|n| n > 0))
        {
            return Err(invalid_rerank_request(
                "/top_n",
                "must be a positive integer when present",
            ));
        }
        if object
            .get("return_documents")
            .is_some_and(|value| !value.is_null() && !value.is_boolean())
        {
            return Err(invalid_rerank_request(
                "/return_documents",
                "must be a boolean when present",
            ));
        }
    }
    if newapi {
        if object.keys().any(|field| {
            !matches!(
                field.as_str(),
                "model"
                    | "query"
                    | "documents"
                    | "top_n"
                    | "return_documents"
                    | "max_chunk_per_doc"
                    | "overlap_tokens"
            )
        }) {
            return Err(invalid_rerank_request(
                "/<unknown>",
                "the field is not part of the New API text rerank contract",
            ));
        }
        if !object
            .get("query")
            .is_some_and(validate_non_empty_embedding_text)
        {
            return Err(invalid_rerank_request(
                "/query",
                "query must be a non-empty string",
            ));
        }
        let documents = object
            .get("documents")
            .and_then(Value::as_array)
            .filter(|documents| {
                !documents.is_empty() && documents.len() <= MAX_SILICONFLOW_RERANK_DOCUMENTS
            })
            .ok_or_else(|| {
                invalid_rerank_request("/documents", "documents must be a non-empty text array")
            })?;
        if !documents.iter().all(validate_non_empty_embedding_text) {
            return Err(invalid_rerank_request(
                "/documents",
                "documents must contain non-empty strings",
            ));
        }
        if object.get("top_n").is_some_and(|value| {
            !value
                .as_u64()
                .is_some_and(|count| count > 0 && count <= documents.len() as u64)
        }) {
            return Err(invalid_rerank_request(
                "/top_n",
                "top_n must be a positive integer no greater than document count",
            ));
        }
        if object
            .get("return_documents")
            .is_some_and(|value| !value.is_boolean())
        {
            return Err(invalid_rerank_request(
                "/return_documents",
                "return_documents must be a boolean",
            ));
        }
        for (field, path) in [
            ("max_chunk_per_doc", "/max_chunk_per_doc"),
            ("overlap_tokens", "/overlap_tokens"),
        ] {
            if object
                .get(field)
                .is_some_and(|value| value.as_u64().is_none())
            {
                return Err(invalid_rerank_request(
                    path,
                    "must be a non-negative integer",
                ));
            }
        }
    }
    if siliconflow {
        if object.keys().any(|field| {
            !matches!(
                field.as_str(),
                "model"
                    | "query"
                    | "documents"
                    | "instruction"
                    | "top_n"
                    | "return_documents"
                    | "max_chunks_per_doc"
                    | "overlap_tokens"
            )
        }) {
            return Err(invalid_rerank_request(
                "/<unknown>",
                "the field is not part of the SiliconFlow text rerank contract",
            ));
        }
        if !object
            .get("query")
            .is_some_and(validate_non_empty_embedding_text)
        {
            return Err(invalid_rerank_request(
                "/query",
                "query must be a non-empty string",
            ));
        }
        let documents = object
            .get("documents")
            .ok_or_else(|| invalid_rerank_request("/documents", "documents is required"))?;
        let valid_documents = validate_non_empty_embedding_text(documents)
            || documents.as_array().is_some_and(|documents| {
                !documents.is_empty()
                    && documents.len() <= MAX_SILICONFLOW_RERANK_DOCUMENTS
                    && documents.iter().all(validate_non_empty_embedding_text)
            });
        if !valid_documents {
            return Err(invalid_rerank_request(
                "/documents",
                "documents must be a non-empty string or non-empty string array",
            ));
        }
        if object
            .get("instruction")
            .is_some_and(|value| !value.is_null() && !validate_non_empty_embedding_text(value))
        {
            return Err(invalid_rerank_request(
                "/instruction",
                "instruction must be a non-empty string when present",
            ));
        }
        for (field, path) in [
            ("top_n", "/top_n"),
            ("max_chunks_per_doc", "/max_chunks_per_doc"),
        ] {
            if object
                .get(field)
                .is_some_and(|value| !value.is_null() && !value.as_u64().is_some_and(|n| n > 0))
            {
                return Err(invalid_rerank_request(
                    path,
                    "must be a positive integer when present",
                ));
            }
        }
        if object
            .get("return_documents")
            .is_some_and(|value| !value.is_null() && !value.is_boolean())
        {
            return Err(invalid_rerank_request(
                "/return_documents",
                "must be a boolean when present",
            ));
        }
        if object.get("overlap_tokens").is_some_and(|value| {
            !value.is_null() && !value.as_u64().is_some_and(|tokens| tokens <= 80)
        }) {
            return Err(invalid_rerank_request(
                "/overlap_tokens",
                "must be an integer from zero through 80",
            ));
        }
    }
    Ok(())
}

fn invalid_rerank_request(path: &'static str, reason: &'static str) -> ProxyError {
    let message = format!("Invalid rerank request at {path}: {reason}.");
    ProxyError::gateway(
        ProxyErrorCode::InvalidRequestError,
        ExecutionStage::Parse,
        ResponseVisibility::NotVisible,
        Some(message.clone()),
        message,
    )
}

pub(in crate::proxy) fn validate_siliconflow_utility_response(
    data: &Value,
    kind: UtilityResponseKind,
) -> bool {
    match kind {
        UtilityResponseKind::Embeddings => {
            data.get("data")
                .and_then(Value::as_array)
                .is_some_and(|items| {
                    !items.is_empty()
                        && items.iter().all(|item| {
                            item.get("index").and_then(Value::as_u64).is_some()
                                && item.get("embedding").is_some_and(|embedding| {
                                    embedding.as_str().is_some_and(|value| !value.is_empty())
                                        || embedding.as_array().is_some_and(|values| {
                                            !values.is_empty()
                                                && values.iter().all(|value| {
                                                    value.as_f64().is_some_and(f64::is_finite)
                                                })
                                        })
                                })
                        })
                })
        }
        UtilityResponseKind::Rerank => {
            data.get("results")
                .and_then(Value::as_array)
                .is_some_and(|items| {
                    !items.is_empty()
                        && items.iter().all(|item| {
                            item.get("index").and_then(Value::as_u64).is_some()
                                && item
                                    .get("relevance_score")
                                    .and_then(Value::as_f64)
                                    .is_some_and(f64::is_finite)
                                && item.get("document").is_none_or(|document| {
                                    document.is_null()
                                        || document.as_object().is_some_and(|document| {
                                            document.get("text").and_then(Value::as_str).is_some()
                                        })
                                })
                        })
                })
        }
        UtilityResponseKind::GeminiCountTokens => false,
    }
}

/// The OpenRouter utility response contract: every delivered embedding and
/// rerank result must be individually readable. The body is relayed unchanged,
/// so index correspondence and the original vector encoding survive.
pub(in crate::proxy) fn validate_openrouter_utility_response(
    data: &Value,
    kind: UtilityResponseKind,
) -> bool {
    match kind {
        UtilityResponseKind::Embeddings => {
            data.get("data")
                .and_then(Value::as_array)
                .is_some_and(|items| {
                    !items.is_empty()
                        && items.iter().enumerate().all(|(position, item)| {
                            let index = item.get("index").and_then(Value::as_u64);
                            index.is_some_and(|index| index == position as u64)
                                && item.get("embedding").is_some_and(|embedding| {
                                    embedding.as_str().is_some_and(|value| !value.is_empty())
                                        || embedding.as_array().is_some_and(|values| {
                                            !values.is_empty()
                                                && values.iter().all(|value| {
                                                    value.as_f64().is_some_and(f64::is_finite)
                                                })
                                        })
                                })
                        })
                })
        }
        UtilityResponseKind::Rerank => {
            data.get("results")
                .and_then(Value::as_array)
                .is_some_and(|items| {
                    let mut seen = std::collections::BTreeSet::new();
                    items.iter().all(|item| {
                        let index = item.get("index").and_then(Value::as_u64);
                        let score = item
                            .get("relevance_score")
                            .and_then(Value::as_f64)
                            .is_some_and(f64::is_finite);
                        // `document` is only present when the request asked for it.
                        let document = item.get("document").is_none_or(|document| {
                            document.is_null()
                                || document.as_str().is_some_and(|text| !text.is_empty())
                                || document.as_object().is_some_and(|document| {
                                    document
                                        .get("text")
                                        .and_then(Value::as_str)
                                        .is_some_and(|text| !text.is_empty())
                                })
                        });
                        index.is_some_and(|index| seen.insert(index)) && score && document
                    })
                })
        }
        UtilityResponseKind::GeminiCountTokens => false,
    }
}

/// New API keeps the public index contract even when results arrive out of
/// order. A missing document in Rerank is valid for `return_documents:false`.
pub(in crate::proxy) fn validate_newapi_utility_response(
    data: &Value,
    kind: UtilityResponseKind,
) -> bool {
    match kind {
        UtilityResponseKind::Embeddings => {
            let Some(items) = data.get("data").and_then(Value::as_array).filter(|items| {
                !items.is_empty() && items.len() <= MAX_EMBEDDING_INPUT_ARRAY_LENGTH
            }) else {
                return false;
            };
            let mut seen = std::collections::BTreeSet::new();
            items.iter().all(|item| {
                let index = item.get("index").and_then(Value::as_u64);
                index.is_some_and(|index| index < items.len() as u64 && seen.insert(index))
                    && item.get("embedding").is_some_and(|embedding| {
                        embedding.as_str().is_some_and(|value| !value.is_empty())
                            || embedding.as_array().is_some_and(|values| {
                                !values.is_empty()
                                    && values
                                        .iter()
                                        .all(|value| value.as_f64().is_some_and(f64::is_finite))
                            })
                    })
            })
        }
        UtilityResponseKind::Rerank => {
            let Some(items) = data
                .get("results")
                .and_then(Value::as_array)
                .filter(|items| items.len() <= MAX_SILICONFLOW_RERANK_DOCUMENTS)
            else {
                return false;
            };
            let mut seen = std::collections::BTreeSet::new();
            items.iter().all(|item| {
                item.get("index")
                    .and_then(Value::as_u64)
                    .is_some_and(|index| seen.insert(index))
                    && item
                        .get("relevance_score")
                        .and_then(Value::as_f64)
                        .is_some_and(f64::is_finite)
                    && item.get("document").is_none_or(|document| {
                        document.is_null()
                            || document.as_str().is_some_and(|text| !text.is_empty())
                            || document.as_object().is_some_and(|document| {
                                document.get("text").and_then(Value::as_str).is_some()
                            })
                    })
            })
        }
        UtilityResponseKind::GeminiCountTokens => false,
    }
}

pub(super) async fn execute_utility_proxy(
    app_state: Arc<AppState>,
    input: UtilityExecutionInput,
) -> Result<Response<Body>, ProxyError> {
    let UtilityExecutionInput {
        cancellation,
        api_key,
        operation,
        execution_plan,
        original_headers,
        request_context,
        parsed_request,
    } = input;
    let ParsedProxyRequest { data, body: _body } = parsed_request;

    execute_utility(
        app_state,
        UtilityOrchestrationInput {
            cancellation,
            api_key,
            operation,
            execution_plan,
            original_headers,
            request_context,
            data,
        },
    )
    .await
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{
        GeminiCountTokensObservationError, GeminiTokenModality, MAX_EMBEDDING_INPUT_ARRAY_LENGTH,
        observe_gemini_count_tokens_response, validate_embeddings_request,
        validate_gemini_count_tokens_request, validate_newapi_utility_response,
        validate_openrouter_utility_response, validate_rerank_request,
        validate_siliconflow_utility_response,
    };
    use {
        crate::proxy::ProxyErrorCode,
        cyder_domain::channel::{ChannelApiId, ChannelApiIdentity, ChannelType},
    };

    const fn api(channel_type: ChannelType, api_id: ChannelApiId) -> ChannelApiIdentity {
        ChannelApiIdentity {
            channel_type,
            api_id,
        }
    }

    #[test]
    fn gemini_count_tokens_request_requires_one_path_owned_shape() {
        for valid in [
            json!({
                "contents": [{"role": "user", "parts": [{"text": "count me"}]}],
                "futureRootField": true
            }),
            json!({
                "generateContentRequest": {
                    "contents": [{"parts": [{"inlineData": {"mimeType": "image/png", "data": "AA=="}}]}],
                    "generationConfig": {"temperature": 0.2}
                }
            }),
        ] {
            validate_gemini_count_tokens_request(&valid).expect("valid CountTokens request");
        }

        for invalid in [
            json!(null),
            json!({}),
            json!({"contents": []}),
            json!({"contents": "secret"}),
            json!({"contents": [{"parts": []}]}),
            json!({"contents": [{"parts": [{}]}]}),
            json!({
                "contents": [{"parts": [{"text": "a"}]}],
                "generateContentRequest": {"contents": [{"parts": [{"text": "b"}]}]}
            }),
            json!({"model": "models/path-conflict", "contents": [{"parts": [{"text": "a"}]}]}),
            json!({"generateContentRequest": {}}),
            json!({"generateContentRequest": {"generationConfig": {"temperature": 0.2}}}),
            json!({
                "generateContentRequest": {
                    "model": "models/path-conflict",
                    "contents": [{"parts": [{"text": "a"}]}]
                }
            }),
        ] {
            let error = validate_gemini_count_tokens_request(&invalid)
                .expect_err("invalid CountTokens request");
            assert_eq!(error.code(), ProxyErrorCode::InvalidRequestError);
            assert!(!error.operator_message().contains("secret"));
            assert!(!error.operator_message().contains("path-conflict"));
        }
    }

    #[test]
    fn gemini_count_tokens_observer_is_typed_bounded_and_future_safe() {
        let observed = observe_gemini_count_tokens_response(&json!({
            "totalTokens": 23,
            "cachedContentTokenCount": 3,
            "promptTokensDetails": [
                {"modality": "TEXT", "tokenCount": 20},
                {"modality": "FUTURE_MODALITY", "tokenCount": 3}
            ],
            "futureCountField": {"private": "ignored"}
        }))
        .expect("valid CountTokens response observation");

        assert_eq!(observed.total_tokens, 23);
        assert_eq!(observed.cached_content_token_count, Some(3));
        assert_eq!(observed.prompt_token_details.len(), 2);
        assert_eq!(
            observed.prompt_token_details[0].modality,
            GeminiTokenModality::Text
        );
        assert_eq!(
            observed.prompt_token_details[1].modality,
            GeminiTokenModality::Unknown
        );

        for (invalid, expected) in [
            (
                json!([]),
                GeminiCountTokensObservationError::InvalidEnvelope,
            ),
            (
                json!({"totalTokens": -1}),
                GeminiCountTokensObservationError::InvalidTotalTokens,
            ),
            (
                json!({"totalTokens": 1, "cachedContentTokenCount": "private"}),
                GeminiCountTokensObservationError::InvalidCachedContentTokenCount,
            ),
            (
                json!({"totalTokens": 1, "promptTokensDetails": {}}),
                GeminiCountTokensObservationError::InvalidPromptTokenDetails,
            ),
            (
                json!({"totalTokens": 1, "promptTokensDetails": [{"modality": "TEXT"}]}),
                GeminiCountTokensObservationError::InvalidPromptTokenDetail,
            ),
        ] {
            assert_eq!(
                observe_gemini_count_tokens_response(&invalid),
                Err(expected)
            );
        }

        let too_many = vec![json!({"modality": "TEXT", "tokenCount": 1}); 33];
        assert_eq!(
            observe_gemini_count_tokens_response(&json!({
                "totalTokens": 33,
                "promptTokensDetails": too_many
            })),
            Err(GeminiCountTokensObservationError::TooManyPromptTokenDetails)
        );
    }

    #[test]
    fn openai_embeddings_validate_official_fields_and_keep_unknown_extensions() {
        for input in [
            json!("hello"),
            json!(["hello", "world"]),
            json!([1, 2, 3]),
            json!([[1, 2], [3, 4]]),
        ] {
            assert!(
                validate_embeddings_request(
                    &json!({
                        "model": "text-embedding-3-small",
                        "input": input,
                        "encoding_format": "base64",
                        "dimensions": 256,
                        "user": "operator-client",
                        "vendor_extension": {"enabled": true}
                    }),
                    api(ChannelType::Openai, ChannelApiId::Embeddings),
                )
                .is_ok()
            );
        }

        for invalid in [
            json!([]),
            json!([""]),
            json!([1, "mixed"]),
            json!([-1, 2]),
            json!([[1], []]),
            json!({"text": "hello"}),
        ] {
            assert!(
                validate_embeddings_request(
                    &json!({"model": "embedding", "input": invalid}),
                    api(ChannelType::Openai, ChannelApiId::Embeddings),
                )
                .is_err()
            );
        }

        let oversized = vec![json!(1); MAX_EMBEDDING_INPUT_ARRAY_LENGTH + 1];
        assert!(
            validate_embeddings_request(
                &json!({"model": "embedding", "input": oversized}),
                api(ChannelType::Openai, ChannelApiId::Embeddings),
            )
            .is_err()
        );
    }

    #[test]
    fn openai_embeddings_reject_invalid_known_official_fields() {
        for request in [
            json!({"model": "embedding", "input": "hello", "encoding_format": "hex"}),
            json!({"model": "embedding", "input": "hello", "dimensions": 0}),
            json!({"model": "embedding", "input": "hello", "user": 42}),
        ] {
            let error = validate_embeddings_request(
                &request,
                api(ChannelType::Openai, ChannelApiId::Embeddings),
            )
            .unwrap_err();
            assert_eq!(error.code(), ProxyErrorCode::InvalidRequestError);
        }
    }

    #[test]
    fn compatible_embeddings_only_validate_the_core_envelope() {
        assert!(
            validate_embeddings_request(
                &json!({
                    "model": "embedding",
                    "input": ["hello", "world"],
                    "encoding_format": {"vendor": true},
                    "dimensions": "vendor-default",
                    "vendor_extension": [1, 2, 3]
                }),
                api(ChannelType::OpenaiCompatible, ChannelApiId::Embeddings),
            )
            .is_ok()
        );
    }

    #[test]
    fn gemini_openai_embeddings_use_a_closed_model_and_string_input_contract() {
        assert!(
            validate_embeddings_request(
                &json!({"model": "gemini-embedding-001", "input": "hello"}),
                api(ChannelType::Gemini, ChannelApiId::OpenaiEmbeddings),
            )
            .is_ok()
        );
        for request in [
            json!({"model": "gemini-embedding-001", "input": ["hello"]}),
            json!({"model": "gemini-embedding-001", "input": "hello", "dimensions": 256}),
            json!({"model": "gemini-embedding-001", "input": "hello", "extension": true}),
        ] {
            assert!(
                validate_embeddings_request(
                    &request,
                    api(ChannelType::Gemini, ChannelApiId::OpenaiEmbeddings),
                )
                .is_err()
            );
        }
    }

    #[test]
    fn embeddings_require_an_object_non_empty_model_and_input() {
        for request in [
            json!(null),
            json!([]),
            json!({}),
            json!({"model": "", "input": "hello"}),
            json!({"model": "embedding"}),
        ] {
            let error = validate_embeddings_request(
                &request,
                api(ChannelType::Openai, ChannelApiId::Embeddings),
            )
            .unwrap_err();
            assert_eq!(error.code(), ProxyErrorCode::InvalidRequestError);
        }
    }

    #[test]
    fn rerank_is_a_compatible_only_transparent_envelope() {
        let request = json!({
            "model": "rerank-model",
            "query": {"provider": "specific"},
            "documents": "provider-defined",
            "private_extension": {"nested": [true, 42]}
        });
        assert!(
            validate_rerank_request(
                &request,
                api(ChannelType::OpenaiCompatible, ChannelApiId::Rerank),
            )
            .is_ok()
        );
        for unsupported in [
            api(ChannelType::Openai, ChannelApiId::Embeddings),
            api(ChannelType::Gemini, ChannelApiId::OpenaiEmbeddings),
            api(ChannelType::Gemini, ChannelApiId::CountTokens),
        ] {
            let error = validate_rerank_request(&request, unsupported).unwrap_err();
            assert_eq!(error.code(), ProxyErrorCode::UnsupportedCapabilityError);
        }
    }

    #[test]
    fn rerank_requires_an_object_with_a_non_empty_string_model() {
        for request in [
            json!(null),
            json!([]),
            json!({}),
            json!({"model": ""}),
            json!({"model": 42}),
        ] {
            let error = validate_rerank_request(
                &request,
                api(ChannelType::OpenaiCompatible, ChannelApiId::Rerank),
            )
            .unwrap_err();
            assert_eq!(error.code(), ProxyErrorCode::InvalidRequestError);
        }
    }

    #[test]
    fn siliconflow_embeddings_are_text_only_and_validate_declared_output_controls() {
        let identity = api(ChannelType::Siliconflow, ChannelApiId::Embeddings);
        for request in [
            json!({"model":"future/embedding","input":"hello"}),
            json!({"model":"future/embedding","input":["hello","world"],"encoding_format":"base64","dimensions":256}),
        ] {
            validate_embeddings_request(&request, identity).unwrap();
        }
        for request in [
            json!({"model":"future/embedding","input":[]}),
            json!({"model":"future/embedding","input":[1,2]}),
            json!({"model":"future/embedding","input":{"text":"hello"}}),
            json!({"model":"future/embedding","input":{"image":"https://example.test/i.png"}}),
            json!({"model":"future/embedding","input":"hello","encoding_format":"hex"}),
            json!({"model":"future/embedding","input":"hello","dimensions":0}),
            json!({"model":"future/embedding","input":"hello","stream":true}),
        ] {
            let error = validate_embeddings_request(&request, identity).unwrap_err();
            assert_eq!(error.code(), ProxyErrorCode::InvalidRequestError);
        }
    }

    #[test]
    fn siliconflow_rerank_is_text_only_and_bounds_all_declared_controls() {
        let identity = api(ChannelType::Siliconflow, ChannelApiId::Rerank);
        validate_rerank_request(
            &json!({
                "model":"future/reranker",
                "query":"gateway",
                "documents":["first","second"],
                "instruction":"rank for relevance",
                "top_n":2,
                "return_documents":true,
                "max_chunks_per_doc":1024,
                "overlap_tokens":80
            }),
            identity,
        )
        .unwrap();
        for request in [
            json!({"model":"reranker","query":"","documents":["one"]}),
            json!({"model":"reranker","query":{"text":"q"},"documents":["one"]}),
            json!({"model":"reranker","query":"q","documents":[]}),
            json!({"model":"reranker","query":"q","documents":[{"text":"one"}]}),
            json!({"model":"reranker","query":"q","documents":[{"image":"url"}]}),
            json!({"model":"reranker","query":"q","documents":["one"],"instruction":""}),
            json!({"model":"reranker","query":"q","documents":["one"],"top_n":0}),
            json!({"model":"reranker","query":"q","documents":["one"],"return_documents":"yes"}),
            json!({"model":"reranker","query":"q","documents":["one"],"max_chunks_per_doc":0}),
            json!({"model":"reranker","query":"q","documents":["one"],"overlap_tokens":81}),
            json!({"model":"reranker","query":"q","documents":["one"],"stream":true}),
        ] {
            let error = validate_rerank_request(&request, identity).unwrap_err();
            assert_eq!(error.code(), ProxyErrorCode::InvalidRequestError);
        }
    }

    #[test]
    fn r104_r107_openrouter_embeddings_accept_the_four_declared_input_forms() {
        let api = api(ChannelType::Openrouter, ChannelApiId::Embeddings);
        for input in [
            json!("a text"),
            json!(["first", "second"]),
            json!([1, 2, 3]),
            json!([[1, 2], [3, 4]]),
        ] {
            assert!(
                validate_embeddings_request(
                    &json!({
                        "model": "m",
                        "input": input,
                        "encoding_format": "base64",
                        "dimensions": 256,
                        "input_type": "search_query"
                    }),
                    api
                )
                .is_ok(),
                "{input} must be accepted"
            );
        }
    }

    #[test]
    fn r104_r107_openrouter_embeddings_refuse_unverified_inputs_and_controls() {
        let api = api(ChannelType::Openrouter, ChannelApiId::Embeddings);
        for (label, body) in [
            (
                "multimodal_object",
                json!({"model":"m","input":[{"content":[{"type":"text","text":"x"}]}]}),
            ),
            (
                "heterogeneous_array",
                json!({"model":"m","input":["text", 7]}),
            ),
            ("non_integer_token", json!({"model":"m","input":[1.5, 2]})),
            ("empty_string", json!({"model":"m","input":""})),
            ("stream", json!({"model":"m","input":"x","stream":true})),
            (
                "unknown_field",
                json!({"model":"m","input":"x","provider":{"only":["p"]}}),
            ),
            (
                "bad_encoding",
                json!({"model":"m","input":"x","encoding_format":"int8"}),
            ),
            (
                "bad_dimensions",
                json!({"model":"m","input":"x","dimensions":0}),
            ),
            (
                "bad_input_type",
                json!({"model":"m","input":"x","input_type":""}),
            ),
        ] {
            assert!(
                validate_embeddings_request(&body, api).is_err(),
                "{label} must be refused"
            );
        }
    }

    #[test]
    fn r104_r107_openrouter_rerank_is_text_only_and_bounded() {
        let api = api(ChannelType::Openrouter, ChannelApiId::Rerank);
        assert!(
            validate_rerank_request(
                &json!({
                    "model": "m",
                    "query": "what is the capital",
                    "documents": ["Paris", "Berlin"],
                    "top_n": 2,
                    "return_documents": true
                }),
                api
            )
            .is_ok()
        );
        for (label, body) in [
            (
                "object_documents",
                json!({"model":"m","query":"q","documents":[{"text":"x"}]}),
            ),
            (
                "single_string_documents",
                json!({"model":"m","query":"q","documents":"text"}),
            ),
            (
                "empty_documents",
                json!({"model":"m","query":"q","documents":[]}),
            ),
            (
                "unknown_field",
                json!({"model":"m","query":"q","documents":["t"],"instruction":"x"}),
            ),
            (
                "zero_top_n",
                json!({"model":"m","query":"q","documents":["t"],"top_n":0}),
            ),
            (
                "non_boolean_return_documents",
                json!({"model":"m","query":"q","documents":["t"],"return_documents":"yes"}),
            ),
        ] {
            assert!(
                validate_rerank_request(&body, api).is_err(),
                "{label} must be refused"
            );
        }
    }

    #[test]
    fn r104_r107_openrouter_utility_responses_require_ordered_results_and_encoding() {
        let fixture = |name: &str| -> serde_json::Value {
            serde_json::from_str(match name {
                "float" => include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../crates/transform/src/transform/testdata/r104_r107/openrouter-embeddings-response.json"
                )),
                "base64" => include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../crates/transform/src/transform/testdata/r104_r107/openrouter-embeddings-base64-response.json"
                )),
                _ => include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../crates/transform/src/transform/testdata/r104_r107/openrouter-rerank-response.json"
                )),
            })
            .unwrap()
        };
        for response in [fixture("float"), fixture("base64")] {
            assert!(validate_openrouter_utility_response(
                &response,
                super::UtilityResponseKind::Embeddings
            ));
        }
        let rerank = fixture("rerank");
        assert!(validate_openrouter_utility_response(
            &rerank,
            super::UtilityResponseKind::Rerank
        ));
        // `search_units` is platform billing metadata and never changes the
        // shape check.
        assert_eq!(rerank["usage"]["search_units"], 1);
        for (label, kind, response) in [
            (
                "misordered_index",
                super::UtilityResponseKind::Embeddings,
                json!({"data":[{"index":1,"embedding":[0.1]},{"index":0,"embedding":[0.2]}]}),
            ),
            (
                "empty_vectors",
                super::UtilityResponseKind::Embeddings,
                json!({"data":[{"index":0,"embedding":[]}]}),
            ),
            (
                "non_numeric_vector",
                super::UtilityResponseKind::Embeddings,
                json!({"data":[{"index":0,"embedding":["NaN"]}]}),
            ),
            (
                "duplicate_rerank_index",
                super::UtilityResponseKind::Rerank,
                json!({"results":[
                    {"index":0,"relevance_score":0.9},
                    {"index":0,"relevance_score":0.5}
                ]}),
            ),
            (
                "missing_score",
                super::UtilityResponseKind::Rerank,
                json!({"results":[{"index":0}]}),
            ),
            (
                "document_without_text",
                super::UtilityResponseKind::Rerank,
                json!({"results":[{"index":0,"relevance_score":0.9,"document":{"image":"https://x.invalid/a.png"}}]}),
            ),
        ] {
            assert!(
                !validate_openrouter_utility_response(&response, kind),
                "{label} must be refused"
            );
        }
        // A rerank response without documents is valid when the caller did not
        // ask for them.
        assert!(validate_openrouter_utility_response(
            &json!({"results":[{"index":2,"relevance_score":0.5}]}),
            super::UtilityResponseKind::Rerank
        ));
    }

    #[test]
    fn siliconflow_utility_responses_require_indexed_vectors_or_scores() {
        assert!(validate_siliconflow_utility_response(
            &json!({"data":[{"index":0,"embedding":[0.1,-0.2]},{"index":1,"embedding":"ZmFrZQ=="}],"metadata":{"kept":true}}),
            super::UtilityResponseKind::Embeddings,
        ));
        assert!(validate_siliconflow_utility_response(
            &json!({"results":[{"index":0,"relevance_score":0.9,"document":{"text":"first"}}],"meta":{"kept":true}}),
            super::UtilityResponseKind::Rerank,
        ));
        for (kind, response) in [
            (
                super::UtilityResponseKind::Embeddings,
                json!({"data":[{"index":0,"embedding":[]}]}),
            ),
            (
                super::UtilityResponseKind::Rerank,
                json!({"results":[{"index":0,"relevance_score":"private"}]}),
            ),
        ] {
            assert!(!validate_siliconflow_utility_response(&response, kind));
        }
    }

    #[test]
    fn r105_r109_newapi_text_utility_validates_original_field_names_and_indices() {
        let embedding = api(ChannelType::NewApi, ChannelApiId::Embeddings);
        for input in [json!("text"), json!(["first", "second"])] {
            assert!(
                validate_embeddings_request(
                    &json!({"model":"m","input":input,"dimensions":2,"encoding_format":"float"}),
                    embedding
                )
                .is_ok()
            );
        }
        for input in [
            json!([1, 2]),
            json!({"image":"data:image/png;base64,AA=="}),
            json!(["text", 1]),
        ] {
            assert!(
                validate_embeddings_request(&json!({"model":"m","input":input}), embedding)
                    .is_err()
            );
        }
        for bad in [
            json!({"dimensions":0}),
            json!({"encoding_format":"hex"}),
            json!({"stream":true}),
        ] {
            let mut request = json!({"model":"m","input":"text"});
            request
                .as_object_mut()
                .unwrap()
                .extend(bad.as_object().unwrap().clone());
            assert!(validate_embeddings_request(&request, embedding).is_err());
        }
        let rerank = api(ChannelType::NewApi, ChannelApiId::Rerank);
        assert!(validate_rerank_request(&json!({"model":"m","query":"query","documents":["first","second"],"top_n":1,"return_documents":false,"max_chunk_per_doc":0,"overlap_tokens":1000}), rerank).is_ok());
        for bad in [
            json!({"max_chunks_per_doc":1}),
            json!({"max_chunk_per_doc":-1}),
            json!({"overlap_tokens":"80"}),
            json!({"top_n":3}),
            json!({"documents":[{"text":"object"}]}),
        ] {
            let mut request = json!({"model":"m","query":"query","documents":["first","second"]});
            request
                .as_object_mut()
                .unwrap()
                .extend(bad.as_object().unwrap().clone());
            assert!(validate_rerank_request(&request, rerank).is_err());
        }
        assert!(validate_newapi_utility_response(
            &json!({"data":[{"index":1,"embedding":[0.3,0.4]},{"index":0,"embedding":[0.1,0.2]}]}),
            super::UtilityResponseKind::Embeddings
        ));
        assert!(!validate_newapi_utility_response(
            &json!({"data":[{"index":1,"embedding":[0.3]},{"index":1,"embedding":[0.1]}]}),
            super::UtilityResponseKind::Embeddings
        ));
        assert!(validate_newapi_utility_response(
            &json!({"results":[{"index":1,"relevance_score":0.8}]}),
            super::UtilityResponseKind::Rerank
        ));
        assert!(!validate_newapi_utility_response(
            &json!({"results":[{"index":1,"relevance_score":"bad"}]}),
            super::UtilityResponseKind::Rerank
        ));
    }
}
