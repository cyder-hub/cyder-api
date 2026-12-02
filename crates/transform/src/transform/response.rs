use crate::wire_usage::{WireDetail, WireMeter, WireUsageObservation, WireUsageProfile, WireValue};
use cyder_domain::channel::{ChannelApiIdentity, ChannelType};
use serde_json::Value;

use super::adapter::{downstream_adapter_for, upstream_adapter_for};
use super::diagnostics::{
    capture_transform_diagnostics, merge_transform_summaries, record_captured_transform_fact,
    transform_failure, transform_success,
};
use super::{
    TransformAction, TransformDiagnosticCollector, TransformDiagnosticFact, TransformFailure,
    TransformFailureOrigin, TransformOutcomeKind, TransformOutcomeSummary, TransformPhase,
    TransformReasonCode, TransformResult, TransformSafeSummary, TransformSemanticUnit,
    TransformSuccess,
};
use crate::wire_usage::WireIssueReason;
use cyder_domain::enums::{DownstreamProtocol, UpstreamProtocol};

#[derive(Debug, Clone)]
pub struct ResponseTransformValue {
    pub value: Value,
    pub projection_usage: Option<super::unified::UnifiedUsage>,
    pub application_outcome: ResponseApplicationOutcome,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ResponseApplicationOutcome {
    #[default]
    Success,
    Failed,
    Indeterminate,
}

/// Counts image outputs from a fully materialized upstream response without
/// coupling content evidence to the provider's independent Usage object.
pub fn materialized_response_output_image_count(
    data: &Value,
    upstream_protocol: UpstreamProtocol,
) -> Option<i64> {
    let count = match upstream_protocol {
        UpstreamProtocol::Openai => count_openai_response_images(data)?,
        UpstreamProtocol::Responses => count_responses_response_images(data)?,
        UpstreamProtocol::Anthropic => {
            data.get("content")?.as_array()?;
            0
        }
        UpstreamProtocol::Gemini => count_gemini_response_images(data)?,
    };
    i64::try_from(count).ok()
}

fn count_openai_response_images(data: &Value) -> Option<usize> {
    let mut count = 0_usize;
    for choice in data.get("choices")?.as_array()? {
        let message = choice.get("message")?.as_object()?;
        // The platform's own chat image carrier is a peer of `content`.
        if let Some(images) = message.get("images") {
            for part in images.as_array()? {
                let valid_url = part
                    .get("image_url")
                    .and_then(|image| image.get("url"))
                    .and_then(Value::as_str)
                    .is_some_and(|url| !url.is_empty());
                if !valid_url {
                    return None;
                }
                count = count.checked_add(1)?;
            }
        }
        let Some(content) = message.get("content") else {
            continue;
        };
        let Some(parts) = content.as_array() else {
            if content.is_string() || content.is_null() {
                continue;
            }
            return None;
        };
        for part in parts {
            if part.get("type").and_then(Value::as_str) == Some("image_url") {
                let valid_url = part
                    .get("image_url")?
                    .get("url")?
                    .as_str()
                    .is_some_and(|url| !url.is_empty());
                if !valid_url {
                    return None;
                }
                count = count.checked_add(1)?;
            }
        }
    }
    Some(count)
}

fn count_responses_response_images(data: &Value) -> Option<usize> {
    let mut count = 0_usize;
    for item in data.get("output")?.as_array()? {
        if item.get("type").and_then(Value::as_str) == Some("image_generation_call") {
            if item
                .get("result")
                .and_then(Value::as_str)
                .is_some_and(|result| !result.is_empty())
            {
                count = count.checked_add(1)?;
            }
            continue;
        }
    }
    Some(count)
}

pub(in crate::transform) fn materialized_responses_stream_terminal_output_image_count(
    data: &str,
) -> Option<i64> {
    let frame = serde_json::from_str::<Value>(data).ok()?;
    if !matches!(
        frame.get("type").and_then(Value::as_str),
        Some("response.completed" | "response.incomplete" | "response.failed")
    ) {
        return None;
    }
    materialized_response_output_image_count(frame.get("response")?, UpstreamProtocol::Responses)
}

fn count_gemini_response_images(data: &Value) -> Option<usize> {
    let mut count = 0_usize;
    let candidates = match data.get("candidates") {
        Some(candidates) => candidates.as_array()?,
        None if data.get("promptFeedback").is_some() || data.get("prompt_feedback").is_some() => {
            return Some(0);
        }
        None => return None,
    };
    for candidate in candidates {
        let Some(content) = candidate.get("content") else {
            continue;
        };
        for part in content.get("parts")?.as_array()? {
            for key in ["inlineData", "inline_data", "fileData", "file_data"] {
                let Some(blob) = part.get(key) else {
                    continue;
                };
                let mime_type = blob
                    .get("mimeType")
                    .or_else(|| blob.get("mime_type"))?
                    .as_str()?;
                if mime_type.starts_with("image/") {
                    count = count.checked_add(1)?;
                }
            }
        }
    }
    Some(count)
}

pub(in crate::transform) fn transform_result(
    context: &crate::TransformContext,
    data: Value,
    upstream_protocol: UpstreamProtocol,
    downstream_protocol: DownstreamProtocol,
) -> TransformResult<(Value, Option<super::unified::UnifiedUsage>)> {
    transform_result_with_public_model_identity(
        context,
        data,
        upstream_protocol,
        downstream_protocol,
        None,
    )
}

pub(in crate::transform) fn transform_result_with_public_model_identity(
    context: &crate::TransformContext,
    data: Value,
    upstream_protocol: UpstreamProtocol,
    downstream_protocol: DownstreamProtocol,
    public_model_identity: Option<&str>,
) -> TransformResult<(Value, Option<super::unified::UnifiedUsage>)> {
    transform_result_with_usage_and_public_model_identity(
        context,
        data,
        upstream_protocol,
        downstream_protocol,
        public_model_identity,
    )
    .map(|success| TransformSuccess {
        value: (success.value.value, success.value.projection_usage),
        summary: success.summary,
    })
}

pub(in crate::transform) fn transform_result_with_usage(
    context: &crate::TransformContext,
    data: Value,
    upstream_protocol: UpstreamProtocol,
    downstream_protocol: DownstreamProtocol,
) -> TransformResult<ResponseTransformValue> {
    transform_result_with_usage_and_public_model_identity(
        context,
        data,
        upstream_protocol,
        downstream_protocol,
        None,
    )
}

pub(in crate::transform) fn transform_result_with_usage_and_public_model_identity(
    context: &crate::TransformContext,
    data: Value,
    upstream_protocol: UpstreamProtocol,
    downstream_protocol: DownstreamProtocol,
    public_model_identity: Option<&str>,
) -> TransformResult<ResponseTransformValue> {
    transform_result_with_usage_profile(
        context,
        data,
        upstream_protocol,
        downstream_protocol,
        public_model_identity,
        None,
        None,
    )
}

pub(in crate::transform) fn transform_result_for_channel_api(
    context: &crate::TransformContext,
    data: Value,
    channel_api: &ChannelApiIdentity,
    downstream_protocol: DownstreamProtocol,
    public_model_identity: Option<&str>,
) -> TransformResult<ResponseTransformValue> {
    transform_result_for_channel_api_with_observation(
        context,
        data,
        channel_api,
        downstream_protocol,
        public_model_identity,
        None,
    )
}

pub(in crate::transform) fn transform_result_for_channel_api_bytes(
    context: &crate::TransformContext,
    raw: &[u8],
    channel_api: &ChannelApiIdentity,
    downstream_protocol: DownstreamProtocol,
    public_model_identity: Option<&str>,
) -> TransformResult<ResponseTransformValue> {
    let content_raw = if channel_api.channel_type == ChannelType::Clinepass {
        super::clinepass_response::unwrap_bytes(raw)?
    } else {
        raw
    };
    let observed = super::channel_usage::observe_channel_generation_usage_bytes(
        content_raw,
        channel_api,
        true,
    )
    .map_err(|_| invalid_channel_response_identity())?;
    let data = serde_json::from_slice(raw).map_err(|_| {
        transform_failure(
            TransformFailureOrigin::UpstreamPayload,
            TransformPhase::ResponseDecode,
            TransformSemanticUnit::ResponseEnvelope,
            TransformReasonCode::SourceDecodeFailed,
            Some(TransformSafeSummary::from_bytes(raw)),
        )
    })?;
    transform_result_for_channel_api_with_observation(
        context,
        data,
        channel_api,
        downstream_protocol,
        public_model_identity,
        observed.as_ref(),
    )
}

fn transform_result_for_channel_api_with_observation(
    context: &crate::TransformContext,
    data: Value,
    channel_api: &ChannelApiIdentity,
    downstream_protocol: DownstreamProtocol,
    public_model_identity: Option<&str>,
    source_usage: Option<&WireUsageObservation>,
) -> TransformResult<ResponseTransformValue> {
    let api = channel_api
        .definition()
        .map_err(|_| invalid_channel_response_identity())?;
    WireUsageProfile::for_channel_api(channel_api)
        .map_err(|_| invalid_channel_response_identity())?;
    if !api.implements_operation(cyder_domain::enums::RequestOperation::Conversation) {
        return Err(invalid_channel_response_identity());
    }
    let mut data = if channel_api.channel_type == ChannelType::Clinepass {
        super::clinepass_response::unwrap_value(data)?
    } else {
        data
    };
    if (channel_api.channel_type == ChannelType::Clinepass
        || channel_api.channel_type == ChannelType::OllamaCloud
            && api.request_contract.wire_protocol() == UpstreamProtocol::Openai)
        && downstream_protocol != DownstreamProtocol::Openai
    {
        super::chat_reasoning::prepare_content(&mut data, true)?;
    }
    if channel_api.channel_type == ChannelType::Deepseek
        && api.request_contract.wire_protocol() == UpstreamProtocol::Responses
    {
        if let Some(items) = data.get("output").and_then(Value::as_array) {
            let mut ids = std::collections::BTreeSet::new();
            for item in items
                .iter()
                .filter(|item| item["type"] == "custom_tool_call")
            {
                let valid = item
                    .get("call_id")
                    .and_then(Value::as_str)
                    .is_some_and(|id| !id.is_empty() && ids.insert(id))
                    && item["name"] == "apply_patch"
                    && item.get("input").is_some_and(Value::is_string)
                    && item
                        .get("id")
                        .is_none_or(|id| id.as_str().is_some_and(|id| !id.is_empty()));
                if !valid {
                    return Err(transform_failure(
                        TransformFailureOrigin::UpstreamPayload,
                        TransformPhase::ResponseDecode,
                        TransformSemanticUnit::ToolCall,
                        TransformReasonCode::InvalidProtocolShape,
                        None,
                    ));
                }
                if downstream_protocol != DownstreamProtocol::Responses {
                    return Err(transform_failure(
                        TransformFailureOrigin::TargetCapability,
                        TransformPhase::ResponseEncode,
                        TransformSemanticUnit::ToolCall,
                        TransformReasonCode::UnsupportedContent,
                        None,
                    ));
                }
            }
        }
    }
    transform_result_with_usage_profile(
        context,
        data,
        api.request_contract.wire_protocol(),
        downstream_protocol,
        public_model_identity,
        Some(channel_api),
        source_usage,
    )
}

fn invalid_channel_response_identity() -> TransformFailure {
    transform_failure(
        TransformFailureOrigin::TargetCapability,
        TransformPhase::ResponseDecode,
        TransformSemanticUnit::ResponseEnvelope,
        TransformReasonCode::UnsupportedContent,
        None,
    )
}

fn transform_result_with_usage_profile(
    context: &crate::TransformContext,
    data: Value,
    upstream_protocol: UpstreamProtocol,
    downstream_protocol: DownstreamProtocol,
    public_model_identity: Option<&str>,
    channel_api: Option<&ChannelApiIdentity>,
    source_usage: Option<&WireUsageObservation>,
) -> TransformResult<ResponseTransformValue> {
    let is_deepseek =
        channel_api.is_some_and(|identity| identity.channel_type == ChannelType::Deepseek);
    let observes_platform_error = channel_api.is_some_and(|identity| {
        matches!(
            identity.channel_type,
            ChannelType::Deepseek
                | ChannelType::Openrouter
                | ChannelType::OpencodeZen
                | ChannelType::OpencodeGo
                | ChannelType::CommandCode
                | ChannelType::OllamaCloud
        )
    });
    let has_platform_error = data.get("error").is_some_and(|error| !error.is_null())
        || data.get("type").and_then(Value::as_str) == Some("error")
        || data
            .get("choices")
            .and_then(Value::as_array)
            .is_some_and(|choices| {
                choices
                    .iter()
                    .any(|choice| choice["finish_reason"] == "error")
            });
    let mut application_outcome = if observes_platform_error && has_platform_error {
        if !super::protocols_share_wire_format(downstream_protocol, upstream_protocol) {
            return Err(transform_failure(
                TransformFailureOrigin::UpstreamPayload,
                TransformPhase::ResponseObserve,
                TransformSemanticUnit::Lifecycle,
                TransformReasonCode::UpstreamApplicationFailed,
                None,
            ));
        }
        ResponseApplicationOutcome::Failed
    } else {
        let outcome_target = if is_deepseek && upstream_protocol == UpstreamProtocol::Anthropic {
            DownstreamProtocol::Openai
        } else {
            downstream_protocol
        };
        observe_application_outcome(&data, upstream_protocol, outcome_target)?
    };

    if super::protocols_share_wire_format(downstream_protocol, upstream_protocol) {
        let source_usage_present = wire_usage_present(&data, upstream_protocol);
        let source_usage_issue =
            strict_channel_usage_issue(&data, upstream_protocol, channel_api, source_usage);
        let observation = decode_channel_response(
            data.clone(),
            context,
            upstream_protocol,
            channel_api,
            source_usage,
        );
        let (projection_usage, observation_summary) = match observation {
            Ok(mut decoded) => {
                decoded.summary.retain_response_observation();
                let projection_summary = usage_projection_omission_summary(
                    source_usage_present && decoded.value.usage.is_none(),
                    source_usage_issue,
                    TransformAction::PassThrough,
                );
                (
                    decoded.value.usage,
                    merge_transform_summaries([decoded.summary, projection_summary]),
                )
            }
            Err(failure) => {
                if channel_api.is_some_and(|identity| {
                    matches!(
                        identity.channel_type,
                        ChannelType::Deepseek | ChannelType::Clinepass
                    )
                }) && application_outcome == ResponseApplicationOutcome::Success
                {
                    return Err(failure);
                }
                if upstream_protocol == UpstreamProtocol::Gemini
                    && application_outcome == ResponseApplicationOutcome::Success
                {
                    application_outcome = if failure.semantic_unit == TransformSemanticUnit::Usage {
                        ResponseApplicationOutcome::Success
                    } else {
                        ResponseApplicationOutcome::Indeterminate
                    };
                }
                let mut collector = TransformDiagnosticCollector::default();
                collector.record(TransformDiagnosticFact {
                    sequence: 0,
                    phase: TransformPhase::ResponseObserve,
                    semantic_unit: TransformSemanticUnit::ResponseEnvelope,
                    outcome: TransformOutcomeKind::ObservationDegraded,
                    action: TransformAction::PassThrough,
                    reason_code: TransformReasonCode::ObservationParseFailed,
                    safe_summary: failure
                        .summary
                        .facts
                        .first()
                        .and_then(|fact| fact.safe_summary.clone()),
                });
                (None, collector.into_summary())
            }
        };
        let mut public_value = data;
        super::public_identity::apply_to_same_wire_response(
            &mut public_value,
            downstream_protocol,
            application_outcome,
            public_model_identity,
        );
        let passthrough = transform_success(
            ResponseTransformValue {
                value: public_value,
                projection_usage,
                application_outcome,
            },
            TransformPhase::ResponseObserve,
            TransformSemanticUnit::ResponseEnvelope,
            TransformOutcomeKind::Passthrough,
            TransformAction::PassThrough,
            TransformReasonCode::SameWirePassthrough,
        );
        return Ok(TransformSuccess {
            value: passthrough.value,
            summary: merge_transform_summaries([observation_summary, passthrough.summary]),
        });
    }

    let (result, policy_summary) = capture_transform_diagnostics(|| {
        transform_result_with_usage_inner(
            context,
            data,
            upstream_protocol,
            downstream_protocol,
            application_outcome,
            public_model_identity,
            channel_api,
            source_usage,
        )
    });

    if let Some(rejection) = explicit_rejection(&policy_summary) {
        let result_summary = match &result {
            Ok(success) => success.summary.clone(),
            Err(failure) => failure.summary.clone(),
        };
        return Err(TransformFailure {
            request_validation: None,
            origin: TransformFailureOrigin::TargetCapability,
            phase: rejection.phase,
            semantic_unit: rejection.semantic_unit,
            reason_code: rejection.reason_code,
            summary: merge_transform_summaries([policy_summary, result_summary]),
        });
    }

    match result {
        Ok(mut success) => {
            success.summary = merge_transform_summaries([policy_summary, success.summary]);
            success.summary.record_run_fact(
                crate::TransformSide::Response,
                crate::TransformRunFact::ConversionCompleted,
            );
            Ok(success)
        }
        Err(mut failure) => {
            failure.summary = merge_transform_summaries([policy_summary, failure.summary]);
            Err(failure)
        }
    }
}

fn explicit_rejection(summary: &TransformOutcomeSummary) -> Option<TransformDiagnosticFact> {
    summary
        .control_fact()
        .filter(|fact| fact.action == TransformAction::Reject)
        .cloned()
}

fn transform_result_with_usage_inner(
    context: &crate::TransformContext,
    data: Value,
    upstream_protocol: UpstreamProtocol,
    downstream_protocol: DownstreamProtocol,
    application_outcome: ResponseApplicationOutcome,
    public_model_identity: Option<&str>,
    channel_api: Option<&ChannelApiIdentity>,
    source_usage: Option<&WireUsageObservation>,
) -> TransformResult<ResponseTransformValue> {
    if channel_api.is_some_and(|identity| identity.channel_type == ChannelType::Deepseek)
        && upstream_protocol == UpstreamProtocol::Anthropic
        && downstream_protocol != DownstreamProtocol::Anthropic
        && has_deepseek_anthropic_server_tool_content(&data)
    {
        return Err(transform_failure(
            TransformFailureOrigin::TargetCapability,
            TransformPhase::ResponseEncode,
            TransformSemanticUnit::ToolResult,
            TransformReasonCode::UnsupportedContent,
            None,
        ));
    }
    if channel_api.is_some_and(|identity| identity.channel_type == ChannelType::Deepseek)
        && upstream_protocol == UpstreamProtocol::Anthropic
        && downstream_protocol != DownstreamProtocol::Anthropic
        && data
            .get("content")
            .and_then(Value::as_array)
            .is_some_and(|blocks| {
                blocks.iter().any(|block| {
                    block["type"] == "thinking"
                        && block.get("signature").is_some_and(|signature| {
                            !signature.is_null() && signature.as_str() != Some("")
                        })
                })
            })
    {
        return Err(transform_failure(
            TransformFailureOrigin::TargetCapability,
            TransformPhase::ResponseEncode,
            TransformSemanticUnit::ReasoningContent,
            TransformReasonCode::UnsupportedReasoning,
            None,
        ));
    }
    if channel_api.is_some_and(|identity| identity.channel_type == ChannelType::Deepseek)
        && upstream_protocol == UpstreamProtocol::Responses
        && data
            .get("output")
            .and_then(Value::as_array)
            .is_some_and(|items| {
                items.iter().any(|item| {
                    item["type"] == "reasoning"
                        && item
                            .get("encrypted_content")
                            .is_some_and(|value| !value.is_null() && value.as_str() != Some(""))
                })
            })
    {
        return Err(transform_failure(
            TransformFailureOrigin::TargetCapability,
            TransformPhase::ResponseEncode,
            TransformSemanticUnit::ReasoningContent,
            TransformReasonCode::UnsupportedReasoning,
            None,
        ));
    }
    let source_usage_present = wire_usage_present(&data, upstream_protocol);
    let source_usage_issue =
        strict_channel_usage_issue(&data, upstream_protocol, channel_api, source_usage);
    if upstream_protocol == UpstreamProtocol::Anthropic
        && downstream_protocol != DownstreamProtocol::Anthropic
    {
        for _ in data
            .get("content")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|block| {
                block.get("type").and_then(Value::as_str) == Some("thinking")
                    && block
                        .get("signature")
                        .is_some_and(|signature| !signature.is_null())
            })
        {
            record_captured_transform_fact(TransformDiagnosticFact {
                sequence: 0,
                phase: TransformPhase::ResponseDecode,
                semantic_unit: TransformSemanticUnit::ReasoningContent,
                outcome: TransformOutcomeKind::ControlledLossMinor,
                action: TransformAction::Drop,
                reason_code: TransformReasonCode::UnsupportedReasoning,
                safe_summary: None,
            });
        }
    }
    let target_adapter = downstream_adapter_for(downstream_protocol);
    let mut decoded =
        decode_channel_response(data, context, upstream_protocol, channel_api, source_usage)?;
    super::public_identity::apply_to_unified_response(
        &mut decoded.value,
        downstream_protocol,
        application_outcome,
        public_model_identity,
    );
    let projection_usage = decoded.value.usage.clone();
    let projection_summary = usage_projection_omission_summary(
        source_usage_present && projection_usage.is_none(),
        source_usage_issue,
        TransformAction::Drop,
    );

