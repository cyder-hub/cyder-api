#[cfg(test)]
use cyder_domain::{
    cost::rate_card::CurrencyCode,
    model_diagnostics::{CostCompleteness, ExactPicos},
};
use std::{collections::BTreeMap, sync::Arc, time::Duration};

use cyder_domain::{
    channel::{ApiRequestContractId, ChannelApiIdentity},
    enums::{DownstreamProtocol, RequestRecordStatus},
    model_diagnostics::{DiagnosticCaseId, DiagnosticEntryKind},
};
use serde_json::{Value, json};
use thiserror::Error;

use super::{
    conversation::{
        CONVERSATION_OUTPUT_TOKENS, native_response_contains_marker, native_response_is_truncated,
    },
    execution::{
        DiagnosticConversationInput, DiagnosticConversationOutcome, DiagnosticRequestCancellation,
        execute_diagnostic_conversation,
    },
};
use crate::{proxy::ProxyError, service::app_state::AppState};

const TOOL_NAME: &str = "diagnostic_add";
const TOOL_RESULT: i64 = 5;
const TOOL_FINAL_MARKER: &str = "TOOL_OK";
const TOOL_FINAL_PROMPT: &str = "Read the diagnostic_add result. If sum is 5, reply with exactly TOOL_OK. Do not call any more tools.";
const MULTI_TURN_SECRET: &str = "CYDER-314";
const MULTI_TURN_ACK: &str = "ACK";

#[derive(Clone)]
pub(crate) struct DiagnosticSequenceTarget {
    pub(crate) provider_id: i64,
    pub(crate) provider_version_id: i64,
    pub(crate) model_id: i64,
    pub(crate) model_version_id: i64,
    pub(crate) credential_id: i64,
    pub(crate) api: ChannelApiIdentity,
    pub(crate) downstream_protocol: DownstreamProtocol,
    pub(crate) requested_model: String,
    pub(crate) requested_patch_suffix: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub(crate) enum DiagnosticSequenceFailure {
    #[error("the first request failed")]
    FirstRequestFailed,
    #[error("the first response did not contain the expected deterministic tool call")]
    ToolAssertionFailed,
    #[error("the diagnostic was cancelled before the second request")]
    CancelledBeforeSecondRequest,
    #[error("the second request failed")]
    SecondRequestFailed,
    #[error("the final deterministic answer assertion failed")]
    FinalAssertionFailed,
    #[error("request {step} reached the diagnostic output limit")]
    OutputTruncated { step: u8 },
    #[error("the selected API does not support this diagnostic sequence")]
    UnsupportedApi,
}

#[derive(Debug)]
pub(crate) struct DiagnosticSequenceOutcome {
    pub(crate) steps: Vec<DiagnosticConversationOutcome>,
    pub(crate) failure: Option<DiagnosticSequenceFailure>,
    pub(crate) elapsed: Duration,
}

#[cfg(test)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DiagnosticSequenceSummary {
    pub(crate) request_ids: Vec<String>,
    pub(crate) request_statuses: Vec<RequestRecordStatus>,
    pub(crate) known_cost_totals: Vec<(CurrencyCode, ExactPicos)>,
    pub(crate) unknown_cost_request_count: u32,
    pub(crate) component_count: u32,
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
#[error("diagnostic sequence summary counters overflowed")]
pub(crate) struct DiagnosticSequenceSummaryError;

#[cfg(test)]
impl DiagnosticSequenceOutcome {
    pub(crate) fn succeeded(&self) -> bool {
        self.failure.is_none()
            && self.steps.len() == 2
            && self.steps.iter().all(|step| {
                step.completion
                    .as_ref()
                    .is_ok_and(|receipt| {
                        receipt.request_status == RequestRecordStatus::Success
                            && matches!(
                                receipt.persistence,
                                crate::service::request_evidence::RequestCompletionPersistence::Inserted
                                    | crate::service::request_evidence::RequestCompletionPersistence::AlreadyPersisted
                            )
                    })
            })
    }

