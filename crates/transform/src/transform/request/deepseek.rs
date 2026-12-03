//! DeepSeek controls are separate from the shared wire codecs. Only declared
//! control positions are inspected; tool arguments and business schemas stay opaque.
use super::*;
use cyder_domain::channel::{
    ApiRequestContractId as C, ChannelType, validate_channel_parameter_value,
};
mod responses_history;
mod source_controls;
pub(super) use source_controls::take as take_source_controls;

fn source_shape_failure() -> TransformFailure {
    transform_failure(
        TransformFailureOrigin::DownstreamInput,
        TransformPhase::RequestDecode,
        TransformSemanticUnit::ReasoningContent,
        TransformReasonCode::InvalidProtocolShape,
        None,
    )
}

/// Channel controls cannot pass through the generic Anthropic codec: that
/// codec assigns an effort to an adaptive toggle without an explicit effort.
/// Keep the two independent inputs until the target contract is materialized.
pub(super) struct ReasoningIntent {
    mode: Option<String>,
    effort: Option<String>,
    source: DownstreamProtocol,
}

pub(super) fn take_reasoning_intent(
    data: &mut Value,
    source: DownstreamProtocol,
) -> Result<Option<ReasoningIntent>, TransformFailure> {
    if source == DownstreamProtocol::Gemini {
        return Ok(None);
    }
    let effort_path = match source {
        DownstreamProtocol::Openai => "/reasoning_effort",
        DownstreamProtocol::Responses => "/reasoning/effort",
        DownstreamProtocol::Anthropic => "/output_config/effort",
        DownstreamProtocol::Gemini => unreachable!(),
    };
    let effort = data.pointer(effort_path).filter(|v| !v.is_null());
    if effort.is_some_and(|v| {
        !matches!(
            v.as_str(),
            Some("none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "ultra")
        )
    }) {
        return Err(source_shape_failure());
    }
    let effort = effort.and_then(Value::as_str).map(str::to_owned);
    let mode = if source != DownstreamProtocol::Responses {
        data.get("thinking")
            .filter(|v| !v.is_null())
            .map(|v| {
                if !v.is_object()
                    || v.as_object()
                        .unwrap()
                        .keys()
                        .any(|k| !matches!(k.as_str(), "type" | "budget_tokens"))
                    || !matches!(
                        v.get("type").and_then(Value::as_str),
                        Some("enabled" | "disabled" | "adaptive")
                    )
                    || source == DownstreamProtocol::Openai && v["type"] == "adaptive"
                {
                    return Err(source_shape_failure());
                }
                Ok(v["type"].as_str().unwrap().to_owned())
            })
            .transpose()?
    } else {
        None
    };
    if mode.as_deref() == Some("adaptive") {
        // The official DeepSeek toggle contract declares enabled/disabled.
        // Do not promise Anthropic's adaptive behavior by silently enabling it.
        return Err(transform_failure(
            TransformFailureOrigin::TargetCapability,
            TransformPhase::RequestEncode,
            TransformSemanticUnit::ReasoningContent,
            TransformReasonCode::UnsupportedReasoning,
            None,
        ));
    }
    if mode.as_deref() == Some("disabled") && effort.as_deref().is_some_and(|e| e != "none")
        || matches!(mode.as_deref(), Some("enabled" | "adaptive"))
            && effort.as_deref() == Some("none")
    {
        return Err(source_shape_failure());
    }
    let intent = ReasoningIntent {
        mode,
        effort,
        source,
    };
    let object = data.as_object_mut().ok_or_else(source_shape_failure)?;
    match source {
        DownstreamProtocol::Openai => {
            object.remove("thinking");
            object.remove("reasoning_effort");
        }
        DownstreamProtocol::Anthropic => {
            object.remove("thinking");
            if let Some(config) = object
                .get_mut("output_config")
                .and_then(Value::as_object_mut)
            {
                config.remove("effort");
            }
        }
        DownstreamProtocol::Responses => {
            if let Some(config) = object.get_mut("reasoning").and_then(Value::as_object_mut) {
                config.remove("effort");
            }
        }
        DownstreamProtocol::Gemini => unreachable!(),
    }
    Ok(Some(intent))
}

impl ReasoningIntent {
    pub(super) fn apply(self, data: &mut Value, contract: C) -> TransformOutcomeSummary {
        let mut collector = crate::TransformDiagnosticCollector::default();
        let mut mapping = || {
            collector.record(crate::TransformDiagnosticFact {
                sequence: 0,
                phase: TransformPhase::RequestEncode,
                semantic_unit: TransformSemanticUnit::ReasoningContent,
                outcome: TransformOutcomeKind::ControlledLossMinor,
                action: TransformAction::Synthesize,
                reason_code: TransformReasonCode::UnsupportedReasoning,
                safe_summary: None,
            })
        };
        let cross = !crate::protocols_share_wire_format(self.source, contract.wire_protocol());
        if cross
            && (self.mode.is_some() || self.effort.is_some())
            && (self.source != DownstreamProtocol::Responses || contract == C::AnthropicMessages)
        {
            mapping();
        }
        let effort = self.effort.as_deref().map(|effort| match effort {
            "minimal" => "low",
            "medium" | "xhigh" => "high",
            "ultra" => "max",
            e => e,
        });
        if effort != self.effort.as_deref() {
            mapping();
        }
        let object = data
            .as_object_mut()
            .expect("wire transformation produces an object");
        match contract {
            C::ChatCompletions => {
                if let Some(mode) = self.mode.as_deref() {
                    object.insert("thinking".into(), serde_json::json!({"type": mode}));
                }
                if let Some(effort) = effort {
                    object.insert("reasoning_effort".into(), Value::String(effort.into()));
                }
            }
            C::Responses => {
                let effort =
                    effort.or_else(|| (self.mode.as_deref() == Some("disabled")).then_some("none"));
                if let Some(effort) = effort {
                    let reasoning = object
                        .entry("reasoning")
                        .or_insert_with(|| serde_json::json!({}));
                    reasoning
                        .as_object_mut()
                        .expect("validated reasoning object")
                        .insert("effort".into(), Value::String(effort.into()));
                }
            }
            C::AnthropicMessages => {
                if let Some(mode) = self
                    .mode
                    .as_deref()
                    .or_else(|| (effort == Some("none")).then_some("disabled"))
                {
                    object.insert("thinking".into(), serde_json::json!({"type": mode}));
                }
                if let Some(effort) = effort.filter(|e| *e != "none") {
                    let config = object
                        .entry("output_config")
                        .or_insert_with(|| serde_json::json!({}));
                    config
                        .as_object_mut()
                        .expect("validated output configuration")
                        .insert("effort".into(), Value::String(effort.into()));
                }
            }
            _ => unreachable!("DeepSeek has three generation contracts"),
        }
        collector.snapshot()
    }
}

pub(super) fn validate_source(
    data: &Value,
    source: DownstreamProtocol,
) -> Result<(), TransformFailure> {
    if source == DownstreamProtocol::Openai {
        for message in data
            .get("messages")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if message
                .get("tool_call_id")
                .is_some_and(|value| !value.is_null())
                && message.get("role").and_then(Value::as_str) != Some("tool")
            {
                return Err(transform_failure(
                    TransformFailureOrigin::DownstreamInput,
                    TransformPhase::RequestDecode,
                    TransformSemanticUnit::ToolResult,
                    TransformReasonCode::InvalidProtocolShape,
                    None,
                ));
            }
        }
    }
    if source == DownstreamProtocol::Openai
        && data.get("max_tokens").is_some_and(|v| !v.is_null())
        && data
            .get("max_completion_tokens")
            .is_some_and(|v| !v.is_null())
    {
        return Err(source_shape_failure());
    }
    let (contract, numeric): (C, &[&str]) = match source {
        DownstreamProtocol::Openai => (
            C::ChatCompletions,
            &[
                "/temperature",
                "/top_p",
                "/n",
                "/max_tokens",
                "/max_completion_tokens",
            ],
        ),
        DownstreamProtocol::Responses => (
            C::Responses,
            &["/temperature", "/top_p", "/max_output_tokens"],
        ),
        DownstreamProtocol::Anthropic => (
            C::AnthropicMessages,
            &["/temperature", "/top_p", "/top_k", "/max_tokens"],
        ),
        DownstreamProtocol::Gemini => (
            C::GeminiGenerateContent,
            &[
                "/generationConfig/temperature",
                "/generationConfig/topP",
                "/generationConfig/topK",
                "/generationConfig/maxOutputTokens",
            ],
        ),
    };
    for path in numeric {
        if let Some(value) = data.pointer(path).filter(|v| !v.is_null()) {
            validate_channel_parameter_value(
                if *path == "/max_completion_tokens" {
                    ChannelType::OpenaiCompatible
                } else {
                    ChannelType::Deepseek
                },
                contract,
                path,
                value,
            )
            .map_err(|_| {
                transform_failure(
                    TransformFailureOrigin::DownstreamInput,
                    TransformPhase::RequestDecode,
                    TransformSemanticUnit::RequestEnvelope,
                    TransformReasonCode::InvalidProtocolShape,
                    None,
                )
            })?;
        }
    }
    if source == DownstreamProtocol::Gemini {
        if let Some(config) = data
            .pointer("/generationConfig/thinkingConfig")
            .filter(|v| !v.is_null())
        {
            if !config.is_object()
                || config.as_object().unwrap().keys().any(|k| {
                    !matches!(
                        k.as_str(),
                        "thinkingBudget" | "thinkingLevel" | "includeThoughts"
                    )
                })
            {
                return Err(source_shape_failure());
            }
        }
    }
    for path in ["/frequency_penalty", "/presence_penalty"] {
        if data.pointer(path).is_some_and(|value| {
            !value.is_null()
                && !value
                    .as_f64()
                    .is_some_and(|v| v.is_finite() && (-2.0..=2.0).contains(&v))
        }) {
            return Err(transform_failure(
                TransformFailureOrigin::DownstreamInput,
                TransformPhase::RequestDecode,
                TransformSemanticUnit::RequestEnvelope,
                TransformReasonCode::InvalidProtocolShape,
                None,
            ));
        }
    }
    if source == DownstreamProtocol::Responses
        && data.pointer("/text/verbosity").is_some_and(|value| {
            !value.is_null() && !matches!(value.as_str(), Some("low" | "medium" | "high"))
        })
    {
        return Err(transform_failure(
            TransformFailureOrigin::DownstreamInput,
            TransformPhase::RequestDecode,
            TransformSemanticUnit::RequestEnvelope,
            TransformReasonCode::InvalidProtocolShape,
            None,
        ));
    }
    let budget = match source {
        DownstreamProtocol::Openai | DownstreamProtocol::Anthropic => {
            data.pointer("/thinking/budget_tokens")
        }
        DownstreamProtocol::Gemini => data
            .pointer("/generationConfig/thinkingConfig/thinkingBudget")
            .filter(|v| v.as_i64() != Some(0)),
        _ => None,
    };
    if budget.is_some_and(|v| !v.is_null()) {
        return Err(transform_failure(
            TransformFailureOrigin::TargetCapability,
            TransformPhase::RequestEncode,
            TransformSemanticUnit::ReasoningContent,
            TransformReasonCode::UnsupportedReasoning,
            None,
        ));
    }
    Ok(())
}