    match (target_adapter.response.encode)(decoded.value, context) {
        Ok(encoded) => Ok(TransformSuccess {
            value: ResponseTransformValue {
                value: encoded.value,
                projection_usage,
                application_outcome,
            },
            summary: merge_transform_summaries([
                decoded.summary,
                projection_summary,
                encoded.summary,
            ]),
        }),
        Err(mut failure) => {
            failure.summary =
                merge_transform_summaries([decoded.summary, projection_summary, failure.summary]);
            Err(failure)
        }
    }
}

fn wire_usage_present(data: &Value, protocol: UpstreamProtocol) -> bool {
    let usage = match protocol {
        UpstreamProtocol::Openai | UpstreamProtocol::Responses | UpstreamProtocol::Anthropic => {
            data.get("usage")
        }
        UpstreamProtocol::Gemini => data.get("usageMetadata"),
    };
    usage.is_some_and(|usage| !usage.is_null())
}

fn usage_projection_omission_summary(
    omitted: bool,
    issue: Option<WireIssueReason>,
    action: TransformAction,
) -> TransformOutcomeSummary {
    if !omitted {
        return TransformOutcomeSummary::default();
    }
    let reason_code = issue
        .map(transform_reason_for_usage_issue)
        .unwrap_or(TransformReasonCode::UsageOverflow);
    let mut collector = TransformDiagnosticCollector::default();
    collector.record(TransformDiagnosticFact {
        sequence: 0,
        phase: TransformPhase::ResponseDecode,
        semantic_unit: TransformSemanticUnit::Usage,
        outcome: TransformOutcomeKind::ObservationDegraded,
        action,
        reason_code,
        safe_summary: None,
    });
    collector.into_summary()
}

