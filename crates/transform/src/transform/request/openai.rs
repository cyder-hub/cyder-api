use super::*;

pub(super) fn invalid_openai_stream_usage(data: &Value) -> TransformFailure {
    transform_failure(
        TransformFailureOrigin::DownstreamInput,
        TransformPhase::RequestDecode,
        TransformSemanticUnit::Usage,
        TransformReasonCode::InvalidProtocolShape,
        Some(TransformSafeSummary::from_json(data)),
    )
}

pub(super) fn enforce_openai_stream_usage(
    data: &mut Value,
    is_stream: bool,
) -> Result<(), TransformFailure> {
    if !is_stream {
        return Ok(());
    }

    enum UsageMutation {
        InsertOptions,
        InsertUsage,
        OverrideFalse,
        None,
    }

    let Some(object) = data.as_object() else {
        return Err(invalid_openai_stream_usage(data));
    };
    let mutation = match object.get("stream_options") {
        None => UsageMutation::InsertOptions,
        Some(Value::Object(stream_options)) => match stream_options.get("include_usage") {
            None => UsageMutation::InsertUsage,
            Some(Value::Bool(false)) => UsageMutation::OverrideFalse,
            Some(Value::Bool(true)) => UsageMutation::None,
            Some(_) => return Err(invalid_openai_stream_usage(data)),
        },
        Some(_) => return Err(invalid_openai_stream_usage(data)),
    };

    let object = data
        .as_object_mut()
        .expect("stream usage shape was validated as an object");
    if matches!(
        mutation,
        UsageMutation::InsertOptions | UsageMutation::InsertUsage
    ) {
        record_captured_transform_fact(crate::transform::TransformDiagnosticFact {
            sequence: 0,
            phase: TransformPhase::RequestEncode,
            semantic_unit: TransformSemanticUnit::Usage,
            outcome: TransformOutcomeKind::Lossless,
            action: TransformAction::Synthesize,
            reason_code: TransformReasonCode::SyntheticEnvelope,
            safe_summary: None,
        });
    }
    match mutation {
        UsageMutation::InsertOptions => {
            object.insert(
                "stream_options".to_string(),
                serde_json::json!({ "include_usage": true }),
            );
        }
        UsageMutation::InsertUsage => {
            object
                .get_mut("stream_options")
                .and_then(Value::as_object_mut)
                .expect("stream_options shape was validated as an object")
                .insert("include_usage".to_string(), Value::Bool(true));
        }
        UsageMutation::OverrideFalse => {
            *object
                .get_mut("stream_options")
                .and_then(Value::as_object_mut)
                .and_then(|stream_options| stream_options.get_mut("include_usage"))
                .expect("include_usage shape was validated as a boolean") = Value::Bool(true);
            record_captured_transform_fact(crate::transform::TransformDiagnosticFact {
                sequence: 0,
                phase: TransformPhase::RequestEncode,
                semantic_unit: TransformSemanticUnit::Usage,
                outcome: TransformOutcomeKind::ControlledLossMinor,
                action: TransformAction::Synthesize,
                reason_code: TransformReasonCode::PolicyOverride,
                safe_summary: None,
            });
        }
        UsageMutation::None => {}
    }

    Ok(())
}