pub(super) fn normalize_controls(
    data: &mut Value,
    contract: C,
    source: DownstreamProtocol,
) -> TransformOutcomeSummary {
    let mut collector = crate::TransformDiagnosticCollector::default();
    let mut minor = |unit, reason, action| {
        collector.record(crate::TransformDiagnosticFact {
            sequence: 0,
            phase: TransformPhase::RequestEncode,
            semantic_unit: unit,
            outcome: TransformOutcomeKind::ControlledLossMinor,
            action,
            reason_code: reason,
            safe_summary: None,
        })
    };
    let thinking = thinking_enabled(data, contract);
    if contract == C::AnthropicMessages
        && source == DownstreamProtocol::Gemini
        && data.pointer("/thinking/type").and_then(Value::as_str) == Some("adaptive")
    {
        // The shared Messages encoder uses adaptive for qualitative effort.
        // Materialize the DeepSeek toggle instead of leaking that wire recipe.
        data["thinking"]["type"] = Value::String("enabled".into());
        minor(
            TransformSemanticUnit::ReasoningContent,
            TransformReasonCode::UnsupportedReasoning,
            TransformAction::Synthesize,
        );
    }
    if let Some(object) = data.as_object_mut() {
        for field in ["presence_penalty", "frequency_penalty"] {
            if object.get(field).is_some_and(|v| !v.is_null()) {
                object.remove(field);
                minor(
                    TransformSemanticUnit::RequestEnvelope,
                    TransformReasonCode::UnsupportedContent,
                    TransformAction::Drop,
                );
            }
        }
        if thinking && object.get("temperature").is_some_and(|v| !v.is_null()) {
            object.remove("temperature");
            minor(
                TransformSemanticUnit::RequestEnvelope,
                TransformReasonCode::UnsupportedContent,
                TransformAction::Drop,
            );
        }
        if object
            .get("top_p")
            .and_then(Value::as_f64)
            .is_some_and(|v| (thinking && v < 0.95) || (!thinking && v != 1.0))
        {
            if thinking {
                object.insert("top_p".into(), serde_json::json!(0.95));
            } else {
                object.remove("top_p");
            }
            minor(
                TransformSemanticUnit::RequestEnvelope,
                TransformReasonCode::UnsupportedContent,
                if thinking {
                    TransformAction::Synthesize
                } else {
                    TransformAction::Drop
                },
            );
        }
        if contract == C::AnthropicMessages && object.get("top_k").is_some_and(|v| !v.is_null()) {
            object.remove("top_k");
            minor(
                TransformSemanticUnit::TopKParameter,
                TransformReasonCode::UnsupportedTopK,
                TransformAction::Drop,
            );
        }
    }
    if contract == C::Responses {
        // The shared Responses encoder uses summary text for a reasoning part
        // inside an assistant message. Other source contracts supplied plain
        // thought text, so materialize DeepSeek's declared plain-text carrier.
        // Native Responses summaries remain summaries and are rejected below.
        if source != DownstreamProtocol::Responses {
            for item in data
                .get_mut("input")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                if item.get("type").and_then(Value::as_str) != Some("reasoning") {
                    continue;
                }
                if item.get("content").is_none_or(Value::is_null)
                    && item
                        .get("summary")
                        .and_then(Value::as_array)
                        .is_some_and(|parts| {
                            !parts.is_empty()
                                && parts.iter().all(|part| {
                                    part["type"] == "summary_text" && part["text"].is_string()
                                })
                        })
                {
                    let parts = item["summary"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(
                            |part| serde_json::json!({"type":"reasoning_text","text":part["text"]}),
                        )
                        .collect::<Vec<_>>();
                    item["content"] = Value::Array(parts);
                    item["summary"] = Value::Array(Vec::new());
                }
            }
        }
        if let Some(text) = data.get_mut("text").and_then(Value::as_object_mut) {
            if text.get("verbosity").is_some_and(|v| !v.is_null()) {
                text.remove("verbosity");
                minor(
                    TransformSemanticUnit::Metadata,
                    TransformReasonCode::UnsupportedContent,
                    TransformAction::Drop,
                );
            }
        }
    }
    collector.snapshot()
}