    pub(crate) fn summary(
        &self,
    ) -> Result<DiagnosticSequenceSummary, DiagnosticSequenceSummaryError> {
        let mut request_ids = Vec::new();
        let mut request_statuses = Vec::new();
        let mut known_cost_totals = BTreeMap::<CurrencyCode, ExactPicos>::new();
        let mut unknown_cost_request_count = 0u32;
        let mut component_count = 0u32;
        for step in &self.steps {
            request_ids.push(step.request_id.clone());
            let Ok(receipt) = &step.completion else {
                unknown_cost_request_count = unknown_cost_request_count
                    .checked_add(1)
                    .ok_or(DiagnosticSequenceSummaryError)?;
                continue;
            };
            request_statuses.push(receipt.request_status);
            let mut request_unknown = receipt.cost.completeness != CostCompleteness::Complete
                || receipt.cost.unknown_component_count > 0
                || receipt.cost.incomplete_component_count > 0
                || matches!(
                    receipt.persistence,
                    crate::service::request_evidence::RequestCompletionPersistence::Failed { .. }
                );
            component_count = component_count
                .checked_add(u32::from(receipt.cost.component_count))
                .ok_or(DiagnosticSequenceSummaryError)?;
            match (receipt.cost.currency.clone(), receipt.cost.amount_picos) {
                (Some(currency), Some(amount)) => {
                    let total = known_cost_totals
                        .entry(currency)
                        .or_insert(ExactPicos::ZERO);
                    *total = total
                        .checked_add(amount)
                        .map_err(|_| DiagnosticSequenceSummaryError)?;
                }
                _ => request_unknown = true,
            }
            if request_unknown {
                unknown_cost_request_count = unknown_cost_request_count
                    .checked_add(1)
                    .ok_or(DiagnosticSequenceSummaryError)?;
            }
        }
        Ok(DiagnosticSequenceSummary {
            request_ids,
            request_statuses,
            known_cost_totals: known_cost_totals.into_iter().collect(),
            unknown_cost_request_count,
            component_count,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
struct NativeToolCall {
    id: String,
    arguments: Value,
    native_history: Value,
}

pub(crate) async fn execute_tool_sequence(
    app_state: Arc<AppState>,
    target: DiagnosticSequenceTarget,
    is_stream: bool,
    cancellation: DiagnosticRequestCancellation,
    completion_timeout: Duration,
) -> DiagnosticSequenceOutcome {
    let started = std::time::Instant::now();
    let case_id = if is_stream {
        DiagnosticCaseId::ConversationToolStreaming
    } else {
        DiagnosticCaseId::ConversationToolNonStreaming
    };
    let Some(first_request) =
        build_first_tool_request(target.api, &target.requested_model, is_stream)
    else {
        return sequence_failure(
            started,
            Vec::new(),
            DiagnosticSequenceFailure::UnsupportedApi,
        );
    };
    let mut steps = Vec::with_capacity(2);
    let first = execute_step(
        Arc::clone(&app_state),
        &target,
        case_id,
        is_stream,
        1,
        first_request,
        cancellation.clone(),
        completion_timeout,
    )
    .await;
    let Ok(first) = first else {
        return sequence_failure(
            started,
            steps,
            DiagnosticSequenceFailure::FirstRequestFailed,
        );
    };
    let tool_call = first
        .response
        .as_ref()
        .ok()
        .and_then(|response| parse_tool_call(target.api, is_stream, &response.body).ok());
    let first_succeeded = step_succeeded(&first);
    let first_truncated = first
        .response
        .as_ref()
        .is_ok_and(|response| native_response_is_truncated(target.api, is_stream, &response.body));
    steps.push(first);
    if !first_succeeded {
        return sequence_failure(
            started,
            steps,
            DiagnosticSequenceFailure::FirstRequestFailed,
        );
    }
    if first_truncated {
        return sequence_failure(
            started,
            steps,
            DiagnosticSequenceFailure::OutputTruncated { step: 1 },
        );
    }
    let Some(tool_call) = tool_call else {
        return sequence_failure(
            started,
            steps,
            DiagnosticSequenceFailure::ToolAssertionFailed,
        );
    };
    if tool_call.arguments != json!({"left":2,"right":3}) {
        return sequence_failure(
            started,
            steps,
            DiagnosticSequenceFailure::ToolAssertionFailed,
        );
    }
    #[cfg(test)]
    cancellation.wait_before_second_request_for_test().await;
    if cancellation.is_cancelled() {
        return sequence_failure(
            started,
            steps,
            DiagnosticSequenceFailure::CancelledBeforeSecondRequest,
        );
    }
    let Some(second_request) =
        build_second_tool_request(target.api, &target.requested_model, is_stream, &tool_call)
    else {
        return sequence_failure(started, steps, DiagnosticSequenceFailure::UnsupportedApi);
    };
    let second = execute_step(
        app_state,
        &target,
        case_id,
        is_stream,
        2,
        second_request,
        cancellation,
        completion_timeout,
    )
    .await;
    let Ok(second) = second else {
        return sequence_failure(
            started,
            steps,
            DiagnosticSequenceFailure::SecondRequestFailed,
        );
    };
    let second_succeeded = step_succeeded(&second);
    let second_truncated = second
        .response
        .as_ref()
        .is_ok_and(|response| native_response_is_truncated(target.api, is_stream, &response.body));
    let final_assertion = second.response.as_ref().is_ok_and(|response| {
        native_response_contains_marker(target.api, is_stream, response, TOOL_FINAL_MARKER)
    });
    steps.push(second);
    if !second_succeeded {
        return sequence_failure(
            started,
            steps,
            DiagnosticSequenceFailure::SecondRequestFailed,
        );
    }
    if second_truncated {
        return sequence_failure(
            started,
            steps,
            DiagnosticSequenceFailure::OutputTruncated { step: 2 },
        );
    }
    if !final_assertion {
        return sequence_failure(
            started,
            steps,
            DiagnosticSequenceFailure::FinalAssertionFailed,
        );
    }
    DiagnosticSequenceOutcome {
        steps,
        failure: None,
        elapsed: started.elapsed(),
    }
}

pub(crate) async fn execute_multi_turn_sequence(
    app_state: Arc<AppState>,
    target: DiagnosticSequenceTarget,
    cancellation: DiagnosticRequestCancellation,
    completion_timeout: Duration,
) -> DiagnosticSequenceOutcome {
    let started = std::time::Instant::now();
    let Some(first_request) = build_multi_turn_first(target.api, &target.requested_model) else {
        return sequence_failure(
            started,
            Vec::new(),
            DiagnosticSequenceFailure::UnsupportedApi,
        );
    };
    let mut steps = Vec::with_capacity(2);
    let first = execute_step(
        Arc::clone(&app_state),
        &target,
        DiagnosticCaseId::ConversationMultiTurn,
        false,
        1,
        first_request,
        cancellation.clone(),
        completion_timeout,
    )
    .await;
    let Ok(first) = first else {
        return sequence_failure(
            started,
            steps,
            DiagnosticSequenceFailure::FirstRequestFailed,
        );
    };
    let history = first.response.as_ref().ok().and_then(|response| {
        parse_multi_turn_history(target.api, &response.body)
            .filter(|(_, text)| text.to_ascii_uppercase().contains(MULTI_TURN_ACK))
            .map(|(history, _)| history)
    });
    let first_succeeded = step_succeeded(&first);
    let first_truncated = first
        .response
        .as_ref()
        .is_ok_and(|response| native_response_is_truncated(target.api, false, &response.body));
    steps.push(first);
    if !first_succeeded {
        return sequence_failure(
            started,
            steps,
            DiagnosticSequenceFailure::FirstRequestFailed,
        );
    }
    if first_truncated {
        return sequence_failure(
            started,
            steps,
            DiagnosticSequenceFailure::OutputTruncated { step: 1 },
        );
    }
    let Some(history) = history else {
        return sequence_failure(
            started,
            steps,
            DiagnosticSequenceFailure::FinalAssertionFailed,
        );
    };
    #[cfg(test)]
    cancellation.wait_before_second_request_for_test().await;
    if cancellation.is_cancelled() {
        return sequence_failure(
            started,
            steps,
            DiagnosticSequenceFailure::CancelledBeforeSecondRequest,
        );
    }
    let Some(second_request) =
        build_multi_turn_second(target.api, &target.requested_model, history)
    else {
        return sequence_failure(started, steps, DiagnosticSequenceFailure::UnsupportedApi);
    };
    let second = execute_step(
        app_state,
        &target,
        DiagnosticCaseId::ConversationMultiTurn,
        false,
        2,
        second_request,
        cancellation,
        completion_timeout,
    )
    .await;
    let Ok(second) = second else {
        return sequence_failure(
            started,
            steps,
            DiagnosticSequenceFailure::SecondRequestFailed,
        );
    };
    let second_succeeded = step_succeeded(&second);
    let second_truncated = second
        .response
        .as_ref()
        .is_ok_and(|response| native_response_is_truncated(target.api, false, &response.body));
    let final_assertion = second.response.as_ref().is_ok_and(|response| {
        native_response_contains_marker(target.api, false, response, MULTI_TURN_SECRET)
    });
    steps.push(second);
    if !second_succeeded {
        return sequence_failure(
            started,
            steps,
            DiagnosticSequenceFailure::SecondRequestFailed,
        );
    }
    if second_truncated {
        return sequence_failure(
            started,
            steps,
            DiagnosticSequenceFailure::OutputTruncated { step: 2 },
        );
    }
    if !final_assertion {
        return sequence_failure(
            started,
            steps,
            DiagnosticSequenceFailure::FinalAssertionFailed,
        );
    }
    DiagnosticSequenceOutcome {
        steps,
        failure: None,
        elapsed: started.elapsed(),
    }
}

async fn execute_step(
    app_state: Arc<AppState>,
    target: &DiagnosticSequenceTarget,
    case_id: DiagnosticCaseId,
    is_stream: bool,
    step_ordinal: u8,
    request: Value,
    cancellation: DiagnosticRequestCancellation,
    completion_timeout: Duration,
) -> Result<DiagnosticConversationOutcome, ProxyError> {
    execute_diagnostic_conversation(
        app_state,
        DiagnosticConversationInput {
            entry_kind: DiagnosticEntryKind::ModelAdvanced,
            case_id,
            provider_id: target.provider_id,
            provider_version_id: target.provider_version_id,
            model_id: target.model_id,
            model_version_id: target.model_version_id,
            credential_id: target.credential_id,
            api: target.api,
            downstream_protocol: target.downstream_protocol,
            is_stream,
            requested_patch_suffix: target.requested_patch_suffix.clone(),
            step_ordinal,
            request,
            completion_deadline: tokio::time::Instant::now() + completion_timeout,
            cancellation,
        },
    )
    .await
    .map_err(|error| {
        ProxyError::gateway(
            cyder_domain::enums::ProxyErrorCode::ServerError,
            cyder_domain::enums::ExecutionStage::Receive,
            crate::proxy::ResponseVisibility::NotVisible,
            None,
            error.to_string(),
        )
    })
}

fn step_succeeded(step: &DiagnosticConversationOutcome) -> bool {
    step.response
        .as_ref()
        .is_ok_and(|response| response.status.is_success())
        && step
            .completion
            .as_ref()
            .is_ok_and(|receipt| receipt.request_status == RequestRecordStatus::Success)
}

fn sequence_failure(
    started: std::time::Instant,
    steps: Vec<DiagnosticConversationOutcome>,
    failure: DiagnosticSequenceFailure,
) -> DiagnosticSequenceOutcome {
    DiagnosticSequenceOutcome {
        steps,
        failure: Some(failure),
        elapsed: started.elapsed(),
    }
}

fn build_first_tool_request(
    api: ChannelApiIdentity,
    model: &str,
    is_stream: bool,
) -> Option<Value> {
    let contract = conversation_contract(api)?;
    let prompt = "Call diagnostic_add exactly once with left=2 and right=3.";
    Some(match contract {
        ApiRequestContractId::ChatCompletions => json!({
            "model":model,"messages":[{"role":"user","content":prompt}],"stream":is_stream,
            "max_tokens":CONVERSATION_OUTPUT_TOKENS,
            "tools":[{"type":"function","function":{"name":TOOL_NAME,"description":"Add two integers","parameters":tool_schema()}}]
        }),
        ApiRequestContractId::Responses => json!({
            "model":model,"input":prompt,"stream":is_stream,"max_output_tokens":CONVERSATION_OUTPUT_TOKENS,
            "tools":[{"type":"function","name":TOOL_NAME,"description":"Add two integers","parameters":tool_schema()}]
        }),
        ApiRequestContractId::AnthropicMessages => json!({
            "model":model,"messages":[{"role":"user","content":prompt}],"stream":is_stream,"max_tokens":CONVERSATION_OUTPUT_TOKENS,
            "tools":[{"name":TOOL_NAME,"description":"Add two integers","input_schema":tool_schema()}]
        }),
        ApiRequestContractId::GeminiGenerateContent => json!({
            "contents":[{"role":"user","parts":[{"text":prompt}]}],
            "tools":[{"functionDeclarations":[{"name":TOOL_NAME,"description":"Add two integers","parameters":tool_schema()}]}],
            "generationConfig":{"maxOutputTokens":CONVERSATION_OUTPUT_TOKENS}
        }),
        _ => return None,
    })
}

fn tool_schema() -> Value {
    json!({
        "type":"object",
        "properties":{"left":{"type":"integer"},"right":{"type":"integer"}},
        "required":["left","right"],
        "additionalProperties":false
    })
}

fn parse_tool_call(
    api: ChannelApiIdentity,
    is_stream: bool,
    body: &[u8],
) -> Result<NativeToolCall, ()> {
    let contract = conversation_contract(api).ok_or(())?;
    if is_stream {
        parse_stream_tool_call(contract, body)
    } else {
        let value: Value = serde_json::from_slice(body).map_err(|_| ())?;
        parse_non_stream_tool_call(contract, &value)
    }
}

fn parse_non_stream_tool_call(
    contract: ApiRequestContractId,
    value: &Value,
) -> Result<NativeToolCall, ()> {
    let count =
        match contract {
            ApiRequestContractId::ChatCompletions => value
                .pointer("/choices/0/message/tool_calls")
                .and_then(Value::as_array)
                .map_or(0, Vec::len),
            ApiRequestContractId::Responses => value
                .get("output")
                .and_then(Value::as_array)
                .map_or(0, |items| {
                    items
                        .iter()
                        .filter(|item| item["type"] == "function_call")
                        .count()
                }),
            ApiRequestContractId::AnthropicMessages => value
                .get("content")
                .and_then(Value::as_array)
                .map_or(0, |items| {
                    items
                        .iter()
                        .filter(|item| item["type"] == "tool_use")
                        .count()
                }),
            ApiRequestContractId::GeminiGenerateContent => value
                .pointer("/candidates/0/content/parts")
                .and_then(Value::as_array)
                .map_or(0, |items| {
                    items
                        .iter()
                        .filter(|item| item.get("functionCall").is_some())
                        .count()
                }),
            _ => return Err(()),
        };
    if count != 1 {
        return Err(());
    }
    let (id, name, arguments, native_history) = match contract {
        ApiRequestContractId::ChatCompletions => {
            let message = value.pointer("/choices/0/message").ok_or(())?.clone();
            let call = message.pointer("/tool_calls/0").ok_or(())?;
            (
                call.get("id")
                    .and_then(Value::as_str)
                    .ok_or(())?
                    .to_string(),
                call.pointer("/function/name")
                    .and_then(Value::as_str)
                    .ok_or(())?
                    .to_string(),
                parse_arguments(call.pointer("/function/arguments").ok_or(())?)?,
                message,
            )
        }
        ApiRequestContractId::Responses => {
            let output = value.get("output").and_then(Value::as_array).ok_or(())?;
            let call = output
                .iter()
                .find(|item| item.get("type").and_then(Value::as_str) == Some("function_call"))
                .ok_or(())?;
            (
                call.get("call_id")
                    .and_then(Value::as_str)
                    .ok_or(())?
                    .to_string(),
                call.get("name")
                    .and_then(Value::as_str)
                    .ok_or(())?
                    .to_string(),
                parse_arguments(call.get("arguments").ok_or(())?)?,
                Value::Array(output.clone()),
            )
        }
        ApiRequestContractId::AnthropicMessages => {
            let content = value.get("content").and_then(Value::as_array).ok_or(())?;
            let call = content
                .iter()
                .find(|item| item.get("type").and_then(Value::as_str) == Some("tool_use"))
                .ok_or(())?;
            (
                call.get("id")
                    .and_then(Value::as_str)
                    .ok_or(())?
                    .to_string(),
                call.get("name")
                    .and_then(Value::as_str)
                    .ok_or(())?
                    .to_string(),
                call.get("input").cloned().ok_or(())?,
                Value::Array(content.clone()),
            )
        }
        ApiRequestContractId::GeminiGenerateContent => {
            let content = value.pointer("/candidates/0/content").ok_or(())?.clone();
            let call = content
                .get("parts")
                .and_then(Value::as_array)
                .and_then(|parts| {
                    parts
                        .iter()
                        .find_map(|part| part.get("functionCall").map(|call| (part, call)))
                })
                .ok_or(())?;
            (
                call.1
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("diagnostic-call")
                    .to_string(),
                call.1
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or(())?
                    .to_string(),
                call.1.get("args").cloned().ok_or(())?,
                content,
            )
        }
        _ => return Err(()),
    };
    if name != TOOL_NAME || arguments != json!({"left":2,"right":3}) {
        return Err(());
    }
    Ok(NativeToolCall {
        id,
        arguments,
        native_history,
    })
}

fn parse_stream_tool_call(
    contract: ApiRequestContractId,
    body: &[u8],
) -> Result<NativeToolCall, ()> {
    let values = sse_values(body)?;
    match contract {
        ApiRequestContractId::ChatCompletions => {
            let mut id = None;
            let mut name = None;
            let mut arguments = String::new();
            let mut reasoning = String::new();
            let mut reasoning_observed = false;
            let mut content = String::new();
            for value in &values {
                let delta = value.pointer("/choices/0/delta").unwrap_or(&Value::Null);
                if let Some(text) = delta.get("content").and_then(Value::as_str) {
                    content.push_str(text);
                }
                if let Some(text) = delta.get("reasoning_content").and_then(Value::as_str) {
                    reasoning_observed = true;
                    reasoning.push_str(text);
                }
                if let Some(call) = delta.pointer("/tool_calls/0") {
                    if delta["tool_calls"]
                        .as_array()
                        .is_none_or(|calls| calls.len() != 1)
                        || call.get("index").and_then(Value::as_u64).unwrap_or(0) != 0
                        || call.get("id").and_then(Value::as_str).is_some_and(|next| {
                            id.as_deref().is_some_and(|current| current != next)
                        })
                    {
                        return Err(());
                    }
                    id = call
                        .get("id")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .or(id);
                    name = call
                        .pointer("/function/name")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .or(name);
                    if let Some(fragment) =
                        call.pointer("/function/arguments").and_then(Value::as_str)
                    {
                        arguments.push_str(fragment);
                    }
                }
            }
            let id = id.ok_or(())?;
            let name = name.ok_or(())?;
            let arguments: Value = serde_json::from_str(&arguments).map_err(|_| ())?;
            let mut history = json!({"role":"assistant","content":null,"tool_calls":[{
                "id":id,"type":"function","function":{"name":name,"arguments":arguments.to_string()}
            }]});
            if reasoning_observed {
                history["reasoning_content"] = Value::String(reasoning);
            }
            if !content.is_empty() {
                history["content"] = Value::String(content);
            }
            parse_non_stream_tool_call(
                contract,
                &json!({"choices":[{"message":history,"finish_reason":"tool_calls"}]}),
            )
        }
        ApiRequestContractId::Responses => values
            .iter()
            .rev()
            .find_map(|value| value.pointer("/response/output").cloned())
            .and_then(|output| {
                parse_non_stream_tool_call(contract, &json!({"status":"completed","output":output}))
                    .ok()
            })
            .ok_or(()),
        ApiRequestContractId::AnthropicMessages => {
            let mut blocks = BTreeMap::<u64, Value>::new();
            let mut json_fragments = BTreeMap::<u64, String>::new();
            for value in &values {
                let index = value.get("index").and_then(Value::as_u64).unwrap_or(0);
                match value.get("type").and_then(Value::as_str) {
                    Some("content_block_start") => {
                        if let Some(block) = value.get("content_block") {
                            blocks.insert(index, block.clone());
                        }
                    }
                    Some("content_block_delta") => {
                        if let Some(fragment) =
                            value.pointer("/delta/partial_json").and_then(Value::as_str)
                        {
                            json_fragments.entry(index).or_default().push_str(fragment);
                        }
                        if let Some(text) = value.pointer("/delta/thinking").and_then(Value::as_str)
                            && let Some(block) = blocks.get_mut(&index)
                        {
                            let current = block
                                .get("thinking")
                                .and_then(Value::as_str)
                                .unwrap_or_default();
                            block["thinking"] = Value::String(format!("{current}{text}"));
                        }
                        if let Some(signature) =
                            value.pointer("/delta/signature").and_then(Value::as_str)
                            && let Some(block) = blocks.get_mut(&index)
                        {
                            block["signature"] = Value::String(signature.to_string());
                        }
                    }
                    _ => {}
                }
            }
            for (index, fragment) in json_fragments {
                if let Some(block) = blocks.get_mut(&index) {
                    block["input"] = serde_json::from_str(&fragment).map_err(|_| ())?;
                }
            }
            let content = blocks.into_values().collect::<Vec<_>>();
            parse_non_stream_tool_call(
                contract,
                &json!({"stop_reason":"tool_use","content":content}),
            )
        }
        ApiRequestContractId::GeminiGenerateContent => values
            .iter()
            .rev()
            .find_map(|value| value.pointer("/candidates/0/content").cloned())
            .and_then(|content| {
                parse_non_stream_tool_call(
                    contract,
                    &json!({"candidates":[{"finishReason":"STOP","content":content}]}),
                )
                .ok()
            })
            .ok_or(()),
        _ => Err(()),
    }
}

fn parse_arguments(value: &Value) -> Result<Value, ()> {
    match value {
        Value::String(arguments) => serde_json::from_str(arguments).map_err(|_| ()),
        Value::Object(_) => Ok(value.clone()),
        _ => Err(()),
    }
}

fn build_second_tool_request(
    api: ChannelApiIdentity,
    model: &str,
    is_stream: bool,
    call: &NativeToolCall,
) -> Option<Value> {
    let prompt = "Call diagnostic_add exactly once with left=2 and right=3.";
    let mut request = match conversation_contract(api)? {
        ApiRequestContractId::ChatCompletions => json!({
            "model":model,"stream":is_stream,"max_tokens":CONVERSATION_OUTPUT_TOKENS,
            "messages":[
                {"role":"user","content":prompt},
                call.native_history,
                {"role":"tool","tool_call_id":call.id,"content":json!({"sum":TOOL_RESULT}).to_string()},
                {"role":"user","content":TOOL_FINAL_PROMPT}
            ]
        }),
        ApiRequestContractId::Responses => {
            let mut input =
                vec![json!({"role":"user","content":[{"type":"input_text","text":prompt}]})];
            input.extend(call.native_history.as_array()?.iter().cloned());
            input.push(json!({"type":"function_call_output","call_id":call.id,"output":json!({"sum":TOOL_RESULT}).to_string()}));
            input.push(
                json!({"role":"user","content":[{"type":"input_text","text":TOOL_FINAL_PROMPT}]}),
            );
            json!({"model":model,"input":input,"stream":is_stream,"max_output_tokens":CONVERSATION_OUTPUT_TOKENS})
        }
        ApiRequestContractId::AnthropicMessages => json!({
            "model":model,"stream":is_stream,"max_tokens":CONVERSATION_OUTPUT_TOKENS,
            "messages":[
                {"role":"user","content":prompt},
                {"role":"assistant","content":call.native_history},
                {"role":"user","content":[
                    {"type":"tool_result","tool_use_id":call.id,"content":json!({"sum":TOOL_RESULT}).to_string()},
                    {"type":"text","text":TOOL_FINAL_PROMPT}
                ]}
            ]
        }),
        ApiRequestContractId::GeminiGenerateContent => json!({
            "contents":[
                {"role":"user","parts":[{"text":prompt}]},
                call.native_history,
                {"role":"user","parts":[
                    {"functionResponse":{"id":call.id,"name":TOOL_NAME,"response":{"sum":TOOL_RESULT}}},
                    {"text":TOOL_FINAL_PROMPT}
                ]}
            ],
            "generationConfig":{"maxOutputTokens":CONVERSATION_OUTPUT_TOKENS}
        }),
        _ => return None,
    };
    let first = build_first_tool_request(api, model, is_stream)?;
    request["tools"] = first["tools"].clone();
    Some(request)
}

fn build_multi_turn_first(api: ChannelApiIdentity, model: &str) -> Option<Value> {
    let prompt = format!("Remember the code {MULTI_TURN_SECRET}. Reply with exactly ACK.");
    Some(basic_request(api, model, prompt, Vec::new())?)
}

fn build_multi_turn_second(api: ChannelApiIdentity, model: &str, history: Value) -> Option<Value> {
    let first = format!("Remember the code {MULTI_TURN_SECRET}. Reply with exactly ACK.");
    let question = "What code did I ask you to remember? Reply with only that code.";
    basic_request(
        api,
        model,
        first,
        vec![history, Value::String(question.into())],
    )
}

fn basic_request(
    api: ChannelApiIdentity,
    model: &str,
    first_prompt: String,
    history_and_question: Vec<Value>,
) -> Option<Value> {
    let contract = conversation_contract(api)?;
    if history_and_question.is_empty() {
        return Some(match contract {
            ApiRequestContractId::ChatCompletions => {
                json!({"model":model,"messages":[{"role":"user","content":first_prompt}],"stream":false,"max_tokens":CONVERSATION_OUTPUT_TOKENS})
            }
            ApiRequestContractId::Responses => {
                json!({"model":model,"input":first_prompt,"stream":false,"max_output_tokens":CONVERSATION_OUTPUT_TOKENS})
            }
            ApiRequestContractId::AnthropicMessages => {
                json!({"model":model,"messages":[{"role":"user","content":first_prompt}],"stream":false,"max_tokens":CONVERSATION_OUTPUT_TOKENS})
            }
            ApiRequestContractId::GeminiGenerateContent => {
                json!({"contents":[{"role":"user","parts":[{"text":first_prompt}]}],"generationConfig":{"maxOutputTokens":CONVERSATION_OUTPUT_TOKENS}})
            }
            _ => return None,
        });
    }
    let history = history_and_question.first()?.clone();
    let question = history_and_question.get(1)?.as_str()?;
    Some(match contract {
        ApiRequestContractId::ChatCompletions => {
            json!({"model":model,"messages":[{"role":"user","content":first_prompt},history,{"role":"user","content":question}],"stream":false,"max_tokens":CONVERSATION_OUTPUT_TOKENS})
        }
        ApiRequestContractId::Responses => {
            let mut input =
                vec![json!({"role":"user","content":[{"type":"input_text","text":first_prompt}]})];
            input.extend(history.as_array()?.iter().cloned());
            input.push(json!({"role":"user","content":[{"type":"input_text","text":question}]}));
            json!({"model":model,"input":input,"stream":false,"max_output_tokens":CONVERSATION_OUTPUT_TOKENS})
        }
        ApiRequestContractId::AnthropicMessages => {
            json!({"model":model,"messages":[{"role":"user","content":first_prompt},{"role":"assistant","content":history},{"role":"user","content":question}],"stream":false,"max_tokens":CONVERSATION_OUTPUT_TOKENS})
        }
        ApiRequestContractId::GeminiGenerateContent => {
            json!({"contents":[{"role":"user","parts":[{"text":first_prompt}]},history,{"role":"user","parts":[{"text":question}]}],"generationConfig":{"maxOutputTokens":CONVERSATION_OUTPUT_TOKENS}})
        }
        _ => return None,
    })
}

fn parse_multi_turn_history(api: ChannelApiIdentity, body: &[u8]) -> Option<(Value, String)> {
    let value: Value = serde_json::from_slice(body).ok()?;
    let contract = conversation_contract(api)?;
    match contract {
        ApiRequestContractId::ChatCompletions => {
            let message = value.pointer("/choices/0/message")?.clone();
            let text = message.get("content")?.as_str()?.to_string();
            Some((message, text))
        }
        ApiRequestContractId::Responses => {
            let output = value.get("output")?.as_array()?.clone();
            let text = output
                .iter()
                .filter(|item| item["type"] == "message" && item["role"] == "assistant")
                .filter_map(|item| item.get("content").and_then(Value::as_array))
                .flatten()
                .filter(|content| content["type"] == "output_text")
                .filter_map(|content| content.get("text").and_then(Value::as_str))
                .collect::<String>();
            Some((Value::Array(output), text))
        }
        ApiRequestContractId::AnthropicMessages => {
            let content = value.get("content")?.as_array()?.clone();
            let text = content
                .iter()
                .filter_map(|block| block.get("text").and_then(Value::as_str))
                .collect::<String>();
            Some((Value::Array(content), text))
        }
        ApiRequestContractId::GeminiGenerateContent => {
            let content = value.pointer("/candidates/0/content")?.clone();
            let text = content
                .get("parts")?
                .as_array()?
                .iter()
                .filter(|part| part.get("thought").and_then(Value::as_bool) != Some(true))
                .filter_map(|part| part.get("text").and_then(Value::as_str))
                .collect::<String>();
            Some((content, text))
        }
        _ => None,
    }
}

fn conversation_contract(api: ChannelApiIdentity) -> Option<ApiRequestContractId> {
    let definition = api.definition().ok()?;
    (definition.implements_operation(cyder_domain::enums::RequestOperation::Conversation))
        .then_some(definition.request_contract)
}

fn sse_values(body: &[u8]) -> Result<Vec<Value>, ()> {
    let text = std::str::from_utf8(body).map_err(|_| ())?;
    let values = text
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .map(str::trim)
        .filter(|data| !data.is_empty() && *data != "[DONE]")
        .map(|data| serde_json::from_str(data).map_err(|_| ()))
        .collect::<Result<Vec<_>, _>>()?;
    (!values.is_empty()).then_some(values).ok_or(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proxy::direct_execution_regression::images::{ImageRouterFixture, MockUpstream};
    use cyder_database::{
        model_diagnostics::DiagnosticSettingsRepository, provider::ProviderApiKeyRepository,
    };
    use cyder_domain::{
        channel::{ChannelApiId, ChannelType},
        model::{ModelCapability, ModelCapabilitySet},
    };

    fn api(channel_type: ChannelType, api_id: ChannelApiId) -> ChannelApiIdentity {
        ChannelApiIdentity {
            channel_type,
            api_id,
        }
    }

    #[test]
    fn non_stream_tool_history_preserves_native_correlation_and_private_items() {
        let cases = [
            (
                api(ChannelType::Openai, ChannelApiId::ChatCompletions),
                json!({"choices":[{"message":{"role":"assistant","reasoning_content":"private","tool_calls":[{"id":"call-1","type":"function","function":{"name":TOOL_NAME,"arguments":"{\"left\":2,\"right\":3}"}}]},"finish_reason":"tool_calls"}]}),
                "call-1",
            ),
            (
                api(ChannelType::Openai, ChannelApiId::Responses),
                json!({"status":"completed","output":[{"type":"reasoning","id":"rs-1","encrypted_content":"opaque","summary":[]},{"type":"function_call","id":"fc-1","call_id":"call-2","name":TOOL_NAME,"arguments":"{\"left\":2,\"right\":3}"}]}),
                "call-2",
            ),
            (
                api(ChannelType::Anthropic, ChannelApiId::Messages),
                json!({"stop_reason":"tool_use","content":[{"type":"thinking","thinking":"private","signature":"sig-1"},{"type":"tool_use","id":"call-3","name":TOOL_NAME,"input":{"left":2,"right":3}}]}),
                "call-3",
            ),
            (
                api(ChannelType::Gemini, ChannelApiId::GenerateContent),
                json!({"candidates":[{"finishReason":"STOP","content":{"role":"model","parts":[{"thought":true,"text":"private"},{"functionCall":{"id":"call-4","name":TOOL_NAME,"args":{"left":2,"right":3}},"thoughtSignature":"sig-4"}]}}]}),
                "call-4",
            ),
        ];
        for (api, response, expected_id) in cases {
            let first = build_first_tool_request(api, "model", false).unwrap();
            assert!(first.get("tool_choice").is_none());
            assert!(first.get("toolConfig").is_none());
            let contract = conversation_contract(api).unwrap();
            cyder_transform::transform_request_data(
                &cyder_transform::TransformContext::new(Arc::new(
                    cyder_domain::id::IdGenerator::new(0),
                )),
                first,
                match contract {
                    ApiRequestContractId::ChatCompletions => DownstreamProtocol::Openai,
                    ApiRequestContractId::Responses => DownstreamProtocol::Responses,
                    ApiRequestContractId::AnthropicMessages => DownstreamProtocol::Anthropic,
                    ApiRequestContractId::GeminiGenerateContent => DownstreamProtocol::Gemini,
                    _ => unreachable!(),
                },
                contract.wire_protocol(),
                false,
            )
            .unwrap();
            let call = parse_non_stream_tool_call(contract, &response).unwrap();
            assert_eq!(call.id, expected_id);
            let second = build_second_tool_request(api, "model", false, &call).unwrap();
            cyder_transform::transform_request_data(
                &cyder_transform::TransformContext::new(Arc::new(
                    cyder_domain::id::IdGenerator::new(0),
                )),
                second.clone(),
                match contract {
                    ApiRequestContractId::ChatCompletions => DownstreamProtocol::Openai,
                    ApiRequestContractId::Responses => DownstreamProtocol::Responses,
                    ApiRequestContractId::AnthropicMessages => DownstreamProtocol::Anthropic,
                    ApiRequestContractId::GeminiGenerateContent => DownstreamProtocol::Gemini,
                    _ => unreachable!(),
                },
                contract.wire_protocol(),
                false,
            )
            .unwrap_or_else(|failure| panic!("{contract:?}: {failure:?}"));
            let encoded = second.to_string();
            assert!(encoded.contains(expected_id));
            if expected_id != "call-1" {
                assert!(encoded.contains("sig-") || encoded.contains("opaque"));
            }
        }
    }

    #[test]
    fn streaming_tool_arguments_must_assemble_before_the_mock_runs() {
        let api = api(ChannelType::Openai, ChannelApiId::ChatCompletions);
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call-stream\",\"type\":\"function\",\"function\":{\"name\":\"diagnostic_add\",\"arguments\":\"{\\\"left\\\":2,\"}}]},\"finish_reason\":null}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"right\\\":3}\"}}]},\"finish_reason\":null}]}\n\n",
            "data: [DONE]\n\n"
        );
        let call = parse_tool_call(api, true, body.as_bytes()).unwrap();
        assert_eq!(call.arguments, json!({"left":2,"right":3}));
        assert_eq!(call.id, "call-stream");
        let with_empty_thought = format!(
            "data: {{\"choices\":[{{\"delta\":{{\"reasoning_content\":\"\",\"content\":\"Calling the tool.\"}}}}]}}\n\n{body}"
        );
        let call = parse_tool_call(api, true, with_empty_thought.as_bytes()).unwrap();
        assert_eq!(call.native_history["reasoning_content"], "");
        assert_eq!(call.native_history["content"], "Calling the tool.");
    }

    #[test]
    fn streaming_native_histories_keep_responses_reasoning_anthropic_signature_and_gemini_signature()
     {
        let cases = [
            (
                api(ChannelType::Openai, ChannelApiId::Responses),
                concat!(
                    "event: response.completed\n",
                    "data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"output\":[{\"type\":\"reasoning\",\"id\":\"rs-stream\",\"encrypted_content\":\"opaque-stream\",\"summary\":[]},{\"type\":\"function_call\",\"id\":\"fc-stream\",\"call_id\":\"call-responses\",\"name\":\"diagnostic_add\",\"arguments\":\"{\\\"left\\\":2,\\\"right\\\":3}\"}]}}\n\n"
                ),
                "opaque-stream",
            ),
            (
                api(ChannelType::Anthropic, ChannelApiId::Messages),
                concat!(
                    "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\"}}\n\n",
                    "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"private\"}}\n\n",
                    "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"signature_delta\",\"signature\":\"sig-anthropic\"}}\n\n",
                    "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"tool_use\",\"id\":\"call-anthropic\",\"name\":\"diagnostic_add\",\"input\":{}}}\n\n",
                    "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"left\\\":2,\"}}\n\n",
                    "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"\\\"right\\\":3}\"}}\n\n",
                    "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
                ),
                "sig-anthropic",
            ),
            (
                api(ChannelType::Gemini, ChannelApiId::GenerateContent),
                concat!(
                    "data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"functionCall\":{\"id\":\"call-gemini\",\"name\":\"diagnostic_add\",\"args\":{\"left\":2,\"right\":3}},\"thoughtSignature\":\"sig-gemini\"}]},\"finishReason\":\"STOP\"}]}\n\n"
                ),
                "sig-gemini",
            ),
        ];
        for (api, body, private_marker) in cases {
            let call = parse_tool_call(api, true, body.as_bytes()).unwrap();
            assert_eq!(call.arguments, json!({"left":2,"right":3}));
            let second = build_second_tool_request(api, "model", true, &call).unwrap();
            assert!(second.to_string().contains(private_marker));
            let contract = conversation_contract(api).unwrap();
            cyder_transform::transform_request_data(
                &cyder_transform::TransformContext::new(Arc::new(
                    cyder_domain::id::IdGenerator::new(0),
                )),
                second,
                match contract {
                    ApiRequestContractId::ChatCompletions => DownstreamProtocol::Openai,
                    ApiRequestContractId::Responses => DownstreamProtocol::Responses,
                    ApiRequestContractId::AnthropicMessages => DownstreamProtocol::Anthropic,
                    ApiRequestContractId::GeminiGenerateContent => DownstreamProtocol::Gemini,
                    _ => unreachable!(),
                },
                contract.wire_protocol(),
                true,
            )
            .unwrap_or_else(|failure| panic!("{contract:?}: {failure:?}"));
        }
    }

    #[test]
    fn multi_turn_second_request_keeps_native_assistant_history() {
        let cases = [
            (
                api(ChannelType::Openai, ChannelApiId::ChatCompletions),
                json!({"choices":[{"message":{"role":"assistant","content":"ACK"},"finish_reason":"stop"}]}),
            ),
            (
                api(ChannelType::Openai, ChannelApiId::Responses),
                json!({"status":"completed","output":[{"type":"message","id":"msg-1","role":"assistant","content":[{"type":"output_text","text":"ACK"}]}]}),
            ),
            (
                api(ChannelType::Anthropic, ChannelApiId::Messages),
                json!({"stop_reason":"end_turn","content":[{"type":"text","text":"ACK"}]}),
            ),
            (
                api(ChannelType::Gemini, ChannelApiId::GenerateContent),
                json!({"candidates":[{"finishReason":"STOP","content":{"role":"model","parts":[{"text":"ACK"}]}}]}),
            ),
        ];
        for (api, response) in cases {
            let (history, text) =
                parse_multi_turn_history(api, &serde_json::to_vec(&response).unwrap()).unwrap();
            assert_eq!(text, MULTI_TURN_ACK);
            let second = build_multi_turn_second(api, "model", history.clone()).unwrap();
            assert!(second.to_string().contains(MULTI_TURN_SECRET));
            assert!(second.to_string().contains("ACK"));
        }
    }

    #[test]
    fn tool_cases_are_bounded_to_two_requests() {
        assert_eq!(
            cyder_domain::model_diagnostics::diagnostic_case(
                DiagnosticCaseId::ConversationToolNonStreaming,
            )
            .max_requests,
            2
        );
        assert_eq!(
            cyder_domain::model_diagnostics::diagnostic_case(
                DiagnosticCaseId::ConversationToolStreaming,
            )
            .max_requests,
            2
        );
        assert_eq!(
            cyder_domain::model_diagnostics::diagnostic_case(
                DiagnosticCaseId::ConversationMultiTurn,
            )
            .max_requests,
            2
        );
    }

    #[test]
    fn deepseek_tool_probes_use_prompt_selection_and_pass_the_channel_contract() {
        let context =
            cyder_transform::TransformContext::new(Arc::new(cyder_domain::id::IdGenerator::new(0)));
        for (api_id, protocol) in [
            (ChannelApiId::ChatCompletions, DownstreamProtocol::Openai),
            (ChannelApiId::Responses, DownstreamProtocol::Responses),
            (ChannelApiId::Messages, DownstreamProtocol::Anthropic),
        ] {
            for stream in [false, true] {
                let api = api(ChannelType::Deepseek, api_id);
                let request = build_first_tool_request(api, "deepseek-flash", stream).unwrap();
                assert!(request.get("tool_choice").is_none());
                assert!(
                    request
                        .to_string()
                        .contains("Call diagnostic_add exactly once")
                );
                let assessed = cyder_transform::assess_generation_request(
                    &context,
                    request,
                    protocol,
                    api,
                    "deepseek-flash",
                    stream,
                    cyder_domain::channel::ChannelRequestPolicy::default(),
                )
                .unwrap();
                assessed
                    .value
                    .validate_after_patch(assessed.value.payload())
                    .unwrap();
            }
        }
    }

    #[test]
    fn prompt_selected_tools_still_require_exactly_one_call() {
        for (contract, mut response, path) in [
            (
                ApiRequestContractId::ChatCompletions,
                json!({"choices":[{"message":{"tool_calls":[{"id":"call-1","type":"function","function":{"name":TOOL_NAME,"arguments":"{\"left\":2,\"right\":3}"}}]}}]}),
                "/choices/0/message/tool_calls",
            ),
            (
                ApiRequestContractId::Responses,
                json!({"output":[{"type":"function_call","call_id":"call-1","name":TOOL_NAME,"arguments":"{\"left\":2,\"right\":3}"}]}),
                "/output",
            ),
            (
                ApiRequestContractId::AnthropicMessages,
                json!({"content":[{"type":"tool_use","id":"call-1","name":TOOL_NAME,"input":{"left":2,"right":3}}]}),
                "/content",
            ),
            (
                ApiRequestContractId::GeminiGenerateContent,
                json!({"candidates":[{"content":{"parts":[{"functionCall":{"id":"call-1","name":TOOL_NAME,"args":{"left":2,"right":3}}}]}}]}),
                "/candidates/0/content/parts",
            ),
        ] {
            assert!(parse_non_stream_tool_call(contract, &response).is_ok());
            let calls = response.pointer_mut(path).unwrap().as_array_mut().unwrap();
            calls.push(calls[0].clone());
            assert!(parse_non_stream_tool_call(contract, &response).is_err());
        }
        let stream = concat!(
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call-1\",\"function\":{\"name\":\"diagnostic_add\",\"arguments\":\"{\\\"left\\\":2,\\\"right\\\":3}\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":1,\"id\":\"call-2\",\"function\":{\"name\":\"diagnostic_add\",\"arguments\":\"{}\"}}]}}]}\n\n"
        );
        assert!(
            parse_stream_tool_call(ApiRequestContractId::ChatCompletions, stream.as_bytes())
                .is_err()
        );
    }

    #[test]
    fn reasoning_text_cannot_satisfy_the_visible_multi_turn_ack() {
        let api = api(ChannelType::Deepseek, ChannelApiId::Responses);
        let output = json!([
            {"type":"reasoning","content":[{"type":"reasoning_text","text":"Must say ACK."}],"encrypted_content":"native-0","summary":[]},
            {"type":"message","role":"assistant","content":[{"type":"output_text","text":"No."}]}
        ]);
        let (history, text) =
            parse_multi_turn_history(api, &serde_json::to_vec(&json!({"output":output})).unwrap())
                .unwrap();
        assert_eq!(history, output);
        assert_eq!(text, "No.");
    }

    async fn target(fixture: &ImageRouterFixture) -> DiagnosticSequenceTarget {
        let settings = DiagnosticSettingsRepository::get(fixture.database())
            .await
            .unwrap();
        DiagnosticSettingsRepository::update(
            fixture.database(),
            settings.revision,
            Some(fixture.downstream_key_id()),
            chrono::Utc::now().timestamp_millis(),
        )
        .await
        .unwrap();
        let catalog = fixture
            .app_state()
            .catalog()
            .get_models_catalog()
            .await
            .unwrap();
        let provider = catalog
            .providers
            .iter()
            .find(|provider| provider.id == fixture.provider_id())
            .unwrap();
        let model = catalog
            .models
            .iter()
            .find(|model| model.id == fixture.physical_model_id())
            .unwrap();
        let credential = ProviderApiKeyRepository::list_summaries_by_provider_id(
            fixture.database(),
            fixture.provider_id(),
        )
        .await
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
        DiagnosticSequenceTarget {
            provider_id: provider.id,
            provider_version_id: provider.version_id,
            model_id: model.id,
            model_version_id: model.version_id,
            credential_id: credential.id,
            api: api(provider.channel_type, ChannelApiId::ChatCompletions),
            downstream_protocol: DownstreamProtocol::Openai,
            requested_model: fixture.requested_model().to_string(),
            requested_patch_suffix: None,
        }
    }

    #[tokio::test]
    async fn deepseek_responses_multi_turn_dispatches_complete_native_reasoning_history() {
        let output = json!([
            {"type":"reasoning","id":"rs-native","status":"completed","summary":[],
             "content":[{"type":"reasoning_text","text":"Remember the code and reply ACK."}],
             "encrypted_content":"native-history-0"},
            {"type":"message","id":"msg-native","status":"completed","phase":"final_answer","role":"assistant",
             "content":[{"type":"output_text","text":"ACK","annotations":[],"logprobs":[]}]}
        ]);
        let response = |id: &str, output: Value| {
            json!({
                "id":id,"object":"response","created_at":1,"status":"completed","model":"upstream-image-model",
                "output":output,"usage":{"input_tokens":8,"output_tokens":12,"total_tokens":20,
                "output_tokens_details":{"reasoning_tokens":10}}
            })
        };
        let upstream = MockUpstream::spawn_sequence(vec![
            ("application/json", serde_json::to_vec(&response("resp-first",output.clone())).unwrap().into()),
            ("application/json", serde_json::to_vec(&response("resp-second",json!([
                {"type":"message","id":"msg-second","status":"completed","role":"assistant","content":[{"type":"output_text","text":"CYDER-314","annotations":[]}]}
            ]))).unwrap().into()),
        ]).await;
        let fixture = ImageRouterFixture::new_for_default_conversation(
            "diagnostic-deepseek-responses-history.sqlite",
            ChannelType::Deepseek,
            &upstream.base_url,
        )
        .await;
        let mut target = target(&fixture).await;
        target.api.api_id = ChannelApiId::Responses;
        target.downstream_protocol = DownstreamProtocol::Responses;
        let outcome = execute_multi_turn_sequence(
            Arc::clone(fixture.app_state()),
            target,
            DiagnosticRequestCancellation::new(),
            Duration::from_secs(5),
        )
        .await;
        assert!(outcome.succeeded(), "{outcome:?}");
        let requests = upstream.requests().await;
        assert_eq!(requests.len(), 2);
        let wire: Value = serde_json::from_slice(&requests[1].body).unwrap();
        assert_eq!(wire["input"][1], output[0]);
        assert_eq!(wire["input"][2], output[1]);
        assert_eq!(wire["max_output_tokens"], CONVERSATION_OUTPUT_TOKENS);
        upstream.stop().await;
        fixture.close().await;
    }

    #[tokio::test]
    async fn successful_tool_loop_uses_two_formal_requests_and_preserves_call_id() {
        for channel in [ChannelType::Openai, ChannelType::Deepseek] {
            let first = json!({
                "id":"chatcmpl-tool-1","object":"chat.completion","created":1,"model":"upstream-image-model",
                "choices":[{"index":0,"message":{"role":"assistant","reasoning_content":"Add the two integers.","content":null,"tool_calls":[{
                    "id":"call-diagnostic","type":"function","function":{"name":TOOL_NAME,"arguments":"{\"left\":2,\"right\":3}"}
                }]},"finish_reason":"tool_calls"}],
                "usage":{"prompt_tokens":8,"completion_tokens":4,"total_tokens":12}
            });
            let second = json!({
                "id":"chatcmpl-tool-2","object":"chat.completion","created":2,"model":"upstream-image-model",
                "choices":[{"index":0,"message":{"role":"assistant","content":"TOOL_OK"},"finish_reason":"stop"}],
                "usage":{"prompt_tokens":12,"completion_tokens":2,"total_tokens":14}
            });
            let upstream = MockUpstream::spawn_sequence(vec![
                (
                    "application/json",
                    serde_json::to_vec(&first).unwrap().into(),
                ),
                (
                    "application/json",
                    serde_json::to_vec(&second).unwrap().into(),
                ),
            ])
            .await;
            let fixture = ImageRouterFixture::new(
                "diagnostic-tool-sequence.sqlite",
                channel,
                &upstream.base_url,
                ModelCapabilitySet::from_array([ModelCapability::Conversation]),
            )
            .await;
            let outcome = execute_tool_sequence(
                Arc::clone(fixture.app_state()),
                target(&fixture).await,
                false,
                DiagnosticRequestCancellation::new(),
                Duration::from_secs(5),
            )
            .await;
            assert!(outcome.succeeded(), "outcome={outcome:?}");
            assert_eq!(outcome.steps.len(), 2);
            assert_ne!(outcome.steps[0].request_id, outcome.steps[1].request_id);
            assert!(outcome.elapsed > Duration::ZERO);
            let summary = outcome.summary().unwrap();
            assert_eq!(summary.request_ids.len(), 2);
            assert_eq!(summary.request_statuses, [RequestRecordStatus::Success; 2]);
            assert_eq!(summary.component_count, 2);
            assert_eq!(summary.unknown_cost_request_count, 2);
            assert!(summary.known_cost_totals.is_empty());
            let requests = upstream.requests().await;
            assert_eq!(requests.len(), 2);
            let second_wire: Value = serde_json::from_slice(&requests[1].body).unwrap();
            assert_eq!(
                second_wire["messages"][1]["tool_calls"][0]["id"],
                "call-diagnostic"
            );
            assert_eq!(
                second_wire["messages"][2]["tool_call_id"],
                "call-diagnostic"
            );
            assert!(
                second_wire["messages"][2]["content"]
                    .as_str()
                    .unwrap()
                    .contains('5')
            );

            for request in upstream.requests().await {
                let wire: Value = serde_json::from_slice(&request.body).unwrap();
                assert!(wire.get("tool_choice").is_none());
                assert_eq!(wire["tools"].as_array().unwrap().len(), 1);
                assert_eq!(wire["max_tokens"], CONVERSATION_OUTPUT_TOKENS);
            }
            upstream.stop().await;
            fixture.close().await;
        }
    }

    #[tokio::test]
    async fn streaming_tool_loop_assembles_arguments_before_dispatching_step_two() {
        for channel in [ChannelType::Openai, ChannelType::Deepseek] {
            let first = concat!(
                "data: {\"id\":\"chatcmpl-tool-stream-1\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"upstream-image-model\",\"choices\":[{\"index\":0,\"delta\":{\"reasoning_content\":\"Add the two integers.\",\"tool_calls\":[{\"index\":0,\"id\":\"call-stream\",\"type\":\"function\",\"function\":{\"name\":\"diagnostic_add\",\"arguments\":\"{\\\"left\\\":2,\"}}]},\"finish_reason\":null}]}\n\n",
                "data: {\"id\":\"chatcmpl-tool-stream-1\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"upstream-image-model\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"right\\\":3}\"}}]},\"finish_reason\":null}]}\n\n",
                "data: {\"id\":\"chatcmpl-tool-stream-1\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"upstream-image-model\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"tool_calls\"}],\"usage\":{\"prompt_tokens\":8,\"completion_tokens\":4,\"total_tokens\":12}}\n\n",
                "data: [DONE]\n\n"
            );
            let second = concat!(
                "data: {\"id\":\"chatcmpl-tool-stream-2\",\"object\":\"chat.completion.chunk\",\"created\":2,\"model\":\"upstream-image-model\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"TOOL_\"},\"finish_reason\":null}]}\n\n",
                "data: {\"id\":\"chatcmpl-tool-stream-2\",\"object\":\"chat.completion.chunk\",\"created\":2,\"model\":\"upstream-image-model\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"OK\"},\"finish_reason\":null}]}\n\n",
                "data: {\"id\":\"chatcmpl-tool-stream-2\",\"object\":\"chat.completion.chunk\",\"created\":2,\"model\":\"upstream-image-model\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":2,\"total_tokens\":14}}\n\n",
                "data: [DONE]\n\n"
            );
            let upstream = MockUpstream::spawn_sequence(vec![
                ("text/event-stream", first.as_bytes().to_vec().into()),
                ("text/event-stream", second.as_bytes().to_vec().into()),
            ])
            .await;
            let fixture = ImageRouterFixture::new_for_default_conversation(
                "diagnostic-streaming-tool-sequence.sqlite",
                channel,
                &upstream.base_url,
            )
            .await;
            let outcome = execute_tool_sequence(
                Arc::clone(fixture.app_state()),
                target(&fixture).await,
                true,
                DiagnosticRequestCancellation::new(),
                Duration::from_secs(5),
            )
            .await;
            assert!(outcome.succeeded(), "outcome={outcome:?}");
            assert_eq!(outcome.steps.len(), 2);
            assert_eq!(upstream.requests().await.len(), 2);

            for request in upstream.requests().await {
                let wire: Value = serde_json::from_slice(&request.body).unwrap();
                assert!(wire.get("tool_choice").is_none());
                assert_eq!(wire["tools"].as_array().unwrap().len(), 1);
                assert_eq!(wire["max_tokens"], CONVERSATION_OUTPUT_TOKENS);
            }
            upstream.stop().await;
            fixture.close().await;
        }
    }

    #[tokio::test]
    async fn multi_turn_loop_keeps_native_history_and_cancellation_never_dispatches_step_two() {
        let upstream = MockUpstream::spawn_sequence(vec![
            (
                "application/json",
                serde_json::to_vec(&json!({
                    "id":"chatcmpl-memory-1","object":"chat.completion","created":1,"model":"upstream-image-model",
                    "choices":[{"index":0,"message":{"role":"assistant","content":"ACK"},"finish_reason":"stop"}],
                    "usage":{"prompt_tokens":5,"completion_tokens":1,"total_tokens":6}
                }))
                .unwrap()
                .into(),
            ),
            (
                "application/json",
                serde_json::to_vec(&json!({
                    "id":"chatcmpl-memory-2","object":"chat.completion","created":2,"model":"upstream-image-model",
                    "choices":[{"index":0,"message":{"role":"assistant","content":"CYDER-314"},"finish_reason":"stop"}],
                    "usage":{"prompt_tokens":8,"completion_tokens":2,"total_tokens":10}
                }))
                .unwrap()
                .into(),
            ),
        ])
        .await;
        let fixture = ImageRouterFixture::new_for_default_conversation(
            "diagnostic-multi-turn.sqlite",
            ChannelType::Openai,
            &upstream.base_url,
        )
        .await;
        let outcome = execute_multi_turn_sequence(
            Arc::clone(fixture.app_state()),
            target(&fixture).await,
            DiagnosticRequestCancellation::new(),
            Duration::from_secs(5),
        )
        .await;
        assert!(outcome.succeeded(), "outcome={outcome:?}");
        let requests = upstream.requests().await;
        assert_eq!(requests.len(), 2);
        let second_wire: Value = serde_json::from_slice(&requests[1].body).unwrap();
        assert_eq!(second_wire["messages"][1]["content"], "ACK");
        assert!(second_wire.to_string().contains(MULTI_TURN_SECRET));
        upstream.stop().await;
        fixture.close().await;

        let started = Arc::new(tokio::sync::Notify::new());
        let upstream = MockUpstream::spawn_pending_stream(
            "application/json",
            "{\"id\":\"pending\"".into(),
            Arc::clone(&started),
        )
        .await;
        let fixture = ImageRouterFixture::new_for_default_conversation(
            "diagnostic-tool-cancel-before-step-two.sqlite",
            ChannelType::Openai,
            &upstream.base_url,
        )
        .await;
        let cancellation = DiagnosticRequestCancellation::new();
        let cancellation_owner = cancellation.clone();
        let task = tokio::spawn(execute_tool_sequence(
            Arc::clone(fixture.app_state()),
            target(&fixture).await,
            false,
            cancellation,
            Duration::from_secs(5),
        ));
        started.notified().await;
        assert!(cancellation_owner.cancel());
        let outcome = tokio::time::timeout(Duration::from_secs(3), task)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(outcome.steps.len(), 1);
        assert_eq!(
            outcome.failure,
            Some(DiagnosticSequenceFailure::FirstRequestFailed)
        );
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.stop().await;
        fixture.close().await;
    }
}
