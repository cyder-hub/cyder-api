use axum::http::StatusCode;
use cyder_domain::{
    channel::{ApiRequestContractId, ChannelApiIdentity},
    enums::{DownstreamProtocol, ProxyErrorCode, RequestOperation},
    model_diagnostics::{DIAGNOSTIC_TEMPLATE_VERSION, DiagnosticCaseId},
};
use serde_json::{Value, json};
use thiserror::Error;

use super::execution::DiagnosticBufferedResponse;
use crate::proxy::ProxyError;

// Reasoning models count private thought against the same output limit. Keep
// probes bounded without assuming a short visible answer only needs 64 tokens.
pub(super) const CONVERSATION_OUTPUT_TOKENS: u64 = 2_048;
const TEXT_OUTPUT_TOKENS: u64 = CONVERSATION_OUTPUT_TOKENS;
const ANTHROPIC_REASONING_OUTPUT_TOKENS: u64 = CONVERSATION_OUTPUT_TOKENS;
const ANTHROPIC_REASONING_BUDGET_TOKENS: u64 = 1_024;
const GEMINI_REASONING_BUDGET_TOKENS: u64 = 256;
const DIAGNOSTIC_TEXT_MARKER: &str = "DIAGNOSTIC_OK";
const DIAGNOSTIC_STREAM_MARKER: &str = "STREAM_OK";
const DIAGNOSTIC_VISION_MARKER: &str = "RED";
const DIAGNOSTIC_REASONING_MARKER: &str = "REASONING_OK";