fn strict_channel_usage_issue(
    data: &Value,
    protocol: UpstreamProtocol,
    channel_api: Option<&ChannelApiIdentity>,
    source_usage: Option<&WireUsageObservation>,
) -> Option<WireIssueReason> {
    let Some(channel_api) = channel_api.filter(|identity| {
        matches!(
            identity.channel_type,
            ChannelType::Deepseek | ChannelType::Clinepass
        )
    }) else {
        return strict_usage_issue(data, protocol);
    };
    if let Some(observation) = source_usage {
        if let Some(issue) = observation.issues().first() {
            return Some(issue.reason);
        }
    }
    if wire_usage_projection_overflows(data, protocol) {
        return Some(WireIssueReason::ArithmeticOverflow);
    }
    let profile = WireUsageProfile::for_channel_api(channel_api).ok()?;
    let observation = super::channel_usage::observe_declared_usage(profile, data, true).ok()??;
    observation.issues().first().map(|issue| issue.reason)
}

pub(in crate::transform) fn project_channel_usage(
    observation: &WireUsageObservation,
) -> Option<super::unified::UnifiedUsage> {
    let known = |meter| match observation.meters().get(meter) {
        WireValue::Known { quantity, .. } => u32::try_from(quantity.get()).ok(),
        _ => None,
    };
    let uncached = known(WireMeter::TokenUncachedInput)?;
    let cached = known(WireMeter::TokenCacheRead)?;
    let input_tokens = uncached.checked_add(cached)?;
    let output_tokens = known(WireMeter::TokenOutput)?;
    let reasoning_tokens = match observation.details().get(WireDetail::ReasoningOutputTokens) {
        WireValue::Known { quantity, .. } => Some(u32::try_from(quantity.get()).ok()?),
        _ => None,
    };
    Some(super::unified::UnifiedUsage {
        input_tokens,
        output_tokens,
        total_tokens: input_tokens.checked_add(output_tokens)?,
        cached_tokens: Some(cached),
        reasoning_tokens,
        ..Default::default()
    })
}

