use super::*;

#[derive(Clone, Copy)]
enum RequestProfile {
    Standard,
    Deepseek,
    Clinepass,
}

pub(in crate::transform) fn finalize_request_data(
    data: Value,
    upstream_protocol: UpstreamProtocol,
    channel_api: &ChannelApiIdentity,
    downstream_path: &str,
) -> Value {
    let adapter = upstream_adapter_for(upstream_protocol);
    let finalize = adapter.request.finalize.unwrap_or(noop_finalize_request);
    finalize(data, channel_api, downstream_path)
}

pub(in crate::transform) fn transform_request_data(
    context: &crate::TransformContext,
    data: Value,
    downstream_protocol: DownstreamProtocol,
    upstream_protocol: UpstreamProtocol,
    is_stream: bool,
) -> TransformResult<Value> {
    transform_request_data_with_policy(
        context,
        data,
        downstream_protocol,
        upstream_protocol,
        is_stream,
        cyder_domain::channel::ChannelRequestPolicy::default(),
    )
}

/// Channel-aware entry point. The extra policy is a frozen, strongly typed
/// value; it never carries a body, a credential or an arbitrary rule script.
pub(in crate::transform) fn transform_request_data_with_policy(
    context: &crate::TransformContext,
    data: Value,
    downstream_protocol: DownstreamProtocol,
    upstream_protocol: UpstreamProtocol,
    is_stream: bool,
    policy: cyder_domain::channel::ChannelRequestPolicy,
) -> TransformResult<Value> {
    transform_request_data_profile(
        context,
        data,
        downstream_protocol,
        upstream_protocol,
        is_stream,
        RequestProfile::Standard,
        policy,
    )
}

pub(super) fn transform_deepseek_request_data(
    context: &crate::TransformContext,
    data: Value,
    downstream_protocol: DownstreamProtocol,
    upstream_protocol: UpstreamProtocol,
    is_stream: bool,
) -> TransformResult<Value> {
    transform_request_data_profile(
        context,
        data,
        downstream_protocol,
        upstream_protocol,
        is_stream,
        RequestProfile::Deepseek,
        cyder_domain::channel::ChannelRequestPolicy::default(),
    )
}

pub(super) fn transform_clinepass_request_data(
    context: &crate::TransformContext,
    data: Value,
    downstream_protocol: DownstreamProtocol,
    upstream_protocol: UpstreamProtocol,
    is_stream: bool,
) -> TransformResult<Value> {
    transform_request_data_profile(
        context,
        data,
        downstream_protocol,
        upstream_protocol,
        is_stream,
        RequestProfile::Clinepass,
        cyder_domain::channel::ChannelRequestPolicy::default(),
    )
}

fn transform_request_data_profile(
    context: &crate::TransformContext,
    data: Value,
    downstream_protocol: DownstreamProtocol,
    upstream_protocol: UpstreamProtocol,
    is_stream: bool,
    profile: RequestProfile,
    policy: cyder_domain::channel::ChannelRequestPolicy,
) -> TransformResult<Value> {
    let deepseek = matches!(profile, RequestProfile::Deepseek);
    let (result, policy_summary) = capture_transform_diagnostics(|| {
        let mut data = data;
        if deepseek {
            controls::validate_deepseek_explicit_controls(downstream_protocol, &data)?;
        } else {
            controls::validate_explicit_controls(downstream_protocol, &data)?;
        }
        if upstream_protocol == UpstreamProtocol::Responses
            || downstream_protocol == DownstreamProtocol::Responses
        {
            reject_responses_stateful_controls(&data)?;
        }
        if downstream_protocol == DownstreamProtocol::Responses
            && upstream_protocol == UpstreamProtocol::Responses
        {
            normalize_same_wire_responses_tool_call_ids(&mut data);
        }
        let mut result = if crate::transform::protocols_share_wire_format(
            downstream_protocol,
            upstream_protocol,
        ) {
            Ok(transform_success(
                data,
                TransformPhase::RequestEncode,
                TransformSemanticUnit::RequestEnvelope,
                TransformOutcomeKind::Passthrough,
                TransformAction::PassThrough,
                TransformReasonCode::SameWirePassthrough,
            ))
        } else {
            transform_request_data_inner(
                context,
                data,
                downstream_protocol,
                upstream_protocol,
                is_stream,
                profile,
            )
            .map(|mut success| {
                success.summary.record_run_fact_v23(
                    crate::TransformSideV23::Request,
                    crate::TransformRunFactV23::ConversionCompleted,
                );
                success
            })
        };

        // OpenRouter returns usage automatically, so the old generic OpenAI
        // wire rule neither injects nor forces `include_usage` for it. Every
        // other channel keeps the existing collection guarantee.
        if upstream_protocol == UpstreamProtocol::Openai && policy.forces_openai_stream_usage() {
            if let Ok(success) = &mut result {
                if let Err(failure) = enforce_openai_stream_usage(&mut success.value, is_stream) {
                    return Err(failure);
                }
            }
        }
        if upstream_protocol == UpstreamProtocol::Responses {
            if let Ok(success) = &mut result {
                enforce_responses_stateless_target(&mut success.value);
            }
        }

        result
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
            Ok(success)
        }
        Err(mut failure) => {
            failure.summary = merge_transform_summaries([policy_summary, failure.summary]);
            Err(failure)
        }
    }
}