fn thinking_enabled(data: &Value, contract: C) -> bool {
    let effort = match contract {
        C::ChatCompletions => data.get("reasoning_effort"),
        C::Responses => data.pointer("/reasoning/effort"),
        C::AnthropicMessages => data.pointer("/output_config/effort"),
        _ => None,
    };
    data.pointer("/thinking/type").and_then(Value::as_str) != Some("disabled")
        && effort.and_then(Value::as_str) != Some("none")
}

fn invalid(path: &'static str, reason: &'static str) -> FinalRequestValidationError {
    FinalRequestValidationError { path, reason }
}

fn validate_content_parts(
    parts: &Value,
    contract: C,
    role: Option<&str>,
    tool_output: bool,
) -> Result<(), FinalRequestValidationError> {
    for part in parts.as_array().into_iter().flatten() {
        let kind = part.get("type").and_then(Value::as_str);
        if tool_output
            && !match contract {
                C::Responses => matches!(
                    kind,
                    Some("text" | "input_text" | "output_text" | "input_image")
                ),
                C::AnthropicMessages => matches!(kind, Some("text" | "image")),
                _ => false,
            }
        {
            return Err(invalid(
                "/content/media",
                "tool output content requires a declared native content part",
            ));
        }
        if !tool_output
            && kind.is_some_and(|kind| !match contract {
                C::ChatCompletions => matches!(kind, "text" | "image_url" | "file"),
                C::Responses => matches!(
                    kind,
                    "input_text" | "output_text" | "input_image" | "reasoning_text"
                ),
                C::AnthropicMessages => matches!(
                    kind,
                    "text" | "image" | "thinking" | "tool_use" | "tool_result"
                ),
                _ => false,
            })
        {
            return Err(invalid(
                "/content/media",
                "content type has no declared DeepSeek native extension",
            ));
        }
        if contract == C::ChatCompletions && kind == Some("file") {
            if !matches!(role, Some("user" | "tool"))
                || !part
                    .get("file")
                    .is_some_and(crate::transform::media::is_valid_deepseek_inline_image_file)
            {
                return Err(invalid(
                    "/content/media",
                    "only inline image file_data on user/tool messages is supported; Files references remain excluded",
                ));
            }
            continue;
        }
        if matches!(
            kind,
            Some("input_audio" | "audio" | "input_file" | "file" | "document" | "video")
        ) {
            return Err(invalid(
                "/content/media",
                "audio, files and documents are outside the DeepSeek request contract",
            ));
        }
        if contract == C::AnthropicMessages && kind == Some("tool_result") {
            if part
                .get("content")
                .is_some_and(|value| !value.is_null() && !value.is_string() && !value.is_array())
            {
                return Err(invalid(
                    "/content/media",
                    "native tool_result content must be text or content parts",
                ));
            }
            validate_content_parts(&part["content"], contract, role, true)?;
        }
        let image = matches!(kind, Some("image" | "image_url" | "input_image"));
        if !image {
            continue;
        }
        if role != Some("user")
            && !(tool_output || contract == C::ChatCompletions && role == Some("tool"))
        {
            return Err(invalid(
                "/content/media",
                "images require a user message or a supported tool output",
            ));
        }
        match contract {
            C::AnthropicMessages if kind == Some("image") => {
                validate_anthropic_media_source("image", &part["source"], false)?;
                if part["source"]
                    .get("url")
                    .and_then(Value::as_str)
                    .is_some_and(|url| {
                        !crate::transform::media::is_valid_deepseek_image_reference(url)
                    })
                {
                    return Err(invalid(
                        "/content/media",
                        "image URL violates the DeepSeek reference contract",
                    ));
                }
            }
            C::ChatCompletions if kind == Some("image_url") => {
                if !part
                    .pointer("/image_url/url")
                    .and_then(Value::as_str)
                    .is_some_and(crate::transform::media::is_valid_deepseek_image_reference)
                    || part.get("file_id").is_some_and(|v| !v.is_null())
                {
                    return Err(invalid(
                        "/content/media",
                        "image_url must contain a valid HTTP or base64 image reference",
                    ));
                }
            }
            C::Responses if matches!(kind, Some("input_image" | "image")) => {
                if !part
                    .get("image_url")
                    .and_then(Value::as_str)
                    .is_some_and(crate::transform::media::is_valid_deepseek_image_reference)
                    || part.get("file_id").is_some_and(|v| !v.is_null())
                {
                    return Err(invalid(
                        "/content/media",
                        "Files API references are excluded; an HTTP or base64 image URL is required",
                    ));
                }
                if part.get("detail").is_some_and(|detail| {
                    !detail.is_null()
                        && !matches!(detail.as_str(), Some("auto" | "low" | "high" | "original"))
                }) {
                    return Err(invalid(
                        "/content/media",
                        "image detail must be a declared value",
                    ));
                }
            }
            _ => {
                return Err(invalid(
                    "/content/media",
                    "image carrier does not match the target contract",
                ));
            }
        }
    }
    Ok(())
}