fn decode_channel_response(
    mut data: Value,
    context: &crate::TransformContext,
    protocol: UpstreamProtocol,
    channel_api: Option<&ChannelApiIdentity>,
    source_usage: Option<&WireUsageObservation>,
) -> TransformResult<super::unified::UnifiedResponse> {
    let adapter = upstream_adapter_for(protocol);
    let Some(channel_api) = channel_api.filter(|identity| {
        matches!(
            identity.channel_type,
            ChannelType::Deepseek | ChannelType::Clinepass
        )
    }) else {
        return (adapter.response.decode)(data, context);
    };
    if channel_api.channel_type == ChannelType::Clinepass {
        super::chat_reasoning::prepare_content(&mut data, false)?;
    }
    if channel_api.channel_type == ChannelType::Deepseek
        && protocol == UpstreamProtocol::Anthropic
        && let Some(content) = data.get_mut("content").and_then(Value::as_array_mut)
    {
        let original_len = content.len();
        content.retain(|block| {
            !matches!(
                block.get("type").and_then(Value::as_str),
                Some("server_tool_use" | "web_search_tool_result")
            )
        });
        if content.len() != original_len {
            // The native same-wire body remains byte-transparent. Only the
            // shared observation IR omits server-tool blocks it cannot model.
            record_captured_transform_fact(TransformDiagnosticFact {
                sequence: 0,
                phase: TransformPhase::ResponseObserve,
                semantic_unit: TransformSemanticUnit::ToolResult,
                outcome: TransformOutcomeKind::ObservationDegraded,
                action: TransformAction::PassThrough,
                reason_code: TransformReasonCode::UnknownSemanticUnit,
                safe_summary: None,
            });
        }
    }
    let profile = WireUsageProfile::for_channel_api(channel_api)
        .map_err(|_| invalid_channel_response_identity())?;
    let observed = if let Some(observation) = source_usage {
        if observation.profile() != profile {
            return Err(invalid_channel_response_identity());
        }
        Some(observation.clone())
    } else {
        super::channel_usage::observe_declared_usage(profile, &data, true).map_err(|_| {
            transform_failure(
                TransformFailureOrigin::UpstreamPayload,
                TransformPhase::ResponseObserve,
                TransformSemanticUnit::Usage,
                TransformReasonCode::UsageComponentConflict,
                None,
            )
        })?
    };
    let projected = observed.as_ref().and_then(project_channel_usage);
    // Decode content independently of missing/malformed Usage. Original bytes and
    // the original native response remain owned by the transport/same-wire path.
    if let Some(object) = data.as_object_mut() {
        object.remove("usage");
    }
    if protocol == UpstreamProtocol::Responses
        && let Some(items) = data.get_mut("output").and_then(Value::as_array_mut)
    {
        // Native custom calls are validated by the channel adapter and remain
        // in the actual passthrough body. The shared IR has no raw-input call.
        items.retain(|item| item["type"] != "custom_tool_call");
        for item in items {
            if item["type"] == "reasoning"
                && let Some(object) = item.as_object_mut()
            {
                object
                    .entry("summary")
                    .or_insert_with(|| serde_json::json!([]));
            }
        }
    }
    let mut decoded = (adapter.response.decode)(data, context)?;
    decoded.value.usage = projected;
    Ok(decoded)
}

