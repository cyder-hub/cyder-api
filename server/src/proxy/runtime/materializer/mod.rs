use axum::{
    body::Bytes,
    http::{HeaderMap, HeaderValue, header::CONTENT_TYPE},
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
            request_patch::apply_request_patches_with_observer, route_resolver::ExecutionTarget,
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
    cost::{preflight::KnownDispatchPriceFactV3, rate_card::v2::PriceSelectorV2},
    enums::{DownstreamProtocol, RequestOperation, UpstreamProtocol},
    request_patch::{RequestPatchProtectionContext, RuntimeResolvedRequestPatch},
    usage::v2::{
        IMAGE_OUTPUT_FINAL, ImageSpec, ImageSpecSource, ImageSpecValue, NamespacedImageSpecValue,
    },
};
use cyder_transform::cliproxyapi_images::{
    materialize_cliproxyapi_images_request, validate_materialized_cliproxyapi_images_request,
};
use cyder_transform::images::{
    ImagesRequest, MultipartAttachment, materialize_openai_images_request,
};
use cyder_transform::images_bridge::{GeminiImagesBridgeProfile, bridge_images_request_to_gemini};
use cyder_transform::newapi_images::materialize_newapi_images_request;
use cyder_transform::siliconflow_images::{
    materialize_siliconflow_images_request, validate_materialized_siliconflow_request,
};
use cyder_transform::wire_usage::WireUsageProfile;
use cyder_transform::xai_images::materialize_xai_images_request;

pub(in crate::proxy) struct MaterializedRequest {
    pub final_url: String,
    pub final_headers: HeaderMap,
    pub final_body: Bytes,
    pub response_mode: ProxyResponseMode,
    pub usage_profile: WireUsageProfile,
    pub input_image_count: i64,
    pub known_price_facts: Vec<KnownDispatchPriceFactV3>,
    pub channel_target: ChannelRequestTarget,
}

/// Final protocol/Patch/provider preparation, with a body that has not crossed
/// the capture or serialization boundary. Production protects this owned Value.
pub(in crate::proxy) struct PreparedGenerationRequest {
    body: Value,
    final_url: String,
    final_headers: HeaderMap,
    response_mode: ProxyResponseMode,
    usage_profile: WireUsageProfile,
    input_image_count: i64,
    known_price_facts: Vec<KnownDispatchPriceFactV3>,
    channel_target: ChannelRequestTarget,
}
impl PreparedGenerationRequest {
    pub(in crate::proxy) fn take_body(&mut self) -> Value {
        self.body.take()
    }
    pub(in crate::proxy) fn finish(self, final_body: Bytes) -> MaterializedRequest {
        MaterializedRequest {
            final_body,
            final_url: self.final_url,
            final_headers: self.final_headers,
            response_mode: self.response_mode,
            usage_profile: self.usage_profile,
            input_image_count: self.input_image_count,
            known_price_facts: self.known_price_facts,
            channel_target: self.channel_target,
        }
    }
}

/// OpenRouter's image schema accepts a normalized tier (`512`/`1K`/`2K`/`4K`)
/// as well as explicit pixels, and carries the tier in its own `resolution`
/// field. A tier is recorded as a request-declared tier, never converted into
/// guessed pixel dimensions, so the generic `WIDTHxHEIGHT` parser cannot
/// pre-empt a legal platform value.
fn openrouter_size_tier(value: &str) -> bool {
    matches!(value, "512" | "1K" | "2K" | "4K")
}