fn explicit_rejection(
    summary: &TransformOutcomeSummary,
) -> Option<crate::transform::TransformDiagnosticFact> {
    summary
        .control_fact()
        .filter(|fact| fact.action == TransformAction::Reject)
        .cloned()
}

fn transform_request_data_inner(
    context: &crate::TransformContext,
    data: Value,
    downstream_protocol: DownstreamProtocol,
    upstream_protocol: UpstreamProtocol,
    is_stream: bool,
    profile: RequestProfile,
) -> TransformResult<Value> {
    let deepseek = matches!(profile, RequestProfile::Deepseek);
    if let Some(conflict) =
        registered_request_conflict(downstream_protocol, upstream_protocol, &data)
    {
        debug!("event=transform.request_rejected reason_code=registered_conflict");
        return Err(transform_failure(
            TransformFailureOrigin::DownstreamInput,
            TransformPhase::RequestDecode,
            conflict.semantic_unit,
            conflict.reason_code,
            Some(TransformSafeSummary::from_json(&data)),
        ));
    }

    let source_adapter = downstream_adapter_for(downstream_protocol);
    let target_adapter = upstream_adapter_for(upstream_protocol);

    if deepseek {
        controls::validate_deepseek_cross_contract_envelope_controls(downstream_protocol, &data)?;
    } else {
        controls::validate_cross_contract_envelope_controls(downstream_protocol, &data)?;
    }
    let decoded = if deepseek {
        match downstream_protocol {
            DownstreamProtocol::Anthropic => {
                crate::transform::adapter::decode_plain_thought_anthropic_request(data, context)?
            }
            DownstreamProtocol::Openai => {
                crate::transform::adapter::decode_deepseek_openai_request(data, context)?
            }
            DownstreamProtocol::Responses => {
                crate::transform::adapter::decode_deepseek_responses_request(data, context)?
            }
            DownstreamProtocol::Gemini => (source_adapter.request.decode)(data, context)?,
        }
    } else if matches!(profile, RequestProfile::Clinepass)
        && downstream_protocol == DownstreamProtocol::Anthropic
    {
        crate::transform::adapter::decode_plain_thought_anthropic_request(data, context)?
    } else {
        (source_adapter.request.decode)(data, context)?
    };
    let mut unified_request = decoded.value;
    unified_request.stream = is_stream;
    if !matches!(profile, RequestProfile::Standard)
        && downstream_protocol == DownstreamProtocol::Responses
    {
        // Responses represents one assistant turn as adjacent reasoning,
        // message and function-call items. Preserve that turn when encoding
        // a message-based request; never copy thought across a tool/user turn.
        let mut messages: Vec<crate::transform::unified::UnifiedMessage> = Vec::new();
        for message in std::mem::take(&mut unified_request.messages) {
            if message.role == crate::transform::unified::UnifiedRole::Assistant
                && let Some(previous) = messages.last_mut()
                && previous.role == crate::transform::unified::UnifiedRole::Assistant
            {
                previous.content.extend(message.content);
            } else {
                messages.push(message);
            }
        }
        unified_request.messages = messages;
    }

    let encode = if deepseek && upstream_protocol == UpstreamProtocol::Openai {
        crate::transform::adapter::encode_deepseek_chat_request
    } else if deepseek && upstream_protocol == UpstreamProtocol::Responses {
        crate::transform::adapter::encode_deepseek_responses_request
    } else if deepseek && upstream_protocol == UpstreamProtocol::Anthropic {
        crate::transform::adapter::encode_deepseek_messages_request
    } else {
        target_adapter.request.encode
    };
    match encode(unified_request, context) {
        Ok(mut encoded) => {
            encoded.summary = merge_transform_summaries([decoded.summary, encoded.summary]);
            Ok(encoded)
        }
        Err(mut failure) => {
            failure.summary = merge_transform_summaries([decoded.summary, failure.summary]);
            Err(failure)
        }
    }
}