fn has_deepseek_anthropic_server_tool_content(data: &Value) -> bool {
    data.get("content")
        .and_then(Value::as_array)
        .is_some_and(|content| {
            content.iter().any(|block| {
                matches!(
                    block.get("type").and_then(Value::as_str),
                    Some("server_tool_use" | "web_search_tool_result")
                )
            })
        })
}

fn strict_usage_issue(data: &Value, protocol: UpstreamProtocol) -> Option<WireIssueReason> {
    if wire_usage_projection_overflows(data, protocol) {
        return Some(WireIssueReason::ArithmeticOverflow);
    }
    let observation = match protocol {
        UpstreamProtocol::Openai => {
            super::providers::openai::observe_openai_response_usage(data, true).ok()?
        }
        UpstreamProtocol::Responses => {
            super::providers::responses::observe_responses_usage(data, true).ok()?
        }
        UpstreamProtocol::Gemini => {
            super::providers::gemini::observe_gemini_usage(data, true).ok()?
        }
        UpstreamProtocol::Anthropic => {
            let bytes = serde_json::to_vec(data).ok()?;
            super::providers::anthropic::observe_anthropic_response_usage_bytes(&bytes, true)
                .ok()?
        }
    }?;
    [
        WireIssueReason::ArithmeticOverflow,
        WireIssueReason::ComponentConflict,
        WireIssueReason::MalformedValue,
        WireIssueReason::ExpectedFieldMissing,
        WireIssueReason::SnapshotRegression,
        WireIssueReason::TerminalUsageNotObserved,
    ]
    .into_iter()
    .find(|reason| {
        observation
            .issues()
            .iter()
            .any(|issue| issue.reason == *reason)
    })
}