fn image_spec_from_request_for_channel(
    target: &ExecutionTarget,
    size: Option<&str>,
    quality: Option<&str>,
    resolution: Option<&str>,
    namespace: &str,
) -> Result<ImageSpec, ProxyError> {
    if target.provider.channel_type != cyder_domain::channel::ChannelType::Openrouter {
        return image_spec_from_request(size, quality, namespace);
    }
    let tier = match (size.filter(|value| *value != "auto"), resolution) {
        (Some(size), _) if openrouter_size_tier(size) => Some(size),
        (_, Some(resolution)) => Some(resolution),
        _ => None,
    };
    if let Some(tier) = tier {
        if !openrouter_size_tier(tier) {
            return Err(patch_validation_error(
                "/resolution",
                "image resolution tier is invalid",
            ));
        }
        let quality = quality
            .map(|value| {
                NamespacedImageSpecValue::new(namespace, value, ImageSpecSource::RequestDeclared)
                    .map_err(|_| patch_validation_error("/quality", "image quality is invalid"))
            })
            .transpose()?;
        return Ok(ImageSpec {
            width: None,
            height: None,
            resolution_tier: Some(
                NamespacedImageSpecValue::new(namespace, tier, ImageSpecSource::RequestDeclared)
                    .map_err(|_| {
                        patch_validation_error("/resolution", "image resolution tier is invalid")
                    })?,
            ),
            quality,
        });
    }
    image_spec_from_request(size, quality, namespace)
}

fn image_spec_from_request(
    size: Option<&str>,
    quality: Option<&str>,
    namespace: &str,
) -> Result<ImageSpec, ProxyError> {
    let (width, height) = match size.filter(|value| *value != "auto") {
        Some(value) => {
            let (width, height) = value.split_once('x').ok_or_else(|| {
                patch_validation_error("/size", "size must be auto or WIDTHxHEIGHT")
            })?;
            let width = width
                .parse::<u32>()
                .map_err(|_| patch_validation_error("/size", "image width is invalid"))?;
            let height = height
                .parse::<u32>()
                .map_err(|_| patch_validation_error("/size", "image height is invalid"))?;
            if width == 0 || height == 0 {
                return Err(patch_validation_error(
                    "/size",
                    "image dimensions must be positive",
                ));
            }
            (
                Some(ImageSpecValue {
                    value: width,
                    source: ImageSpecSource::RequestDeclared,
                }),
                Some(ImageSpecValue {
                    value: height,
                    source: ImageSpecSource::RequestDeclared,
                }),
            )
        }
        None => (None, None),
    };
    let quality = quality
        .map(|value| {
            NamespacedImageSpecValue::new(namespace, value, ImageSpecSource::RequestDeclared)
                .map_err(|_| patch_validation_error("/quality", "image quality is invalid"))
        })
        .transpose()?;
    Ok(ImageSpec {
        width,
        height,
        resolution_tier: None,
        quality,
    })
}

