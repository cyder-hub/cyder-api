use axum::{
    body::Bytes,
    http::{HeaderMap, HeaderValue},
};
use reqwest::header::{
    ACCEPT_ENCODING, AUTHORIZATION, CONTENT_LENGTH, COOKIE, HOST, PROXY_AUTHORIZATION,
    TRANSFER_ENCODING,
};
use serde_json::Value;

use crate::{
    proxy::{
        ExecutionStage, ProxyError, ProxyErrorCode, ResponseVisibility, protocol_transform_error,
        request_context::{ProxyRequestContext, X_CLIENT_REQUEST_ID, X_REQUEST_ID},
        runtime::{
            header_policy::remove_unsupported_observability_headers,
            request_patch::apply_request_patches, route_resolver::ExecutionTarget,
            transport::ProxyResponseMode,
        },
        utility::{
            UtilityOperation, validate_embeddings_request, validate_gemini_count_tokens_request,
            validate_rerank_request,
        },
    },
    service::{
        channel_adapter::{
            ChannelAdapterError, ChannelRequestMode, ChannelRequestTarget,
            apply_channel_request_authentication, resolve_channel_request_target,
        },
        provider_credential::ProviderCredential,
        upstream_response::apply_upstream_accept_encoding,
    },
};
use cyder_domain::{
    channel::ChannelApiId,
    enums::{DownstreamProtocol, RequestOperation, UpstreamProtocol},
    request_patch::RuntimeResolvedRequestPatch,
    usage::UsageProducerProfile,
};

pub(in crate::proxy) struct MaterializedRequest {
    pub final_url: String,
    pub final_headers: HeaderMap,
    pub final_body: Bytes,
    pub response_mode: ProxyResponseMode,
    pub usage_profile: UsageProducerProfile,
    pub input_image_count: i64,
    pub channel_target: ChannelRequestTarget,
}

fn adapter_error(error: ChannelAdapterError) -> ProxyError {
    ProxyError::gateway(
        ProxyErrorCode::ProviderConfigurationError,
        ExecutionStage::Materialize,
        ResponseVisibility::NotVisible,
        None,
        format!("failed to materialize selected Channel API: {error}"),
    )
}

fn patch_validation_error(path: &str, reason: &str) -> ProxyError {
    ProxyError::gateway(
        ProxyErrorCode::ProviderConfigurationError,
        ExecutionStage::Patch,
        ResponseVisibility::NotVisible,
        None,
        format!("final patched request is invalid at {path}: {reason}"),
    )
}

fn build_headers(
    original: &HeaderMap,
    downstream_protocol: DownstreamProtocol,
    upstream_protocol: UpstreamProtocol,
) -> HeaderMap {
    let mut headers = HeaderMap::new();
    for (name, value) in original {
        if name != HOST
            && name != CONTENT_LENGTH
            && name != ACCEPT_ENCODING
            && name != TRANSFER_ENCODING
            && name != COOKIE
            && name != PROXY_AUTHORIZATION
            && name != AUTHORIZATION
            && name != "api-key"
            && name != "x-api-key"
            && name != "x-goog-api-key"
            && name != "anthropic-version"
            && (name != "anthropic-beta"
                || (downstream_protocol == DownstreamProtocol::Anthropic
                    && upstream_protocol == UpstreamProtocol::Anthropic))
            && name != X_REQUEST_ID
            && name != X_CLIENT_REQUEST_ID
            && !cyder_domain::request_patch::is_unsupported_observability_header(name.as_str())
        {
            headers.insert(name.clone(), value.clone());
        }
    }
    remove_unsupported_observability_headers(&mut headers);
    headers
}

fn upstream_model(target: &ExecutionTarget) -> &str {
    target
        .model
        .real_model_name
        .as_deref()
        .filter(|name| !name.is_empty())
        .unwrap_or(&target.model.model_name)
}