fn wire_usage_projection_overflows(data: &Value, protocol: UpstreamProtocol) -> bool {
    let exceeds_u32 = |value: Option<&Value>| {
        value
            .and_then(Value::as_u64)
            .is_some_and(|quantity| quantity > u64::from(u32::MAX))
    };
    match protocol {
        UpstreamProtocol::Openai => data.get("usage").is_some_and(|usage| {
            ["prompt_tokens", "completion_tokens", "total_tokens"]
                .into_iter()
                .any(|field| exceeds_u32(usage.get(field)))
        }),
        UpstreamProtocol::Responses => data.get("usage").is_some_and(|usage| {
            ["input_tokens", "output_tokens", "total_tokens"]
                .into_iter()
                .any(|field| exceeds_u32(usage.get(field)))
        }),
        UpstreamProtocol::Anthropic => data.get("usage").is_some_and(|usage| {
            let quantities = [
                "input_tokens",
                "output_tokens",
                "cache_read_input_tokens",
                "cache_creation_input_tokens",
            ]
            .map(|field| usage.get(field).and_then(Value::as_u64));
            quantities
                .into_iter()
                .flatten()
                .try_fold(0_u64, u64::checked_add)
                .is_none_or(|total| total > u64::from(u32::MAX))
        }),
        UpstreamProtocol::Gemini => data.get("usageMetadata").is_some_and(|usage| {
            let fields = [
                "promptTokenCount",
                "candidatesTokenCount",
                "cachedContentTokenCount",
                "thoughtsTokenCount",
                "toolUsePromptTokenCount",
                "totalTokenCount",
            ];
            let component_total = [
                "promptTokenCount",
                "candidatesTokenCount",
                "thoughtsTokenCount",
                "toolUsePromptTokenCount",
            ]
            .into_iter()
            .map(|field| usage.get(field).and_then(Value::as_u64).unwrap_or(0))
            .try_fold(0_u64, u64::checked_add);
            fields
                .into_iter()
                .any(|field| exceeds_u32(usage.get(field)))
                || component_total.is_none_or(|total| total > u64::from(u32::MAX))
        }),
    }
}