/// A 2x2 solid-red PNG used only as a deterministic vision input. Diagnostic
/// templates never accept user uploads or fetch a remote image.
const RED_PIXEL_PNG_BASE64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACAQMAAABIeJ9nAAAAA1BMVEX/AAAZ4gk3AAAADElEQVQI12NgYGAAAAAEAAEnNCcKAAAAAElFTkSuQmCC";

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NativeConversationTemplate {
    pub(crate) template_version: u32,
    pub(crate) case_id: DiagnosticCaseId,
    pub(crate) downstream_protocol: DownstreamProtocol,
    pub(crate) is_stream: bool,
    pub(crate) request: Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub(crate) enum ConversationTemplateError {
    #[error("the selected API is not a conversation API")]
    UnsupportedApi,
    #[error("the selected API does not support streaming")]
    StreamingUnsupported,
    #[error("the diagnostic case is not owned by the conversation template registry")]
    UnsupportedCase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReasoningObservation {
    NotApplicable,
    Observed,
    NotObserved,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ConversationCaseAssessment {
    pub(crate) visible_text: String,
    pub(crate) incremental_stream_observed: bool,
    pub(crate) terminal_observed: bool,
    pub(crate) reasoning: ReasoningObservation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub(crate) enum ConversationCaseFailure {
    #[error("the request template is incompatible with the selected API")]
    TemplateIncompatible,
    #[error("the upstream explicitly rejected the requested capability")]
    UpstreamExplicitUnsupported,
    #[error("the request failed before a valid upstream response completed")]
    NetworkOrExecutionFailure,
    #[error("the response reached the diagnostic output limit")]
    OutputTruncated,
    #[error("the response does not satisfy the native response contract")]
    InvalidResponse,
    #[error("the response did not contain the deterministic visible answer")]
    MissingExpectedText,
    #[error("the streaming response did not contain a real text increment")]
    MissingStreamIncrement,
    #[error("the streaming response did not contain its native terminal event")]
    MissingStreamTerminal,
}

pub(crate) fn build_conversation_template(
    api: ChannelApiIdentity,
    case_id: DiagnosticCaseId,
    requested_model: &str,
) -> Result<NativeConversationTemplate, ConversationTemplateError> {
    let definition = api
        .definition()
        .map_err(|_| ConversationTemplateError::UnsupportedApi)?;
    if !definition.implements_operation(RequestOperation::Conversation) {
        return Err(ConversationTemplateError::UnsupportedApi);
    }
    let is_stream = case_id == DiagnosticCaseId::ConversationTextStreaming;
    if is_stream && !definition.supports_streaming {
        return Err(ConversationTemplateError::StreamingUnsupported);
    }
    if !matches!(
        case_id,
        DiagnosticCaseId::ConversationTextNonStreaming
            | DiagnosticCaseId::ConversationTextStreaming
            | DiagnosticCaseId::ConversationVision
            | DiagnosticCaseId::ConversationReasoning
    ) {
        return Err(ConversationTemplateError::UnsupportedCase);
    }
    let downstream_protocol = downstream_protocol(definition.request_contract)?;
    let request = match case_id {
        DiagnosticCaseId::ConversationTextNonStreaming
        | DiagnosticCaseId::ConversationTextStreaming => {
            text_request(api, definition.request_contract, requested_model, is_stream)
        }
        DiagnosticCaseId::ConversationVision => {
            vision_request(definition.request_contract, requested_model)
        }
        DiagnosticCaseId::ConversationReasoning => {
            reasoning_request(api, definition.request_contract, requested_model)
        }
        _ => unreachable!("conversation cases were checked above"),
    };
    Ok(NativeConversationTemplate {
        template_version: DIAGNOSTIC_TEMPLATE_VERSION,
        case_id,
        downstream_protocol,
        is_stream,
        request,
    })
}

fn downstream_protocol(
    contract: ApiRequestContractId,
) -> Result<DownstreamProtocol, ConversationTemplateError> {
    match contract {
        ApiRequestContractId::ChatCompletions => Ok(DownstreamProtocol::Openai),
        ApiRequestContractId::Responses => Ok(DownstreamProtocol::Responses),
        ApiRequestContractId::AnthropicMessages => Ok(DownstreamProtocol::Anthropic),
        ApiRequestContractId::GeminiGenerateContent => Ok(DownstreamProtocol::Gemini),
        _ => Err(ConversationTemplateError::UnsupportedApi),
    }
}

fn text_request(
    api: ChannelApiIdentity,
    contract: ApiRequestContractId,
    model: &str,
    stream: bool,
) -> Value {
    let prompt = if stream {
        "Reply with exactly STREAM_OK."
    } else {
        "Reply with exactly DIAGNOSTIC_OK."
    };
    match contract {
        ApiRequestContractId::ChatCompletions
            if api.channel_type == cyder_domain::channel::ChannelType::Xai =>
        {
            json!({
                "model":model,"messages":[{"role":"user","content":prompt}],
                "stream":stream,"max_tokens":TEXT_OUTPUT_TOKENS
            })
        }
        ApiRequestContractId::ChatCompletions => json!({
            "model":model,"messages":[{"role":"user","content":prompt}],
            "stream":stream,"max_tokens":TEXT_OUTPUT_TOKENS
        }),
        ApiRequestContractId::Responses => json!({
            "model":model,"input":prompt,"stream":stream,
            "max_output_tokens":TEXT_OUTPUT_TOKENS
        }),
        ApiRequestContractId::AnthropicMessages => json!({
            "model":model,"messages":[{"role":"user","content":prompt}],
            "stream":stream,"max_tokens":TEXT_OUTPUT_TOKENS
        }),
        ApiRequestContractId::GeminiGenerateContent => json!({
            "contents":[{"role":"user","parts":[{"text":prompt}]}],
            "generationConfig":{"maxOutputTokens":TEXT_OUTPUT_TOKENS}
        }),
        _ => unreachable!("only conversation contracts reach text_request"),
    }
}

fn vision_request(contract: ApiRequestContractId, model: &str) -> Value {
    let prompt = "Identify the dominant color of the image. Reply with exactly RED.";
    let data_url = format!("data:image/png;base64,{RED_PIXEL_PNG_BASE64}");
    match contract {
        ApiRequestContractId::ChatCompletions => json!({
            "model":model,
            "messages":[{"role":"user","content":[
                {"type":"text","text":prompt},
                {"type":"image_url","image_url":{"url":data_url}}
            ]}],
            "stream":false,"max_tokens":TEXT_OUTPUT_TOKENS
        }),
        ApiRequestContractId::Responses => json!({
            "model":model,
            "input":[{"role":"user","content":[
                {"type":"input_text","text":prompt},
                {"type":"input_image","image_url":data_url}
            ]}],
            "stream":false,"max_output_tokens":TEXT_OUTPUT_TOKENS
        }),
        ApiRequestContractId::AnthropicMessages => json!({
            "model":model,
            "messages":[{"role":"user","content":[
                {"type":"text","text":prompt},
                {"type":"image","source":{"type":"base64","media_type":"image/png","data":RED_PIXEL_PNG_BASE64}}
            ]}],
            "stream":false,"max_tokens":TEXT_OUTPUT_TOKENS
        }),
        ApiRequestContractId::GeminiGenerateContent => json!({
            "contents":[{"role":"user","parts":[
                {"text":prompt},
                {"inlineData":{"mimeType":"image/png","data":RED_PIXEL_PNG_BASE64}}
            ]}],
            "generationConfig":{"maxOutputTokens":TEXT_OUTPUT_TOKENS}
        }),
        _ => unreachable!("only conversation contracts reach vision_request"),
    }
}

fn reasoning_request(
    api: ChannelApiIdentity,
    contract: ApiRequestContractId,
    model: &str,
) -> Value {
    let prompt = "Compute 2+2 privately and reply with exactly REASONING_OK.";
    if api.channel_type == cyder_domain::channel::ChannelType::Deepseek {
        return match contract {
            ApiRequestContractId::ChatCompletions => json!({
                "model":model,"messages":[{"role":"user","content":prompt}],
                "stream":false,"max_tokens":CONVERSATION_OUTPUT_TOKENS,
                "thinking":{"type":"enabled"},"reasoning_effort":"low"
            }),
            ApiRequestContractId::Responses => json!({
                "model":model,"input":prompt,"stream":false,
                "max_output_tokens":CONVERSATION_OUTPUT_TOKENS,"reasoning":{"effort":"low"}
            }),
            ApiRequestContractId::AnthropicMessages => json!({
                "model":model,"messages":[{"role":"user","content":prompt}],
                "stream":false,"max_tokens":CONVERSATION_OUTPUT_TOKENS,
                "thinking":{"type":"enabled"},"output_config":{"effort":"low"}
            }),
            _ => unreachable!("DeepSeek has three conversation contracts"),
        };
    }
    if api.channel_type == cyder_domain::channel::ChannelType::Xai {
        return match contract {
            ApiRequestContractId::ChatCompletions => json!({
                "model":model,"messages":[{"role":"user","content":prompt}],
                "stream":false,"max_tokens":TEXT_OUTPUT_TOKENS,
                "reasoning_effort":"low"
            }),
            ApiRequestContractId::Responses => json!({
                "model":model,"input":prompt,"stream":false,
                "max_output_tokens":TEXT_OUTPUT_TOKENS,
                "reasoning":{"effort":"low"}
            }),
            _ => unreachable!("xAI has two conversation contracts"),
        };
    }
    match contract {
        ApiRequestContractId::ChatCompletions => json!({
            "model":model,"messages":[{"role":"user","content":prompt}],
            "stream":false,"max_completion_tokens":TEXT_OUTPUT_TOKENS,
            "reasoning_effort":"low"
        }),
        ApiRequestContractId::Responses => json!({
            "model":model,"input":prompt,"stream":false,
            "max_output_tokens":TEXT_OUTPUT_TOKENS,
            "reasoning":{"effort":"low","summary":"auto"}
        }),
        ApiRequestContractId::AnthropicMessages => json!({
            "model":model,"messages":[{"role":"user","content":prompt}],
            "stream":false,"max_tokens":ANTHROPIC_REASONING_OUTPUT_TOKENS,
            "thinking":{"type":"enabled","budget_tokens":ANTHROPIC_REASONING_BUDGET_TOKENS}
        }),
        ApiRequestContractId::GeminiGenerateContent => json!({
            "contents":[{"role":"user","parts":[{"text":prompt}]}],
            "generationConfig":{
                "maxOutputTokens":TEXT_OUTPUT_TOKENS,
                "thinkingConfig":{"thinkingBudget":GEMINI_REASONING_BUDGET_TOKENS,"includeThoughts":true}
            }
        }),
        _ => unreachable!("only conversation contracts reach reasoning_request"),
    }
}

pub(crate) fn assess_conversation_case(
    api: ChannelApiIdentity,
    case_id: DiagnosticCaseId,
    result: Result<&DiagnosticBufferedResponse, &ProxyError>,
) -> Result<ConversationCaseAssessment, ConversationCaseFailure> {
    let response = result.map_err(classify_execution_error)?;
    if !response.status.is_success() {
        return Err(classify_error_response(response.status, &response.body));
    }
    let contract = api
        .definition()
        .map_err(|_| ConversationCaseFailure::TemplateIncompatible)?
        .request_contract;
    if case_id == DiagnosticCaseId::ConversationTextStreaming {
        assess_stream(contract, &response.body)
    } else {
        assess_non_stream(contract, case_id, &response.body)
    }
}

pub(crate) fn native_response_contains_marker(
    api: ChannelApiIdentity,
    is_stream: bool,
    response: &DiagnosticBufferedResponse,
    marker: &str,
) -> bool {
    if !response.status.is_success() {
        return false;
    }
    let Ok(definition) = api.definition() else {
        return false;
    };
    let text = if is_stream {
        let Ok(records) = parse_sse(&response.body) else {
            return false;
        };
        if !records
            .iter()
            .any(|record| stream_terminal(definition.request_contract, record))
        {
            return false;
        }
        records
            .iter()
            .filter_map(|record| stream_text_delta(definition.request_contract, record))
            .collect::<String>()
    } else {
        let Ok(value) = serde_json::from_slice(&response.body) else {
            return false;
        };
        if !is_terminal(definition.request_contract, &value) {
            return false;
        }
        visible_text(definition.request_contract, &value)
    };
    text.to_ascii_uppercase()
        .contains(&marker.to_ascii_uppercase())
}

fn classify_execution_error(error: &ProxyError) -> ConversationCaseFailure {
    match error.code() {
        ProxyErrorCode::InvalidRequestError
        | ProxyErrorCode::UnsupportedCapabilityError
        | ProxyErrorCode::ProtocolTransformError
        | ProxyErrorCode::RequestPatchConflictError => {
            ConversationCaseFailure::TemplateIncompatible
        }
        ProxyErrorCode::UpstreamInvalidRequestError => {
            ConversationCaseFailure::UpstreamExplicitUnsupported
        }
        _ => ConversationCaseFailure::NetworkOrExecutionFailure,
    }
}

fn classify_error_response(status: StatusCode, body: &[u8]) -> ConversationCaseFailure {
    let text = String::from_utf8_lossy(body).to_ascii_lowercase();
    if matches!(status.as_u16(), 400 | 404 | 409 | 422)
        && (text.contains("unsupported") || text.contains("not support"))
    {
        ConversationCaseFailure::UpstreamExplicitUnsupported
    } else {
        ConversationCaseFailure::NetworkOrExecutionFailure
    }
}

fn assess_non_stream(
    contract: ApiRequestContractId,
    case_id: DiagnosticCaseId,
    body: &[u8],
) -> Result<ConversationCaseAssessment, ConversationCaseFailure> {
    let value: Value =
        serde_json::from_slice(body).map_err(|_| ConversationCaseFailure::InvalidResponse)?;
    if is_truncated(contract, &value) {
        return Err(ConversationCaseFailure::OutputTruncated);
    }
    if !is_terminal(contract, &value) {
        return Err(ConversationCaseFailure::InvalidResponse);
    }
    let visible_text = visible_text(contract, &value);
    let expected = expected_marker(case_id).ok_or(ConversationCaseFailure::TemplateIncompatible)?;
    if !visible_text.to_ascii_uppercase().contains(expected) {
        return Err(ConversationCaseFailure::MissingExpectedText);
    }
    let reasoning = if case_id == DiagnosticCaseId::ConversationReasoning {
        if reasoning_observed(contract, &value) {
            ReasoningObservation::Observed
        } else {
            ReasoningObservation::NotObserved
        }
    } else {
        ReasoningObservation::NotApplicable
    };
    Ok(ConversationCaseAssessment {
        visible_text,
        incremental_stream_observed: false,
        terminal_observed: true,
        reasoning,
    })
}

fn assess_stream(
    contract: ApiRequestContractId,
    body: &[u8],
) -> Result<ConversationCaseAssessment, ConversationCaseFailure> {
    let records = parse_sse(body)?;
    let terminal_index = records
        .iter()
        .position(|record| stream_terminal(contract, record))
        .ok_or(ConversationCaseFailure::MissingStreamTerminal)?;
    if records.iter().take(terminal_index + 1).any(|record| {
        record
            .value
            .as_ref()
            .is_some_and(|value| is_truncated(contract, value))
    }) {
        return Err(ConversationCaseFailure::OutputTruncated);
    }
    let increments = records
        .iter()
        .enumerate()
        .filter_map(|(index, record)| stream_text_delta(contract, record).map(|text| (index, text)))
        .collect::<Vec<_>>();
    let has_invalid_increment = increments.iter().any(|(index, _)| {
        *index > terminal_index
            || (*index == terminal_index && contract != ApiRequestContractId::GeminiGenerateContent)
    });
    if increments.is_empty() || has_invalid_increment {
        return Err(ConversationCaseFailure::MissingStreamIncrement);
    }
    let visible_text = increments
        .iter()
        .map(|(_, text)| text.as_str())
        .collect::<String>();
    if !visible_text
        .to_ascii_uppercase()
        .contains(DIAGNOSTIC_STREAM_MARKER)
    {
        return Err(ConversationCaseFailure::MissingExpectedText);
    }
    Ok(ConversationCaseAssessment {
        visible_text,
        incremental_stream_observed: true,
        terminal_observed: true,
        reasoning: ReasoningObservation::NotApplicable,
    })
}

fn expected_marker(case_id: DiagnosticCaseId) -> Option<&'static str> {
    match case_id {
        DiagnosticCaseId::ConversationTextNonStreaming => Some(DIAGNOSTIC_TEXT_MARKER),
        DiagnosticCaseId::ConversationVision => Some(DIAGNOSTIC_VISION_MARKER),
        DiagnosticCaseId::ConversationReasoning => Some(DIAGNOSTIC_REASONING_MARKER),
        _ => None,
    }
}

fn visible_text(contract: ApiRequestContractId, value: &Value) -> String {
    match contract {
        ApiRequestContractId::ChatCompletions => value
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        ApiRequestContractId::Responses => value
            .get("output")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|item| item.get("content").and_then(Value::as_array))
            .flatten()
            .filter(|content| content.get("type").and_then(Value::as_str) == Some("output_text"))
            .filter_map(|content| content.get("text").and_then(Value::as_str))
            .collect(),
        ApiRequestContractId::AnthropicMessages => value
            .get("content")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .collect(),
        ApiRequestContractId::GeminiGenerateContent => value
            .pointer("/candidates/0/content/parts")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|part| part.get("thought").and_then(Value::as_bool) != Some(true))
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect(),
        _ => String::new(),
    }
}

fn is_terminal(contract: ApiRequestContractId, value: &Value) -> bool {
    match contract {
        ApiRequestContractId::ChatCompletions => value
            .pointer("/choices/0/finish_reason")
            .and_then(Value::as_str)
            .is_some(),
        ApiRequestContractId::Responses => {
            value.get("status").and_then(Value::as_str) == Some("completed")
        }
        ApiRequestContractId::AnthropicMessages => {
            value.get("stop_reason").and_then(Value::as_str).is_some()
        }
        ApiRequestContractId::GeminiGenerateContent => value
            .pointer("/candidates/0/finishReason")
            .and_then(Value::as_str)
            .is_some(),
        _ => false,
    }
}

pub(super) fn native_response_is_truncated(
    api: ChannelApiIdentity,
    stream: bool,
    body: &[u8],
) -> bool {
    let Ok(definition) = api.definition() else {
        return false;
    };
    let contract = definition.request_contract;
    if stream {
        return parse_sse(body).is_ok_and(|records| {
            records.iter().any(|record| {
                record.value.as_ref().is_some_and(|value| {
                    is_truncated(contract, value.get("response").unwrap_or(value))
                        || contract == ApiRequestContractId::AnthropicMessages
                            && value.pointer("/delta/stop_reason").and_then(Value::as_str)
                                == Some("max_tokens")
                })
            })
        });
    }
    serde_json::from_slice(body).is_ok_and(|value| is_truncated(contract, &value))
}

fn is_truncated(contract: ApiRequestContractId, value: &Value) -> bool {
    match contract {
        ApiRequestContractId::ChatCompletions => {
            value
                .pointer("/choices/0/finish_reason")
                .and_then(Value::as_str)
                == Some("length")
        }
        ApiRequestContractId::Responses => {
            value.get("status").and_then(Value::as_str) == Some("incomplete")
                || value
                    .pointer("/incomplete_details/reason")
                    .and_then(Value::as_str)
                    == Some("max_output_tokens")
        }
        ApiRequestContractId::AnthropicMessages => {
            value.get("stop_reason").and_then(Value::as_str) == Some("max_tokens")
        }
        ApiRequestContractId::GeminiGenerateContent => {
            value
                .pointer("/candidates/0/finishReason")
                .and_then(Value::as_str)
                == Some("MAX_TOKENS")
        }
        _ => false,
    }
}

fn reasoning_observed(contract: ApiRequestContractId, value: &Value) -> bool {
    match contract {
        ApiRequestContractId::ChatCompletions => {
            value
                .pointer("/choices/0/message/reasoning_content")
                .and_then(Value::as_str)
                .is_some_and(|text| !text.is_empty())
                || value
                    .pointer("/usage/completion_tokens_details/reasoning_tokens")
                    .and_then(Value::as_u64)
                    .is_some_and(|tokens| tokens > 0)
        }
        ApiRequestContractId::Responses => {
            value
                .get("output")
                .and_then(Value::as_array)
                .is_some_and(|output| {
                    output
                        .iter()
                        .any(|item| item.get("type").and_then(Value::as_str) == Some("reasoning"))
                })
                || value
                    .pointer("/usage/output_tokens_details/reasoning_tokens")
                    .and_then(Value::as_u64)
                    .is_some_and(|tokens| tokens > 0)
        }
        ApiRequestContractId::AnthropicMessages => value
            .get("content")
            .and_then(Value::as_array)
            .is_some_and(|content| {
                content.iter().any(|block| {
                    matches!(
                        block.get("type").and_then(Value::as_str),
                        Some("thinking" | "redacted_thinking")
                    )
                })
            }),
        ApiRequestContractId::GeminiGenerateContent => {
            value
                .pointer("/candidates/0/content/parts")
                .and_then(Value::as_array)
                .is_some_and(|parts| {
                    parts
                        .iter()
                        .any(|part| part.get("thought").and_then(Value::as_bool) == Some(true))
                })
                || value
                    .pointer("/usageMetadata/thoughtsTokenCount")
                    .and_then(Value::as_u64)
                    .is_some_and(|tokens| tokens > 0)
        }
        _ => false,
    }
}

struct SseRecord {
    event: Option<String>,
    data: String,
    value: Option<Value>,
}

fn parse_sse(body: &[u8]) -> Result<Vec<SseRecord>, ConversationCaseFailure> {
    let text = std::str::from_utf8(body).map_err(|_| ConversationCaseFailure::InvalidResponse)?;
    if text.trim_start().starts_with('{') {
        return Err(ConversationCaseFailure::MissingStreamIncrement);
    }
    let mut records = Vec::new();
    let mut event = None;
    let mut data = Vec::new();
    let flush =
        |records: &mut Vec<SseRecord>, event: &mut Option<String>, data: &mut Vec<String>| {
            if data.is_empty() {
                *event = None;
                return;
            }
            let data = std::mem::take(data).join("\n");
            let value = (data != "[DONE]")
                .then(|| serde_json::from_str(&data).ok())
                .flatten();
            records.push(SseRecord {
                event: event.take(),
                data,
                value,
            });
        };
    for line in text.lines() {
        if line.is_empty() {
            flush(&mut records, &mut event, &mut data);
        } else if let Some(value) = line.strip_prefix("event:") {
            event = Some(value.trim().to_string());
        } else if let Some(value) = line.strip_prefix("data:") {
            data.push(value.trim_start().to_string());
        }
    }
    flush(&mut records, &mut event, &mut data);
    if records.is_empty()
        || records
            .iter()
            .any(|record| record.data != "[DONE]" && record.value.is_none())
    {
        return Err(ConversationCaseFailure::InvalidResponse);
    }
    Ok(records)
}

fn stream_terminal(contract: ApiRequestContractId, record: &SseRecord) -> bool {
    match contract {
        ApiRequestContractId::ChatCompletions => record.data == "[DONE]",
        ApiRequestContractId::Responses => {
            record.event.as_deref() == Some("response.completed")
                || record
                    .value
                    .as_ref()
                    .and_then(|value| value.get("type"))
                    .and_then(Value::as_str)
                    == Some("response.completed")
        }
        ApiRequestContractId::AnthropicMessages => {
            record
                .value
                .as_ref()
                .and_then(|value| value.get("type"))
                .and_then(Value::as_str)
                == Some("message_stop")
        }
        ApiRequestContractId::GeminiGenerateContent => record.value.as_ref().is_some_and(|value| {
            value
                .pointer("/candidates/0/finishReason")
                .and_then(Value::as_str)
                .is_some()
        }),
        _ => false,
    }
}

fn stream_text_delta(contract: ApiRequestContractId, record: &SseRecord) -> Option<String> {
    let value = record.value.as_ref()?;
    let text = match contract {
        ApiRequestContractId::ChatCompletions => value
            .pointer("/choices/0/delta/content")
            .and_then(Value::as_str),
        ApiRequestContractId::Responses => (value.get("type").and_then(Value::as_str)
            == Some("response.output_text.delta"))
        .then(|| value.get("delta").and_then(Value::as_str))
        .flatten(),
        ApiRequestContractId::AnthropicMessages => {
            (value.pointer("/delta/type").and_then(Value::as_str) == Some("text_delta"))
                .then(|| value.pointer("/delta/text").and_then(Value::as_str))
                .flatten()
        }
        ApiRequestContractId::GeminiGenerateContent => value
            .pointer("/candidates/0/content/parts/0/text")
            .and_then(Value::as_str),
        _ => None,
    }?;
    (!text.is_empty()).then(|| text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderMap;
    use cyder_domain::channel::ChannelType;
    use std::sync::Arc;

    #[test]
    fn r105_r109_xai_native_templates_keep_chat_and_responses_budget_meanings() {
        for api_id in [
            cyder_domain::channel::ChannelApiId::ChatCompletions,
            cyder_domain::channel::ChannelApiId::Responses,
        ] {
            let api = ChannelApiIdentity {
                channel_type: ChannelType::Xai,
                api_id,
            };
            for case_id in [
                DiagnosticCaseId::ConversationTextNonStreaming,
                DiagnosticCaseId::ConversationReasoning,
            ] {
                let template = build_conversation_template(api, case_id, "grok-test").unwrap();
                assert_eq!(template.template_version, 3);
                assert_eq!(template.request["model"], "grok-test");
                if api_id == cyder_domain::channel::ChannelApiId::ChatCompletions {
                    assert_eq!(template.request["max_tokens"], TEXT_OUTPUT_TOKENS);
                    assert!(template.request.get("max_completion_tokens").is_none());
                    assert!(template.request.get("max_output_tokens").is_none());
                } else {
                    assert_eq!(template.request["max_output_tokens"], TEXT_OUTPUT_TOKENS);
                    assert!(template.request.get("max_tokens").is_none());
                    assert!(template.request.pointer("/reasoning/summary").is_none());
                }
            }
        }
    }

    fn response(body: Value) -> DiagnosticBufferedResponse {
        DiagnosticBufferedResponse {
            status: StatusCode::OK,
            headers: HeaderMap::new(),
            body: serde_json::to_vec(&body).unwrap().into(),
        }
    }

    #[test]
    fn every_registered_conversation_api_has_bounded_native_templates() {
        for channel in ChannelType::ALL {
            for definition in channel.definition().apis {
                if !definition.implements_operation(RequestOperation::Conversation) {
                    continue;
                }
                let api = ChannelApiIdentity {
                    channel_type: channel,
                    api_id: definition.id,
                };
                for case_id in [
                    DiagnosticCaseId::ConversationTextNonStreaming,
                    DiagnosticCaseId::ConversationVision,
                    DiagnosticCaseId::ConversationReasoning,
                ] {
                    let template = build_conversation_template(api, case_id, "model").unwrap();
                    assert_eq!(template.template_version, DIAGNOSTIC_TEMPLATE_VERSION);
                    assert!(!template.is_stream);
                    assert!(serde_json::to_vec(&template.request).unwrap().len() < 4_096);
                    cyder_transform::transform_request_data(
                        &cyder_transform::TransformContext::new(Arc::new(
                            cyder_domain::id::IdGenerator::new(0),
                        )),
                        template.request,
                        template.downstream_protocol,
                        definition.request_contract.wire_protocol(),
                        template.is_stream,
                    )
                    .unwrap_or_else(|failure| {
                        panic!("{channel:?}/{:?}/{case_id:?}: {failure:?}", definition.id)
                    });
                }
                let streaming = build_conversation_template(
                    api,
                    DiagnosticCaseId::ConversationTextStreaming,
                    "model",
                );
                assert_eq!(streaming.is_ok(), definition.supports_streaming);
                if let Ok(template) = streaming {
                    cyder_transform::transform_request_data(
                        &cyder_transform::TransformContext::new(Arc::new(
                            cyder_domain::id::IdGenerator::new(0),
                        )),
                        template.request,
                        template.downstream_protocol,
                        definition.request_contract.wire_protocol(),
                        template.is_stream,
                    )
                    .unwrap_or_else(|failure| {
                        panic!("{channel:?}/{:?}/streaming: {failure:?}", definition.id)
                    });
                }
            }
        }
    }

    #[test]
    fn deepseek_reasoning_probes_use_channel_effort_without_anthropic_token_budget() {
        let context =
            cyder_transform::TransformContext::new(Arc::new(cyder_domain::id::IdGenerator::new(0)));
        for api_id in [
            cyder_domain::channel::ChannelApiId::ChatCompletions,
            cyder_domain::channel::ChannelApiId::Responses,
            cyder_domain::channel::ChannelApiId::Messages,
        ] {
            let api = ChannelApiIdentity {
                channel_type: ChannelType::Deepseek,
                api_id,
            };
            let template = build_conversation_template(
                api,
                DiagnosticCaseId::ConversationReasoning,
                "deepseek-flash",
            )
            .unwrap();
            assert!(
                template
                    .request
                    .pointer("/thinking/budget_tokens")
                    .is_none()
            );
            let result = cyder_transform::assess_generation_request(
                &context,
                template.request,
                template.downstream_protocol,
                api,
                "deepseek-flash",
                false,
                cyder_domain::channel::ChannelRequestPolicy::default(),
            )
            .unwrap();
            result
                .value
                .validate_after_patch(result.value.payload())
                .unwrap();
        }
    }

    #[test]
    fn sequence_truncation_is_detected_for_every_native_stream_contract() {
        for (channel_type, api_id, body) in [
            (
                ChannelType::Deepseek,
                cyder_domain::channel::ChannelApiId::ChatCompletions,
                "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"length\"}]}\n\ndata: [DONE]\n\n",
            ),
            (
                ChannelType::Deepseek,
                cyder_domain::channel::ChannelApiId::Responses,
                "data: {\"type\":\"response.incomplete\",\"response\":{\"status\":\"incomplete\",\"incomplete_details\":{\"reason\":\"max_output_tokens\"}}}\n\n",
            ),
            (
                ChannelType::Deepseek,
                cyder_domain::channel::ChannelApiId::Messages,
                "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"max_tokens\"}}\n\n",
            ),
            (
                ChannelType::Gemini,
                cyder_domain::channel::ChannelApiId::GenerateContent,
                "data: {\"candidates\":[{\"finishReason\":\"MAX_TOKENS\"}]}\n\n",
            ),
        ] {
            assert!(native_response_is_truncated(
                ChannelApiIdentity {
                    channel_type,
                    api_id
                },
                true,
                body.as_bytes()
            ));
        }
    }

    #[test]
    fn native_non_stream_assertions_separate_visible_and_reasoning_observations() {
        let cases = [
            (
                ApiRequestContractId::ChatCompletions,
                json!({"choices":[{"message":{"content":"REASONING_OK","reasoning_content":"private"},"finish_reason":"stop"}]}),
            ),
            (
                ApiRequestContractId::Responses,
                json!({"status":"completed","output":[{"type":"reasoning","summary":[]},{"type":"message","content":[{"type":"output_text","text":"REASONING_OK"}]}]}),
            ),
            (
                ApiRequestContractId::AnthropicMessages,
                json!({"stop_reason":"end_turn","content":[{"type":"thinking","thinking":"private"},{"type":"text","text":"REASONING_OK"}]}),
            ),
            (
                ApiRequestContractId::GeminiGenerateContent,
                json!({"candidates":[{"finishReason":"STOP","content":{"parts":[{"thought":true,"text":"private"},{"text":"REASONING_OK"}]}}]}),
            ),
        ];
        for (contract, body) in cases {
            let api = ChannelType::ALL
                .into_iter()
                .flat_map(|channel| {
                    channel
                        .definition()
                        .apis
                        .iter()
                        .map(move |definition| (channel, definition))
                })
                .find(|(_, definition)| definition.request_contract == contract)
                .map(|(channel_type, definition)| ChannelApiIdentity {
                    channel_type,
                    api_id: definition.id,
                })
                .unwrap();
            let response = response(body);
            let assessment = assess_conversation_case(
                api,
                DiagnosticCaseId::ConversationReasoning,
                Ok(&response),
            )
            .unwrap();
            assert_eq!(assessment.reasoning, ReasoningObservation::Observed);
            assert_eq!(assessment.visible_text, DIAGNOSTIC_REASONING_MARKER);
        }

        let api = ChannelApiIdentity {
            channel_type: ChannelType::Openai,
            api_id: cyder_domain::channel::ChannelApiId::ChatCompletions,
        };
        let response = response(json!({
            "choices":[{"message":{"content":"REASONING_OK"},"finish_reason":"stop"}]
        }));
        assert_eq!(
            assess_conversation_case(api, DiagnosticCaseId::ConversationReasoning, Ok(&response))
                .unwrap()
                .reasoning,
            ReasoningObservation::NotObserved
        );
    }

    #[test]
    fn native_stream_assertions_require_incremental_text_and_terminal_events() {
        let fixtures = [
            (
                ApiRequestContractId::ChatCompletions,
                concat!(
                    "data: {\"choices\":[{\"delta\":{\"content\":\"STREAM_\"},\"finish_reason\":null}]}\n\n",
                    "data: {\"choices\":[{\"delta\":{\"content\":\"OK\"},\"finish_reason\":null}]}\n\n",
                    "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
                    "data: [DONE]\n\n"
                ),
            ),
            (
                ApiRequestContractId::Responses,
                concat!(
                    "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"STREAM_\"}\n\n",
                    "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"OK\"}\n\n",
                    "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\"}}\n\n"
                ),
            ),
            (
                ApiRequestContractId::AnthropicMessages,
                concat!(
                    "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"STREAM_\"}}\n\n",
                    "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"OK\"}}\n\n",
                    "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
                ),
            ),
            (
                ApiRequestContractId::GeminiGenerateContent,
                concat!(
                    "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"STREAM_\"}]}}]}\n\n",
                    "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"OK\"}]}}]}\n\n",
                    "data: {\"candidates\":[{\"finishReason\":\"STOP\",\"content\":{\"parts\":[]}}]}\n\n"
                ),
            ),
        ];
        for (contract, body) in fixtures {
            let api = ChannelType::ALL
                .into_iter()
                .flat_map(|channel| {
                    channel
                        .definition()
                        .apis
                        .iter()
                        .map(move |definition| (channel, definition))
                })
                .find(|(_, definition)| {
                    definition.request_contract == contract && definition.supports_streaming
                })
                .map(|(channel_type, definition)| ChannelApiIdentity {
                    channel_type,
                    api_id: definition.id,
                })
                .unwrap();
            let response = DiagnosticBufferedResponse {
                status: StatusCode::OK,
                headers: HeaderMap::new(),
                body: body.as_bytes().to_vec().into(),
            };
            let assessment = assess_conversation_case(
                api,
                DiagnosticCaseId::ConversationTextStreaming,
                Ok(&response),
            )
            .unwrap();
            assert!(assessment.incremental_stream_observed);
            assert!(assessment.terminal_observed);

            let buffered = DiagnosticBufferedResponse {
                status: StatusCode::OK,
                headers: HeaderMap::new(),
                body: br#"{"text":"STREAM_OK"}"#.to_vec().into(),
            };
            assert_eq!(
                assess_conversation_case(
                    api,
                    DiagnosticCaseId::ConversationTextStreaming,
                    Ok(&buffered)
                ),
                Err(ConversationCaseFailure::MissingStreamIncrement)
            );
        }
    }

    #[test]
    fn gemini_stream_accepts_text_in_the_terminal_frame() {
        let body = concat!(
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"STREAM_OK\"}]},",
            "\"finishReason\":\"STOP\"}]}\n\n"
        );

        let assessment =
            assess_stream(ApiRequestContractId::GeminiGenerateContent, body.as_bytes())
                .expect("Gemini may combine its final text and finish reason");

        assert_eq!(assessment.visible_text, DIAGNOSTIC_STREAM_MARKER);
        assert!(assessment.incremental_stream_observed);
        assert!(assessment.terminal_observed);
    }

    #[test]
    fn gemini_stream_rejects_text_after_the_terminal_frame() {
        let body = concat!(
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"STREAM_\"}]},",
            "\"finishReason\":\"STOP\"}]}\n\n",
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"OK\"}]}}]}\n\n"
        );

        assert_eq!(
            assess_stream(ApiRequestContractId::GeminiGenerateContent, body.as_bytes()),
            Err(ConversationCaseFailure::MissingStreamIncrement)
        );
    }

    #[test]
    fn truncation_and_explicit_unsupported_are_distinct() {
        let api = ChannelApiIdentity {
            channel_type: ChannelType::Openai,
            api_id: cyder_domain::channel::ChannelApiId::ChatCompletions,
        };
        let truncated = response(json!({
            "choices":[{"message":{"content":"DIAGNOSTIC_OK"},"finish_reason":"length"}]
        }));
        assert_eq!(
            assess_conversation_case(
                api,
                DiagnosticCaseId::ConversationTextNonStreaming,
                Ok(&truncated)
            ),
            Err(ConversationCaseFailure::OutputTruncated)
        );
        let unsupported = DiagnosticBufferedResponse {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            headers: HeaderMap::new(),
            body: "reasoning is unsupported".into(),
        };
        assert_eq!(
            assess_conversation_case(
                api,
                DiagnosticCaseId::ConversationReasoning,
                Ok(&unsupported)
            ),
            Err(ConversationCaseFailure::UpstreamExplicitUnsupported)
        );
    }
}
