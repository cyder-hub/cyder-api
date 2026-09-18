use super::*;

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
    let (result, policy_summary) = capture_transform_diagnostics(|| {
        let mut data = data;
        controls::validate_explicit_controls(downstream_protocol, &data)?;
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
            )
        };

        if upstream_protocol == UpstreamProtocol::Openai {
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
) -> TransformResult<Value> {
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

    controls::validate_cross_contract_envelope_controls(downstream_protocol, &data)?;
    let decoded = (source_adapter.request.decode)(data, context)?;
    let mut unified_request = decoded.value;
    unified_request.stream = is_stream;

    match (target_adapter.request.encode)(unified_request, context) {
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