const fn transform_reason_for_usage_issue(reason: WireIssueReason) -> TransformReasonCode {
    match reason {
        WireIssueReason::ArithmeticOverflow => TransformReasonCode::UsageOverflow,
        WireIssueReason::ComponentConflict => TransformReasonCode::UsageComponentConflict,
        WireIssueReason::ExpectedFieldMissing => TransformReasonCode::UpstreamUsageMissing,
        WireIssueReason::MalformedValue
        | WireIssueReason::SnapshotRegression
        | WireIssueReason::TerminalUsageNotObserved => TransformReasonCode::ObservationParseFailed,
    }
}

fn observe_application_outcome(
    data: &Value,
    upstream_protocol: UpstreamProtocol,
    downstream_protocol: DownstreamProtocol,
) -> Result<ResponseApplicationOutcome, TransformFailure> {
    let fail = |reason_code| {
        transform_failure(
            TransformFailureOrigin::UpstreamPayload,
            TransformPhase::ResponseObserve,
            TransformSemanticUnit::Lifecycle,
            reason_code,
            Some(TransformSafeSummary::from_json(data)),
        )
    };

    if upstream_protocol == UpstreamProtocol::Gemini {
        let classification = super::providers::gemini::classify_gemini_terminal(data);
        return match classification.kind {
            super::providers::gemini::GeminiTerminalKind::Stop
            | super::providers::gemini::GeminiTerminalKind::MaxTokens
            | super::providers::gemini::GeminiTerminalKind::Safety
            | super::providers::gemini::GeminiTerminalKind::PromptBlock => {
                Ok(ResponseApplicationOutcome::Success)
            }
            super::providers::gemini::GeminiTerminalKind::ApplicationFailure
                if downstream_protocol == DownstreamProtocol::Gemini =>
            {
                Ok(ResponseApplicationOutcome::Failed)
            }
            super::providers::gemini::GeminiTerminalKind::ApplicationFailure => {
                Err(fail(TransformReasonCode::UpstreamApplicationFailed))
            }
            super::providers::gemini::GeminiTerminalKind::ObservationDegraded
                if downstream_protocol == DownstreamProtocol::Gemini =>
            {
                Ok(ResponseApplicationOutcome::Indeterminate)
            }
            super::providers::gemini::GeminiTerminalKind::ObservationDegraded => Err(fail(
                classification
                    .reason_code
                    .unwrap_or(TransformReasonCode::IllegalUpstreamTerminal),
            )),
        };
    }

    if upstream_protocol == UpstreamProtocol::Anthropic {
        if downstream_protocol == DownstreamProtocol::Anthropic {
            return Ok(ResponseApplicationOutcome::Success);
        }
        return match data.get("stop_reason").and_then(Value::as_str) {
            Some(
                "end_turn"
                | "stop_sequence"
                | "tool_use"
                | "max_tokens"
                | "model_context_window_exceeded"
                | "refusal",
            ) => Ok(ResponseApplicationOutcome::Success),
            Some("pause_turn") | None => Err(fail(TransformReasonCode::IllegalUpstreamTerminal)),
            Some(_) => Err(fail(TransformReasonCode::UnknownStopReason)),
        };
    }

    if upstream_protocol != UpstreamProtocol::Responses {
        return Ok(ResponseApplicationOutcome::Success);
    }

    let status = data
        .get("status")
        .and_then(Value::as_str)
        .ok_or_else(|| fail(TransformReasonCode::IllegalUpstreamTerminal))?;
    let has_error = data.get("error").is_some_and(|error| !error.is_null());

    match status {
        "completed" if !has_error => Ok(ResponseApplicationOutcome::Success),
        "incomplete" if !has_error => {
            let reason = data
                .get("incomplete_details")
                .and_then(|details| details.get("reason"))
                .and_then(Value::as_str)
                .ok_or_else(|| fail(TransformReasonCode::IllegalUpstreamTerminal))?;
            if matches!(
                reason,
                "max_tokens" | "max_output_tokens" | "content_filter"
            ) || downstream_protocol == DownstreamProtocol::Responses
            {
                Ok(ResponseApplicationOutcome::Success)
            } else {
                Err(fail(TransformReasonCode::UnknownIncompleteReason))
            }
        }
        "failed" if downstream_protocol == DownstreamProtocol::Responses => {
            Ok(ResponseApplicationOutcome::Failed)
        }
        "failed" => Err(fail(TransformReasonCode::UpstreamApplicationFailed)),
        "queued" | "in_progress" | "cancelled" => {
            Err(fail(TransformReasonCode::IllegalUpstreamTerminal))
        }
        _ => Err(fail(TransformReasonCode::IllegalUpstreamTerminal)),
    }
}

pub(in crate::transform) fn observe_responses_usage(
    data: &Value,
) -> Option<super::unified::UnifiedUsage> {
    let usage = data.get("usage").or_else(|| {
        data.get("response")
            .and_then(|response| response.get("usage"))
    })?;
    if usage.is_null() {
        return None;
    }
    let token_count = |field: &str| {
        usage
            .get(field)
            .and_then(Value::as_u64)
            .and_then(|value| u32::try_from(value).ok())
    };

    Some(super::unified::UnifiedUsage {
        input_tokens: token_count("input_tokens")?,
        output_tokens: token_count("output_tokens")?,
        total_tokens: token_count("total_tokens")?,
        cached_tokens: usage
            .get("input_tokens_details")
            .and_then(|details| details.get("cached_tokens"))
            .and_then(Value::as_u64)
            .and_then(|value| u32::try_from(value).ok()),
        reasoning_tokens: usage
            .get("output_tokens_details")
            .and_then(|details| details.get("reasoning_tokens"))
            .and_then(Value::as_u64)
            .and_then(|value| u32::try_from(value).ok()),
        ..Default::default()
    })
}