fn xai_image_spec(
    quality: Option<&str>,
    resolution: Option<&str>,
) -> Result<ImageSpec, ProxyError> {
    let declared = |field: &str, value: &str| {
        NamespacedImageSpecValue::new("xai.images", value, ImageSpecSource::RequestDeclared)
            .map_err(|_| patch_validation_error(field, "invalid xAI image specification"))
    };
    Ok(ImageSpec {
        width: None,
        height: None,
        resolution_tier: resolution
            .map(|value| declared("/resolution", value))
            .transpose()?,
        quality: quality
            .filter(|value| *value != "auto")
            .map(|value| declared("/quality", value))
            .transpose()?,
    })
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

fn images_request_materialization_error(reason: &str) -> ProxyError {
    ProxyError::gateway(
        ProxyErrorCode::InvalidRequestError,
        ExecutionStage::Materialize,
        ResponseVisibility::NotVisible,
        Some(reason.to_owned()),
        format!("Images request cannot be materialized: {reason}"),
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

#[cfg(test)]
pub(in crate::proxy) async fn materialize_generation_request(
    target: &ExecutionTarget,
    is_stream: bool,
    original_headers: &HeaderMap,
) -> Result<MaterializedRequest, ProxyError> {
    let prepared = prepare_generation_request(target, is_stream, original_headers).await?;
    let bytes = serialize_body(&prepared.body)?;
    Ok(prepared.finish(bytes))
}
pub(in crate::proxy) async fn prepare_generation_request(
    target: &ExecutionTarget,
    is_stream: bool,
    original_headers: &HeaderMap,
) -> Result<PreparedGenerationRequest, ProxyError> {
    prepare_generation_request_observed(target, is_stream, original_headers, None).await
}

pub(in crate::proxy) async fn prepare_generation_request_observed(
    target: &ExecutionTarget,
    is_stream: bool,
    original_headers: &HeaderMap,
    observer: Option<&crate::service::request_evidence::RequestEvidenceHandle>,
) -> Result<PreparedGenerationRequest, ProxyError> {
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
    let request_contract = target.channel_api.request_contract();
    apply_request_patches_with_observer(
        &mut body,
        &mut url,
        &mut headers,
        &patches,
        RequestPatchProtectionContext {
            request_contract,
            operation: RequestOperation::Conversation,
            multipart: false,
        },
        observer,
    )?;
    if let cyder_domain::channel::ChannelConfig::OpencodeGo(config) =
        &target.provider.channel_config
        && let Some(session) = &config.options.fixed_session_id
    {
        cyder_domain::channel::validate_opencode_go_fixed_session_id(session).map_err(|_| {
            patch_validation_error("options.fixed_session_id", "invalid fixed session ID")
        })?;
        let value = HeaderValue::from_str(session).map_err(|_| {
            patch_validation_error("options.fixed_session_id", "invalid fixed session ID")
        })?;
        headers.insert("x-opencode-session", value);
    }
    if matches!(
        target.provider.channel_type,
        cyder_domain::channel::ChannelType::Xai | cyder_domain::channel::ChannelType::NewApi
    ) {
        match target.channel_api.identity().api_id {
            ChannelApiId::Responses => {
                let image_tool = body
                    .get("tools")
                    .and_then(Value::as_array)
                    .is_some_and(|tools| {
                        tools.iter().any(|tool| {
                            tool.get("type").and_then(Value::as_str) == Some("image_generation")
                        })
                    });
                if image_tool && target.hosted_image_tool.is_none() {
                    return Err(patch_validation_error(
                        "/tools",
                        "an image tool requires a frozen local binding",
                    ));
                }
            }
            ChannelApiId::ChatCompletions
                if target.provider.channel_type == cyder_domain::channel::ChannelType::NewApi =>
            {
                let intent = cyder_transform::openrouter_images::classify_chat_output_intent(&body)
                    .map_err(|_| {
                        patch_validation_error("/modalities", "invalid Chat image output intent")
                    })?;
                if intent == cyder_transform::openrouter_images::ChatOutputIntent::IncludesImage
                    && !target.requires_image_resources
                {
                    return Err(patch_validation_error(
                        "/modalities",
                        "image output was not admitted before Patch",
                    ));
                }
            }
            ChannelApiId::GenerateContent
                if target.provider.channel_type == cyder_domain::channel::ChannelType::NewApi =>
            {
                let intent =
                    cyder_transform::gemini_images::classify_gemini_output_intent(&body, false)
                        .map_err(|_| {
                            patch_validation_error(
                                "/generationConfig/responseModalities",
                                "invalid Gemini image output intent",
                            )
                        })?;
                if intent == cyder_transform::gemini_images::GeminiOutputIntent::IncludesImage
                    && !target.requires_image_resources
                {
                    return Err(patch_validation_error(
                        "/generationConfig/responseModalities",
                        "image output was not admitted before Patch",
                    ));
                }
            }
            _ => {}
        }
    }
    let mut known_price_facts = Vec::new();
    if let Some(tool) = target.hosted_image_tool.as_ref() {
        if target.provider.channel_type == cyder_domain::channel::ChannelType::Xai {
            assessment
                .validate_after_patch(&body)
                .map_err(|error| patch_validation_error(error.path, error.reason))?;
        }
        let rewrite = if target.provider.channel_type == cyder_domain::channel::ChannelType::Xai {
            cyder_transform::responses_image_tool::rewrite_xai_responses_image_tool(
                &mut body,
                &tool.identity,
            )
        } else {
            cyder_transform::responses_image_tool::rewrite_responses_image_tool(
                &mut body,
                &tool.identity,
            )
        }
        .map_err(|error| {
            ProxyError::gateway(
                ProxyErrorCode::InvalidRequestError,
                ExecutionStage::Materialize,
                ResponseVisibility::NotVisible,
                Some("The hosted image tool configuration is invalid.".into()),
                format!("hosted image tool rewrite failed: {error}"),
            )
        })?;
        let tool_body = body
            .get("tools")
            .and_then(Value::as_array)
            .and_then(|tools| tools.get(rewrite.tool_ordinal))
            .ok_or_else(|| patch_validation_error("/tools", "hosted image tool is missing"))?;
        let spec = image_spec_from_request(
            tool_body.get("size").and_then(Value::as_str),
            tool_body.get("quality").and_then(Value::as_str),
            "responses.image_generation",
        )?;
        known_price_facts.push(KnownDispatchPriceFactV3 {
            component_id: 2,
            selector: PriceSelectorV2::Usage {
                key: IMAGE_OUTPUT_FINAL,
            },
            tier_basis_quantity: None,
            image_spec: Some(spec),
        });
    }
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
    let usage_profile = WireUsageProfile::for_channel_api(&target.channel_api.identity())
        .map_err(|error| usage_profile_error(error.to_string()))?;
    Ok(PreparedGenerationRequest {
        final_url: url.to_string(),
        final_headers: headers,
        body,
        response_mode: ProxyResponseMode::Conversation {
            downstream_protocol: target.downstream_protocol,
            upstream_protocol,
            native_image_output: target.requires_image_resources
                && (target.channel_api.identity().api_id == ChannelApiId::GenerateContent
                    || (matches!(
                        target.provider.channel_type,
                        cyder_domain::channel::ChannelType::NewApi
                            | cyder_domain::channel::ChannelType::Openrouter
                    ) && target.channel_api.identity().api_id
                        == ChannelApiId::ChatCompletions)),
            hosted_image_tool: target.hosted_image_tool.is_some(),
        },
        usage_profile,
        input_image_count,
        known_price_facts,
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
    let usage_profile = WireUsageProfile::for_channel_api(&target.channel_api.identity())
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
        known_price_facts: Vec::new(),
        channel_target,
    })
}

pub(in crate::proxy) async fn materialize_images_request(
    target: &ExecutionTarget,
    request: &ImagesRequest,
    attachments: &[MultipartAttachment],
    original_headers: &HeaderMap,
    max_body_size: usize,
) -> Result<MaterializedRequest, ProxyError> {
    materialize_images_request_observed(
        target,
        request,
        attachments,
        original_headers,
        max_body_size,
        None,
    )
    .await
}

pub(in crate::proxy) async fn materialize_images_request_observed(
    target: &ExecutionTarget,
    request: &ImagesRequest,
    attachments: &[MultipartAttachment],
    original_headers: &HeaderMap,
    max_body_size: usize,
    observer: Option<&crate::service::request_evidence::RequestEvidenceHandle>,
) -> Result<MaterializedRequest, ProxyError> {
    let is_stream = request.stream.unwrap_or(false);
    let channel_target = resolve_target(
        target,
        if is_stream {
            ChannelRequestMode::Stream
        } else {
            ChannelRequestMode::NonStream
        },
    )?;
    let bridge_to_gemini = matches!(
        target.provider.channel_type,
        cyder_domain::channel::ChannelType::Gemini
            | cyder_domain::channel::ChannelType::VertexAi
            | cyder_domain::channel::ChannelType::GeminiCompatible
    );
    let cliproxyapi =
        target.provider.channel_type == cyder_domain::channel::ChannelType::Cliproxyapi;
    let siliconflow =
        target.provider.channel_type == cyder_domain::channel::ChannelType::Siliconflow;
    let openrouter = target.provider.channel_type == cyder_domain::channel::ChannelType::Openrouter;
    let xai = target.provider.channel_type == cyder_domain::channel::ChannelType::Xai;
    let newapi = target.provider.channel_type == cyder_domain::channel::ChannelType::NewApi;
    if let Some(observer) = observer {
        observer.record_transform_run_fact(
            cyder_transform::TransformSideV23::Request,
            cyder_transform::TransformRunFactV23::Entered,
        );
    }
    let materialized_result = (|| {
        if !cliproxyapi
            && !siliconflow
            && !openrouter
            && !xai
            && !newapi
            && !request.extensions.is_empty()
        {
            return Err(images_request_materialization_error(
                "the selected channel does not accept image extension fields",
            ));
        }
        let materialized = if bridge_to_gemini {
            let bridged = bridge_images_request_to_gemini(
                request,
                attachments,
                &GeminiImagesBridgeProfile {
                    size_mappings: Default::default(),
                    output_format_mime: Default::default(),
                    max_materialized_body_bytes: max_body_size,
                },
            )
            .map_err(|error| images_request_materialization_error(&error.to_string()))?;
            cyder_transform::images::MaterializedImagesRequest {
                content_type: "application/json".into(),
                body: serde_json::to_vec(&bridged.body)
                    .map(Bytes::from)
                    .map_err(|error| patch_validation_error("/", &error.to_string()))?,
            }
        } else if cliproxyapi {
            materialize_cliproxyapi_images_request(request, upstream_model(target), attachments)
                .map_err(|error| images_request_materialization_error(&error.to_string()))?
        } else if siliconflow {
            materialize_siliconflow_images_request(request, upstream_model(target), attachments)
                .map_err(|error| images_request_materialization_error(&error.to_string()))?
        } else if openrouter {
            cyder_transform::openrouter_images::materialize_openrouter_images_request(
                request,
                upstream_model(target),
                attachments,
            )
            .map_err(|error| images_request_materialization_error(&error.to_string()))?
        } else if xai {
            materialize_xai_images_request(request, upstream_model(target), attachments)
                .map_err(|error| images_request_materialization_error(&error.to_string()))?
        } else if newapi {
            materialize_newapi_images_request(request, upstream_model(target), attachments)
                .map_err(|error| images_request_materialization_error(&error.to_string()))?
        } else {
            materialize_openai_images_request(request, upstream_model(target), attachments)
                .map_err(|error| images_request_materialization_error(&error.to_string()))?
        };
        Ok::<_, ProxyError>(materialized)
    })();
    let mut materialized = match materialized_result {
        Ok(materialized) => {
            if let Some(observer) = observer {
                observer.record_transform_run_fact(
                    cyder_transform::TransformSideV23::Request,
                    cyder_transform::TransformRunFactV23::ConversionCompleted,
                );
            }
            materialized
        }
        Err(error) => {
            if let Some(observer) = observer {
                let failure = cyder_transform::transform_failure(
                    cyder_domain::request_evidence::TransformFailureOrigin::TargetCapability,
                    cyder_domain::request_evidence::TransformPhase::RequestEncode,
                    cyder_domain::request_evidence::TransformSemanticUnit::RequestEnvelope,
                    cyder_domain::request_evidence::TransformReasonCode::UnsupportedContent,
                    None,
                );
                let _ = observer.record_transform_diagnostics(
                    cyder_domain::request_evidence::TransformSegmentV3::Request,
                    false,
                    &failure.summary,
                    Some(&failure),
                );
            }
            return Err(error);
        }
    };
    let mut url = channel_target.url().clone();
    let mut headers = build_headers(
        original_headers,
        DownstreamProtocol::Openai,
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
    if xai && !patches.is_empty() {
        return Err(images_request_materialization_error(
            "xAI Images does not accept request patches",
        ));
    }
    let multipart = materialized
        .content_type
        .starts_with("multipart/form-data;");
    let mut patch_body = if multipart {
        Value::Null
    } else {
        serde_json::from_slice(&materialized.body)
            .map_err(|error| patch_validation_error("/", &error.to_string()))?
    };
    apply_request_patches_with_observer(
        &mut patch_body,
        &mut url,
        &mut headers,
        &patches,
        RequestPatchProtectionContext {
            request_contract: target.channel_api.request_contract(),
            operation: match request.operation {
                cyder_transform::images::ImagesOperation::Generation => {
                    RequestOperation::ImageGeneration
                }
                cyder_transform::images::ImagesOperation::Edit => RequestOperation::ImageEdit,
            },
            multipart,
        },
        observer,
    )?;
    if !multipart {
        if cliproxyapi {
            validate_materialized_cliproxyapi_images_request(&patch_body, request.operation)
                .map_err(|error| images_request_materialization_error(&error.to_string()))?;
        } else if siliconflow {
            validate_materialized_siliconflow_request(&patch_body, request.operation)
                .map_err(|error| images_request_materialization_error(&error.to_string()))?;
        } else if openrouter {
            cyder_transform::openrouter_images::validate_materialized_openrouter_images_request(
                &patch_body,
                request.operation,
            )
            .map_err(|error| images_request_materialization_error(&error.to_string()))?;
        } else if newapi {
            cyder_transform::newapi_images::validate_materialized_newapi_images_request(
                &patch_body,
                request.operation,
            )
            .map_err(|error| images_request_materialization_error(&error.to_string()))?;
        }
        materialized.body = serde_json::to_vec(&patch_body)
            .map(Bytes::from)
            .map_err(|error| patch_validation_error("/", &error.to_string()))?;
    }
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_str(&materialized.content_type).map_err(|error| {
            ProxyError::gateway(
                ProxyErrorCode::ProviderConfigurationError,
                ExecutionStage::Materialize,
                ResponseVisibility::NotVisible,
                None,
                format!("invalid materialized Images content type: {error}"),
            )
        })?,
    );
    apply_upstream_accept_encoding(&mut headers, is_stream);
    let usage_profile = WireUsageProfile::for_channel_api(&target.channel_api.identity())
        .map_err(|error| usage_profile_error(error.to_string()))?;
    if materialized.body.len() > max_body_size {
        return Err(ProxyError::gateway(
            ProxyErrorCode::RequestBodyTooLargeError,
            ExecutionStage::Materialize,
            ResponseVisibility::NotVisible,
            Some("The final upstream request is too large.".to_string()),
            "materialized Images request exceeds max_body_size",
        ));
    }
    let namespace = if bridge_to_gemini {
        "gemini.images"
    } else if siliconflow {
        "siliconflow.images"
    } else if openrouter {
        "openrouter"
    } else if xai {
        "xai.images"
    } else if newapi {
        "newapi.images"
    } else {
        "openai.images"
    };
    let (patched_size, patched_quality) = if !bridge_to_gemini && !multipart {
        if siliconflow {
            (patch_body.get("image_size").and_then(Value::as_str), None)
        } else {
            (
                patch_body.get("size").and_then(Value::as_str),
                patch_body.get("quality").and_then(Value::as_str),
            )
        }
    } else {
        (request.size.as_deref(), request.quality.as_deref())
    };
    let patched_resolution = patch_body.get("resolution").and_then(Value::as_str);
    let image_spec = if xai {
        xai_image_spec(
            request.quality.as_deref(),
            request.extensions.get("resolution").and_then(Value::as_str),
        )?
    } else {
        image_spec_from_request_for_channel(
            target,
            patched_size,
            patched_quality,
            patched_resolution,
            namespace,
        )?
    };
    Ok(MaterializedRequest {
        final_url: url.to_string(),
        final_headers: headers,
        final_body: materialized.body,
        response_mode: ProxyResponseMode::Images {
            operation: request.operation,
            upstream_protocol: channel_target.upstream_protocol(),
            is_stream,
            bridge_to_gemini,
            cliproxyapi,
            siliconflow,
            openrouter,
            xai,
            newapi,
        },
        usage_profile,
        input_image_count: i64::try_from(request.images.len()).unwrap_or(i64::MAX),
        known_price_facts: vec![KnownDispatchPriceFactV3 {
            component_id: 1,
            selector: PriceSelectorV2::Usage {
                key: IMAGE_OUTPUT_FINAL,
            },
            // The image count does not establish the V4 input-token total.
            tier_basis_quantity: None,
            image_spec: Some(image_spec),
        }],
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
