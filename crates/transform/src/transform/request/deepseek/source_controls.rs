//! Declared source control positions only. Arguments and schemas are opaque.
use super::*;

fn invalid_source() -> TransformFailure {
    transform_failure(
        TransformFailureOrigin::DownstreamInput,
        TransformPhase::RequestDecode,
        TransformSemanticUnit::Metadata,
        TransformReasonCode::InvalidProtocolShape,
        None,
    )
}

fn dropped(collector: &mut crate::TransformDiagnosticCollector) {
    collector.record(crate::TransformDiagnosticFact {
        sequence: 0,
        phase: TransformPhase::RequestDecode,
        semantic_unit: TransformSemanticUnit::Metadata,
        outcome: TransformOutcomeKind::ControlledLossMinor,
        action: TransformAction::Drop,
        reason_code: TransformReasonCode::UnsupportedContent,
        safe_summary: None,
    });
}

pub(in crate::transform::request) struct SourceControls {
    user: Option<String>,
    summary: TransformOutcomeSummary,
}

impl SourceControls {
    pub(in crate::transform::request) fn summary(&self) -> &TransformOutcomeSummary {
        &self.summary
    }

    pub(in crate::transform::request) fn apply(
        self,
        data: &mut Value,
        contract: C,
    ) -> TransformOutcomeSummary {
        let mut collector = crate::TransformDiagnosticCollector::default();
        if let Some(user) = self.user {
            match contract {
                C::ChatCompletions => data["user_id"] = Value::String(user),
                C::Responses => data["user"] = Value::String(user),
                C::AnthropicMessages => data["metadata"] = serde_json::json!({"user_id":user}),
                _ => unreachable!("DeepSeek has three generation contracts"),
            }
            collector.record(crate::TransformDiagnosticFact {
                sequence: 0,
                phase: TransformPhase::RequestEncode,
                semantic_unit: TransformSemanticUnit::Metadata,
                outcome: TransformOutcomeKind::Lossless,
                action: TransformAction::Synthesize,
                reason_code: TransformReasonCode::LosslessConversion,
                safe_summary: None,
            });
        }
        merge_transform_summaries([self.summary, collector.snapshot()])
    }
}

pub(in crate::transform::request) fn validate_final_hints(
    data: &Value,
) -> Result<(), FinalRequestValidationError> {
    let validate = |node: &Value| {
        for field in ["cache_control", "citations"] {
            if node.get(field).is_some_and(|v| !v.is_null()) {
                return Err(invalid(
                    "/metadata/ignored_hint",
                    "ignored cache/citation controls must be assessed before final validation",
                ));
            }
        }
        Ok(())
    };
    for field in ["system", "tools"] {
        for node in data
            .get(field)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            validate(node)?;
        }
    }
    for message in data
        .get("messages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        for block in message
            .get("content")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            validate(block)?;
            if block["type"] == "tool_result" {
                for part in block
                    .get("content")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    validate(part)?;
                }
            }
        }
    }
    Ok(())
}