fn resolve_target(
    target: &ExecutionTarget,
    mode: ChannelRequestMode,
) -> Result<ChannelRequestTarget, ProxyError> {
    let channel_target = resolve_channel_request_target(
        &target.provider.channel_config,
        target.channel_api.identity(),
        upstream_model(target),
        mode,
    )
    .map_err(adapter_error)?;
    debug_assert_eq!(
        channel_target.request_contract(),
        target.channel_api.request_contract()
    );
    Ok(channel_target)
}

fn serialize_body(body: &Value) -> Result<Bytes, ProxyError> {
    serde_json::to_vec(body).map(Bytes::from).map_err(|error| {
        protocol_transform_error(
            ExecutionStage::Materialize,
            ResponseVisibility::NotVisible,
            "Failed to serialize final request body",
            error,
        )
    })
}

pub(in crate::proxy) async fn materialize_generation_request(
    target: &ExecutionTarget,
    is_stream: bool,
    original_headers: &HeaderMap,
) -> Result<MaterializedRequest, ProxyError> {
    let assessment = target.channel_api.generation_assessment().ok_or_else(|| {
        ProxyError::gateway(
            ProxyErrorCode::ProviderConfigurationError,
            ExecutionStage::Materialize,
            ResponseVisibility::NotVisible,
            None,
            "generation execution plan is missing its frozen Transform assessment",
        )
    })?;
    let channel_target = resolve_target(
        target,
        if is_stream {
            ChannelRequestMode::Stream
        } else {
            ChannelRequestMode::NonStream
        },
    )?;
    let mut body = assessment.payload().clone();
    let mut url = channel_target.url().clone();
    let mut headers = build_headers(
        original_headers,
        target.downstream_protocol,
        channel_target.upstream_protocol(),
    );
    let patches = target
        .channel_api
        .request_patch()
        .map(|evaluation| {
            evaluation
                .effective_rules
                .iter()
                .cloned()
                .map(RuntimeResolvedRequestPatch::from)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    apply_request_patches(&mut body, &mut url, &mut headers, &patches)?;
    assessment
        .validate_after_patch(&body)
        .map_err(|error| patch_validation_error(error.path, error.reason))?;
    apply_upstream_accept_encoding(&mut headers, is_stream);
    let upstream_protocol = channel_target.upstream_protocol();
    let input_image_count = cyder_transform::materialized_channel_input_image_count(
        &body,
        &target.channel_api.identity(),
    )
    .map_err(|error| usage_profile_error(error.to_string()))?;
    let usage_profile = UsageProducerProfile::for_channel_api(&target.channel_api.identity())
        .map_err(|error| usage_profile_error(error.to_string()))?;
    Ok(MaterializedRequest {
        final_url: url.to_string(),
        final_headers: headers,
        final_body: serialize_body(&body)?,
        response_mode: ProxyResponseMode::Generation {
            downstream_protocol: target.downstream_protocol,
            upstream_protocol,
        },
        usage_profile,
        input_image_count,
        channel_target,
    })
}

pub(in crate::proxy) async fn materialize_utility_request(
    target: &ExecutionTarget,
    operation: &UtilityOperation,
    mut data: Value,
    original_headers: &HeaderMap,
) -> Result<MaterializedRequest, ProxyError> {
    match (
        operation.request_operation,
        target.channel_api.identity().api_id,
    ) {
        (
            RequestOperation::Embedding,
            ChannelApiId::Embeddings | ChannelApiId::OpenaiEmbeddings,
        ) => {
            validate_embeddings_request(&data, target.channel_api.identity())?;
        }
        (RequestOperation::Rerank, ChannelApiId::Rerank) => {
            validate_rerank_request(&data, target.channel_api.identity())?;
        }
        (RequestOperation::CountTokens, ChannelApiId::CountTokens) => {
            validate_gemini_count_tokens_request(&data)?;
        }
        _ => {
            return Err(ProxyError::gateway(
                ProxyErrorCode::UnsupportedCapabilityError,
                ExecutionStage::Capability,
                ResponseVisibility::NotVisible,
                None,
                "selected Channel API does not implement the requested utility operation",
            ));
        }
    }
    if matches!(
        operation.request_operation,
        RequestOperation::Embedding | RequestOperation::Rerank
    ) {
        if let Some(object) = data.as_object_mut() {
            object.insert(
                "model".to_string(),
                Value::String(upstream_model(target).to_string()),
            );
        }
    }
    let channel_target = resolve_target(target, ChannelRequestMode::NonStream)?;
    let mut headers = build_headers(
        original_headers,
        operation.downstream_protocol,
        channel_target.upstream_protocol(),
    );
    apply_upstream_accept_encoding(&mut headers, false);
    let upstream_protocol = channel_target.upstream_protocol();
    let usage_profile = UsageProducerProfile::for_channel_api(&target.channel_api.identity())
        .map_err(|error| usage_profile_error(error.to_string()))?;
    let input_image_count = materialized_input_image_count(upstream_protocol, &data)?;
    Ok(MaterializedRequest {
        final_url: channel_target.url().to_string(),
        final_headers: headers,
        final_body: serialize_body(&data)?,
        response_mode: ProxyResponseMode::Utility {
            downstream_protocol: operation.downstream_protocol,
            upstream_protocol,
            kind: operation.response_kind(),
        },
        usage_profile,
        input_image_count,
        channel_target,
    })
}

pub(in crate::proxy) fn apply_provider_authentication(
    headers: &mut HeaderMap,
    target: &ChannelRequestTarget,
    credential: &ProviderCredential,
) -> Result<(), ProxyError> {
    apply_channel_request_authentication(headers, target, credential).map_err(adapter_error)
}

pub(in crate::proxy) fn apply_gateway_request_identity(
    headers: &mut HeaderMap,
    request_context: &ProxyRequestContext,
) {
    headers.remove(&X_REQUEST_ID);
    headers.remove(&X_CLIENT_REQUEST_ID);
    headers.insert(
        &X_REQUEST_ID,
        HeaderValue::from_str(request_context.request_id.as_str())
            .expect("generated request id must be a valid header value"),
    );
}

fn usage_profile_error(reason: String) -> ProxyError {
    ProxyError::gateway(
        ProxyErrorCode::ProviderConfigurationError,
        ExecutionStage::Materialize,
        ResponseVisibility::NotVisible,
        None,
        reason,
    )
}

fn materialized_input_image_count(
    protocol: UpstreamProtocol,
    body: &Value,
) -> Result<i64, ProxyError> {
    let count = match protocol {
        UpstreamProtocol::Openai => count_typed_content_parts(body.get("messages"), |part| {
            part.get("type").and_then(Value::as_str) == Some("image_url")
        }),
        UpstreamProtocol::Responses => count_typed_content_parts(body.get("input"), |part| {
            part.get("type").and_then(Value::as_str) == Some("input_image")
        }),
        UpstreamProtocol::Anthropic => count_typed_content_parts(body.get("messages"), |part| {
            part.get("type").and_then(Value::as_str) == Some("image")
        }),
        UpstreamProtocol::Gemini => {
            let contents = body.get("contents").or_else(|| {
                body.get("generateContentRequest")
                    .and_then(|request| request.get("contents"))
            });
            count_typed_content_parts(contents, is_gemini_image_part)
        }
    };
    i64::try_from(count).map_err(|_| usage_profile_error("input image count overflow".into()))
}

fn count_typed_content_parts(items: Option<&Value>, is_image: impl Fn(&Value) -> bool) -> usize {
    items
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| item.get("content").or_else(|| item.get("parts")))
        .filter_map(Value::as_array)
        .flatten()
        .filter(|part| is_image(part))
        .count()
}

fn is_gemini_image_part(part: &Value) -> bool {
    ["inlineData", "inline_data", "fileData", "file_data"]
        .into_iter()
        .filter_map(|key| part.get(key))
        .any(|data| {
            data.get("mimeType")
                .or_else(|| data.get("mime_type"))
                .and_then(Value::as_str)
                .is_some_and(|mime| mime.starts_with("image/"))
        })
}

#[cfg(test)]
mod tests;