fn validate_chat_history(data: &Value) -> Result<(), FinalRequestValidationError> {
    let thinking = thinking_enabled(data, C::ChatCompletions);
    let has_tools = data
        .get("tools")
        .and_then(Value::as_array)
        .is_some_and(|tools| !tools.is_empty());
    let messages = data
        .get("messages")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let last_user = messages
        .iter()
        .rposition(|message| message["role"] == "user");
    let mut calls = BTreeSet::new();
    let mut results = BTreeSet::new();
    for (index, message) in messages.iter().enumerate() {
        let role = message.get("role").and_then(Value::as_str);
        if !matches!(role, Some("system" | "user" | "assistant" | "tool")) {
            return Err(invalid(
                "/messages/*/role",
                "DeepSeek Chat has no equivalent developer role",
            ));
        }
        let tool_calls = message
            .get("tool_calls")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        if role != Some("assistant") && !tool_calls.is_empty() {
            return Err(invalid(
                "/messages/*/tool_calls",
                "function calls require an assistant message",
            ));
        }
        if message.get("audio").is_some_and(|value| !value.is_null())
            || message.get("refusal").is_some_and(|value| !value.is_null())
        {
            return Err(invalid(
                "/messages/*/content",
                "audio and refusal carriers have no declared DeepSeek Chat history contract",
            ));
        }
        if role == Some("assistant") {
            let reasoning_content = message.get("reasoning_content").filter(|v| !v.is_null());
            if reasoning_content.is_some_and(|v| !v.is_string()) {
                return Err(invalid(
                    "/messages/*/reasoning_content",
                    "must be a string or null",
                ));
            }
            if reasoning_content.is_none()
                && thinking
                && last_user.is_none_or(|last| index > last)
                && (has_tools || !tool_calls.is_empty())
                && !tool_calls
                    .iter()
                    .filter_map(|call| call["id"].as_str())
                    .any(|id| {
                        // DeepSeek marks calls generated without reasoning, including compact replay IDs.
                        id.is_ascii()
                            && (id.get(8..11) == Some("ET_") || id.get(6..8) == Some("ET"))
                    })
            {
                return Err(invalid(
                    "/messages/*/reasoning_content",
                    "reasoning_content must be passed back for the current thinking turn",
                ));
            }
        }
        for call in tool_calls {
            if role != Some("assistant")
                || call["type"] != "function"
                || !call
                    .pointer("/function/name")
                    .and_then(Value::as_str)
                    .is_some_and(|name| !name.is_empty())
                || !call
                    .pointer("/function/arguments")
                    .is_some_and(Value::is_string)
            {
                return Err(invalid(
                    "/messages/*/tool_calls",
                    "requires assistant function calls with a name and string arguments",
                ));
            }
            let id = call
                .get("id")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
                .ok_or_else(|| {
                    invalid(
                        "/messages/*/tool_calls",
                        "function call IDs must be non-empty",
                    )
                })?;
            if !calls.insert(id) {
                return Err(invalid(
                    "/messages/*/tool_calls",
                    "function call IDs must be unique",
                ));
            }
        }
        if role == Some("tool") {
            let id = message
                .get("tool_call_id")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
                .ok_or_else(|| {
                    invalid(
                        "/messages/*/tool_call_id",
                        "tool results require an explicit call reference",
                    )
                })?;
            if !calls.contains(id) || !results.insert(id) {
                return Err(invalid(
                    "/messages/*/tool_call_id",
                    "tool results must uniquely reference an earlier call",
                ));
            }
        }
    }
    if calls != results {
        return Err(invalid(
            "/messages/*/tool_call_id",
            "every historical call requires its later tool result",
        ));
    }
    Ok(())
}