pub(in crate::transform::request) fn take(
    data: &mut Value,
    source: DownstreamProtocol,
    target: C,
) -> Result<SourceControls, TransformFailure> {
    let mut collector = crate::TransformDiagnosticCollector::default();
    let paths: &[&str] = match source {
        DownstreamProtocol::Openai => &["/user", "/user_id"],
        DownstreamProtocol::Responses => &["/user"],
        DownstreamProtocol::Anthropic => &["/metadata/user_id"],
        DownstreamProtocol::Gemini => &[],
    };
    let mut user = None;
    for path in paths {
        if let Some(value) = data.pointer(path).filter(|v| !v.is_null()) {
            let value = value
                .as_str()
                .filter(|v| {
                    !v.is_empty()
                        && v.len() <= 512
                        && v.bytes()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
                })
                .ok_or_else(invalid_source)?;
            if user.as_deref().is_some_and(|existing| existing != value) {
                return Err(invalid_source());
            }
            user = Some(value.to_owned());
        }
    }
    if source == DownstreamProtocol::Anthropic {
        if data
            .get("metadata")
            .is_some_and(|v| !v.is_null() && !v.is_object())
        {
            return Err(invalid_source());
        }
        if let Some(metadata) = data.get("metadata").and_then(Value::as_object) {
            for (key, value) in metadata {
                if key != "user_id" && !value.is_null() {
                    dropped(&mut collector);
                }
            }
        }
        data.as_object_mut()
            .ok_or_else(invalid_source)?
            .remove("metadata");
        for field in ["system", "tools"] {
            for node in data
                .get_mut(field)
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                strip_hints(node, &mut collector)?;
            }
        }
        for message in data
            .get_mut("messages")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            for block in message
                .get_mut("content")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                strip_hints(block, &mut collector)?;
                if block["type"] == "tool_result" {
                    for part in block
                        .get_mut("content")
                        .and_then(Value::as_array_mut)
                        .into_iter()
                        .flatten()
                    {
                        strip_hints(part, &mut collector)?;
                    }
                }
            }
        }
    } else if matches!(
        source,
        DownstreamProtocol::Openai | DownstreamProtocol::Responses
    ) {
        let object = data.as_object_mut().ok_or_else(invalid_source)?;
        object.remove("user");
        if source == DownstreamProtocol::Openai {
            object.remove("user_id");
        }
    }
    if source == DownstreamProtocol::Responses {
        if let Some(text) = data.get_mut("text").and_then(Value::as_object_mut) {
            if text.remove("verbosity").is_some_and(|v| !v.is_null()) {
                dropped(&mut collector);
            }
        }
    }
    if source == DownstreamProtocol::Openai && target == C::ChatCompletions {
        let object = data.as_object_mut().ok_or_else(invalid_source)?;
        if let Some(limit) = object
            .remove("max_completion_tokens")
            .filter(|v| !v.is_null())
        {
            object.insert("max_tokens".into(), limit);
            collector.record(crate::TransformDiagnosticFact {
                sequence: 0,
                phase: TransformPhase::RequestDecode,
                semantic_unit: TransformSemanticUnit::RequestEnvelope,
                outcome: TransformOutcomeKind::Lossless,
                action: TransformAction::Synthesize,
                reason_code: TransformReasonCode::LosslessConversion,
                safe_summary: None,
            });
        }
    }
    if !crate::protocols_share_wire_format(source, target.wire_protocol())
        && matches!(
            source,
            DownstreamProtocol::Openai | DownstreamProtocol::Responses
        )
    {
        for tool in data
            .get_mut("tools")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if tool["type"] != "function" {
                continue;
            }
            let definition = if source == DownstreamProtocol::Openai {
                &mut tool["function"]
            } else {
                tool
            };
            if let Some(object) = definition.as_object_mut() {
                if !object.contains_key("parameters") {
                    object.insert(
                        "parameters".into(),
                        serde_json::json!({"type":"object","properties":{}}),
                    );
                    collector.record(crate::TransformDiagnosticFact {
                        sequence: 0,
                        phase: TransformPhase::RequestDecode,
                        semantic_unit: TransformSemanticUnit::ToolDefinitions,
                        outcome: TransformOutcomeKind::Lossless,
                        action: TransformAction::Synthesize,
                        reason_code: TransformReasonCode::LosslessConversion,
                        safe_summary: None,
                    });
                }
            }
        }
    }
    Ok(SourceControls {
        user,
        summary: collector.snapshot(),
    })
}

fn strip_hints(
    node: &mut Value,
    collector: &mut crate::TransformDiagnosticCollector,
) -> Result<(), TransformFailure> {
    if let Some(hint) = node.get("cache_control").filter(|v| !v.is_null()) {
        if hint["type"] != "ephemeral"
            || hint
                .as_object()
                .is_none_or(|v| v.keys().any(|k| !matches!(k.as_str(), "type" | "ttl")))
            || hint
                .get("ttl")
                .is_some_and(|v| !v.is_null() && !matches!(v.as_str(), Some("5m" | "1h")))
        {
            return Err(invalid_source());
        }
    }
    if node.get("citations").is_some_and(|v| {
        !v.is_null()
            && !v.as_array().is_some_and(|parts| {
                parts
                    .iter()
                    .all(|part| part.is_object() && part.get("type").is_some_and(Value::is_string))
            })
    }) {
        return Err(invalid_source());
    }
    if let Some(object) = node.as_object_mut() {
        for field in ["cache_control", "citations"] {
            if object.remove(field).is_some_and(|v| !v.is_null()) {
                dropped(collector);
            }
        }
    }
    Ok(())
}
