use super::*;

/// The bounded legacy optional-tool omission recipes, not a blanket license to
/// erase every unknown tool. Native same-contract requests never use this path.
pub(super) fn validate(protocol: DownstreamProtocol, tool: &Value) -> Result<(), TransformFailure> {
    use TransformSemanticUnit as U;
    let allowed: &[&str] = match (protocol, tool.get("type").and_then(Value::as_str)) {
        (
            DownstreamProtocol::Openai | DownstreamProtocol::Responses,
            Some("web_search_preview"),
        ) => &["type"],
        (DownstreamProtocol::Openai | DownstreamProtocol::Responses, Some("custom")) => {
            &["type", "name"]
        }
        (DownstreamProtocol::Anthropic, Some("web_search_20250305")) => {
            &["type", "name", "max_uses"]
        }
        _ => return Err(refused(TransformReasonCode::UnknownSemanticUnit)),
    };
    fields(tool, allowed, U::ToolDefinitions)?;
    if tool
        .get("name")
        .is_some_and(|name| !name.as_str().is_some_and(|name| !name.trim().is_empty()))
        || tool
            .get("max_uses")
            .is_some_and(|limit| !limit.as_u64().is_some_and(|limit| limit > 0))
    {
        return Err(refused(TransformReasonCode::InvalidProtocolShape));
    }
    Ok(())
}

pub(super) fn gemini(tool: &Value) -> Result<(), TransformFailure> {
    fields(
        tool,
        &["functionDeclarations", "googleSearch", "codeExecution"],
        TransformSemanticUnit::ToolDefinitions,
    )?;
    for key in ["googleSearch", "codeExecution"] {
        if let Some(options) = tool.get(key) {
            if !options.is_object() {
                return Err(refused(TransformReasonCode::InvalidProtocolShape));
            }
            fields(options, &[], TransformSemanticUnit::ToolDefinitions)?;
        }
    }
    if !tool.as_object().is_some_and(|tool| {
        tool.keys().any(|key| {
            matches!(
                key.as_str(),
                "functionDeclarations" | "googleSearch" | "codeExecution"
            )
        })
    }) {
        return Err(refused(TransformReasonCode::InvalidProtocolShape));
    }
    Ok(())
}

fn refused(reason: TransformReasonCode) -> TransformFailure {
    transform_failure(
        TransformFailureOrigin::DownstreamInput,
        TransformPhase::RequestDecode,
        TransformSemanticUnit::ToolDefinitions,
        reason,
        None,
    )
}