pub(super) fn validate_target(
    data: &Value,
    contract: C,
    native_responses_history: bool,
) -> Result<(), FinalRequestValidationError> {
    let mut tool_names = BTreeSet::new();
    for tool in data
        .get("tools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let supported = match contract {
            C::ChatCompletions => tool.get("type").and_then(Value::as_str) == Some("function"),
            C::Responses => {
                matches!(tool.get("type").and_then(Value::as_str), Some("function"))
                    || tool.get("type").and_then(Value::as_str) == Some("custom")
                        && tool.get("name").and_then(Value::as_str) == Some("apply_patch")
            }
            C::AnthropicMessages => {
                tool.get("type").is_none_or(Value::is_null)
                    || tool.get("type").and_then(Value::as_str) == Some("web_search_20250305")
                        && tool.get("name").and_then(Value::as_str) == Some("web_search")
                        && tool
                            .get("max_uses")
                            .is_none_or(|limit| limit.as_u64().is_some_and(|limit| limit > 0))
                        && tool.as_object().is_some_and(|object| {
                            object
                                .keys()
                                .all(|key| matches!(key.as_str(), "type" | "name" | "max_uses"))
                        })
            }
            _ => false,
        };
        if !supported {
            return Err(invalid(
                "/tools",
                "the requested tool is outside the declared DeepSeek contract",
            ));
        }
        if contract == C::Responses
            && tool["type"] == "custom"
            && tool.get("format").is_some_and(|format| {
                !format.is_null()
                    && (format["type"] != "text"
                        || format.as_object().is_none_or(|object| object.len() != 1))
            })
        {
            return Err(invalid(
                "/tools",
                "DeepSeek apply_patch cannot honor an arbitrary grammar constraint",
            ));
        }
        let strict_path = if contract == C::ChatCompletions {
            "/tools/0/function/strict"
        } else {
            "/tools/0/strict"
        };
        for strict in [tool.get("strict"), tool.pointer("/function/strict")]
            .into_iter()
            .flatten()
            .filter(|v| !v.is_null())
        {
            validate_channel_parameter_value(ChannelType::Deepseek, contract, strict_path, strict)
                .map_err(|_| {
                    invalid(
                        "/tools/*/strict",
                        "strict violates the formal DeepSeek tool contract",
                    )
                })?;
        }
        let definition = if contract == C::ChatCompletions {
            &tool["function"]
        } else {
            tool
        };
        let name = definition
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| {
                !name.is_empty()
                    && name.len() <= 128
                    && name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            })
            .ok_or_else(|| invalid("/tools", "tools require a valid non-empty name"))?;
        if !tool_names.insert(name) {
            return Err(invalid("/tools", "tool names must be unique"));
        }
        if !definition
            .get("description")
            .is_none_or(|v| v.is_null() || v.is_string())
        {
            return Err(invalid("/tools", "tool descriptions must be strings"));
        }
        if matches!(contract, C::ChatCompletions | C::Responses)
            && tool["type"] == "function"
            && !definition
                .get("parameters")
                .is_none_or(|v| v.is_null() || v.is_object())
        {
            return Err(invalid(
                "/tools",
                "function parameters must be an object when supplied",
            ));
        }
    }
    let controls: &[&str] = match contract {
        C::ChatCompletions => &[
            "/audio",
            "/logit_bias",
            "/logprobs",
            "/max_completion_tokens",
            "/modalities",
            "/seed",
            "/stop",
            "/store",
            "/tools",
            "/top_logprobs",
            "/thinking",
            "/reasoning_effort",
            "/parallel_tool_calls",
            "/response_format",
            "/n",
            "/user_id",
            "/user",
        ],
        C::Responses => &[
            "/tools",
            "/top_logprobs",
            "/reasoning/effort",
            "/reasoning/summary",
            "/parallel_tool_calls",
            "/store",
            "/background",
            "/previous_response_id",
            "/conversation",
            "/user",
        ],
        C::AnthropicMessages => &[
            "/tools",
            "/thinking",
            "/output_config/effort",
            "/output_config/format",
            "/tool_choice/disable_parallel_tool_use",
            "/metadata",
            "/output_config",
        ],
        _ => {
            return Err(invalid(
                "$",
                "DeepSeek has only three declared generation contracts",
            ));
        }
    };
    for &path in controls {
        if let Some(value) = data.pointer(path).filter(|v| !v.is_null()) {
            validate_channel_parameter_value(ChannelType::Deepseek, contract, path, value)
                .map_err(|_| invalid(path, "violates the DeepSeek control contract"))?;
        }
    }
    let effort = match contract {
        C::ChatCompletions => data.get("reasoning_effort"),
        C::Responses => data.pointer("/reasoning/effort"),
        C::AnthropicMessages => data.pointer("/output_config/effort"),
        _ => None,
    }
    .and_then(Value::as_str);
    let mode = data.pointer("/thinking/type").and_then(Value::as_str);
    if (mode == Some("disabled") && effort.is_some_and(|v| v != "none"))
        || (matches!(mode, Some("enabled" | "adaptive")) && effort == Some("none"))
    {
        return Err(invalid("/thinking", "thinking toggle and effort conflict"));
    }
    for path in [
        "/presence_penalty",
        "/frequency_penalty",
        "/top_k",
        "/text/verbosity",
    ] {
        if data.pointer(path).is_some_and(|v| !v.is_null()) {
            return Err(invalid(
                path,
                "ignored controls must be assessed before final validation",
            ));
        }
    }
    if thinking_enabled(data, contract) && data.get("temperature").is_some_and(|v| !v.is_null()) {
        return Err(invalid(
            "/temperature",
            "temperature has no effect in thinking mode",
        ));
    }
    if data.get("top_p").and_then(Value::as_f64).is_some_and(|v| {
        (thinking_enabled(data, contract) && v < 0.95)
            || (!thinking_enabled(data, contract) && v != 1.0)
    }) {
        return Err(invalid(
            "/top_p",
            "the requested sampling value cannot be honored",
        ));
    }
    match contract {
        C::ChatCompletions => {
            validate_chat_history(data)?;
            if data.get("stream") != Some(&Value::Bool(true))
                && data.get("stream_options").is_some_and(|v| !v.is_null())
            {
                return Err(invalid(
                    "/stream_options",
                    "DeepSeek requires stream=true when stream_options is supplied",
                ));
            }
            if let Some(choice) = data.get("tool_choice").filter(|v| !v.is_null()) {
                let valid = matches!(choice.as_str(), Some("none" | "auto"))
                    || choice.as_str() == Some("required") && !tool_names.is_empty()
                    || choice["type"] == "function"
                        && choice
                            .pointer("/function/name")
                            .and_then(Value::as_str)
                            .is_some_and(|name| tool_names.contains(name));
                if !valid {
                    return Err(invalid(
                        "/tool_choice",
                        "tool choice must name an available function or a declared mode",
                    ));
                }
            }
            if thinking_enabled(data, contract)
                && data
                    .get("tool_choice")
                    .is_some_and(|v| v.as_str() == Some("required") || v.is_object())
            {
                return Err(invalid(
                    "/tool_choice",
                    "forced tool choice requires thinking disabled on DeepSeek Chat",
                ));
            }
            for message in data
                .get("messages")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                validate_content_parts(
                    &message["content"],
                    contract,
                    message.get("role").and_then(Value::as_str),
                    false,
                )?;
                if message
                    .get("prefix")
                    .is_some_and(|v| !v.is_null() && v != &Value::Bool(false))
                {
                    return Err(invalid(
                        "/messages/*/prefix",
                        "Beta prefix completion is outside the channel contract",
                    ));
                }
            }
            for tool in data
                .get("tools")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if tool.pointer("/function/strict") == Some(&Value::Bool(true)) {
                    return Err(invalid(
                        "/tools/*/function/strict",
                        "Beta strict tool mode is outside the channel contract",
                    ));
                }
            }
        }
        C::Responses => {
            responses_history::validate(data)?;
            if data
                .get("instructions")
                .is_some_and(|value| !value.is_null() && !value.is_string())
            {
                return Err(invalid("/instructions", "instructions must be a string"));
            }
            for field in [
                "metadata",
                "include",
                "prompt",
                "truncation",
                "service_tier",
                "safety_identifier",
                "prompt_cache_key",
                "prompt_cache_retention",
                "context_management",
                "stream_options",
                "max_tool_calls",
            ] {
                if data.get(field).is_some_and(|v| !v.is_null()) {
                    return Err(invalid(
                        "$",
                        "unsupported Responses controls cannot be silently ignored",
                    ));
                }
            }
            for item in data
                .get("input")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let output = matches!(
                    item.get("type").and_then(Value::as_str),
                    Some("function_call_output" | "custom_tool_call_output")
                );
                if output
                    && !item
                        .get("output")
                        .is_some_and(|value| value.is_string() || value.is_array())
                {
                    return Err(invalid(
                        "/input/*/output",
                        "native tool output must be text or content parts",
                    ));
                }
                validate_content_parts(
                    if output {
                        &item["output"]
                    } else {
                        &item["content"]
                    },
                    contract,
                    item.get("role").and_then(Value::as_str),
                    output,
                )?;
                if item.get("role").and_then(Value::as_str) == Some("developer") {
                    return Err(invalid(
                        "/input/*/role",
                        "DeepSeek converts developer to user and cannot preserve its priority",
                    ));
                }
                if item.get("type").and_then(Value::as_str) == Some("reasoning")
                    && !native_responses_history
                    && (item.get("encrypted_content").is_some_and(|v| !v.is_null())
                        || item
                            .get("summary")
                            .and_then(Value::as_array)
                            .is_some_and(|v| !v.is_empty()))
                {
                    return Err(invalid(
                        "/input/*",
                        "DeepSeek reasoning history requires plain content",
                    ));
                }
                // DeepSeek consumes plain content and ignores unsupported
                // summary/encrypted_content semantics. Native Responses output
                // can be sent back intact; these fields are not proof of an
                // invalid request, nor evidence of cross-contract portability.
                if item.get("type").and_then(Value::as_str) == Some("reasoning")
                    && item
                        .get("encrypted_content")
                        .is_some_and(|value| !value.is_null() && !value.is_string())
                {
                    return Err(invalid(
                        "/input/*/encrypted_content",
                        "reasoning encrypted_content must be a string when present",
                    ));
                }
                if item.get("type").and_then(Value::as_str) == Some("reasoning")
                    && item.get("content").is_some_and(|content| {
                        !content.is_null()
                            && !content.as_array().is_some_and(|parts| {
                                parts.iter().all(|part| {
                                    part["type"] == "reasoning_text" && part["text"].is_string()
                                })
                            })
                    })
                {
                    return Err(invalid(
                        "/input/*",
                        "DeepSeek reasoning content must be plain reasoning_text parts",
                    ));
                }
            }
            validate_final_responses_stateless_controls(data)?;
            validate_final_responses_structured_output(data)?;
        }
        C::AnthropicMessages => {
            source_controls::validate_final_hints(data)?;
            if !data
                .get("messages")
                .and_then(Value::as_array)
                .is_some_and(|messages| {
                    !messages.is_empty()
                        && messages.iter().all(|message| {
                            matches!(
                                message.get("role").and_then(Value::as_str),
                                Some("user" | "assistant")
                            )
                        })
                })
            {
                return Err(invalid(
                    "/messages",
                    "requires non-empty user/assistant messages",
                ));
            }
            for field in ["container", "mcp_servers", "service_tier"] {
                if data.get(field).is_some_and(|v| !v.is_null()) {
                    return Err(invalid(
                        "$",
                        "unsupported Messages controls cannot be silently ignored",
                    ));
                }
            }
            require_non_empty_string(data, "/model", "model")?;
            if !data
                .get("max_tokens")
                .and_then(Value::as_u64)
                .is_some_and(|v| v > 0)
            {
                return Err(invalid("/max_tokens", "must be a positive integer"));
            }
            validate_anthropic_system(data)?;
            validate_final_anthropic_messages(data, false)?;
            // DeepSeek's Anthropic endpoint owns the registered web-search
            // server tool. The channel-specific validation above keeps the
            // accepted tagged shape closed; this shared pass may therefore
            // treat that one tool as native instead of rejecting all tags.
            let (names, has_tools) = validate_final_anthropic_tools(data, true)?;
            validate_final_anthropic_tool_choice(data, &names, has_tools)?;
            for message in data
                .get("messages")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                validate_content_parts(
                    &message["content"],
                    contract,
                    message.get("role").and_then(Value::as_str),
                    false,
                )?;
                for block in message
                    .get("content")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    if matches!(
                        block.get("type").and_then(Value::as_str),
                        Some(
                            "document"
                                | "redacted_thinking"
                                | "server_tool_use"
                                | "mcp_tool_use"
                                | "mcp_tool_result"
                                | "container_upload"
                        )
                    ) {
                        return Err(invalid(
                            "/messages/*/content/*",
                            "content is outside the DeepSeek Messages contract",
                        ));
                    }
                    if block.get("type").and_then(Value::as_str) == Some("tool_result")
                        && block.get("is_error") == Some(&Value::Bool(true))
                    {
                        return Err(invalid(
                            "/messages/*/content/*/is_error",
                            "DeepSeek ignores tool error status",
                        ));
                    }
                    if block.get("type").and_then(Value::as_str) == Some("image") {
                        validate_anthropic_media_source("image", &block["source"], false)?;
                    }
                }
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}
