use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

use cyder_domain::{
    channel::{ApiRequestContractId, ChannelApiIdentity, ChannelType},
    cost::rate_card::CurrencyCode,
    enums::{DownstreamProtocol, RequestRecordStatus},
    model_diagnostics::{
        CostCompleteness, DiagnosticAssertionStatus, DiagnosticCaseId, DiagnosticCostExemption,
        DiagnosticExecutionStatus, DiagnosticMoneyTotal, ExactPicos, diagnostic_case,
    },
};
use serde::Serialize;
use serde_json::{Value, json};

use super::{
    conversation::{assess_conversation_case, build_conversation_template},
    execution::{
        DiagnosticConversationInput, DiagnosticConversationOutcome, DiagnosticImagesInput,
        DiagnosticRequestCancellation, DiagnosticUtilityInput, execute_diagnostic_conversation,
        execute_diagnostic_images, execute_diagnostic_utility,
    },
    images::{assert_conversation_image_response, assert_images_response, build_image_template},
    tools::{DiagnosticSequenceTarget, execute_multi_turn_sequence, execute_tool_sequence},
    utilities::{assert_utility_response, build_utility_template},
};
use crate::{
    proxy::utility::UtilityOperation,
    service::{
        app_state::AppState,
        model_diagnostics::{DiagnosticActor, DiagnosticExecutionCredential},
        request_evidence::{
            RequestCompletionCostApplicability, RequestCompletionPersistence,
            RequestCompletionReceipt,
        },
    },
};

const CASE_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum DiagnosticCostStatus {
    NotApplicable,
    NotBillable,
    Complete,
    Partial,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum DiagnosticPersistenceStatus {
    Inserted,
    AlreadyPersisted,
    Failed,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct DiagnosticCaseExecutionResponse {
    pub(crate) status: DiagnosticExecutionStatus,
    pub(crate) assertion_status: DiagnosticAssertionStatus,
    pub(crate) request_ids: Vec<String>,
    pub(crate) request_statuses: Vec<RequestRecordStatus>,
    pub(crate) persistence_statuses: Vec<DiagnosticPersistenceStatus>,
    pub(crate) billing_confirmed: bool,
    pub(crate) known_costs: Vec<DiagnosticMoneyTotal>,
    pub(crate) cost_status: DiagnosticCostStatus,
    pub(crate) cost_exemptions: BTreeSet<DiagnosticCostExemption>,
    pub(crate) unknown_cost_request_count: u32,
    pub(crate) component_count: u32,
    pub(crate) input_tokens: Option<u64>,
    pub(crate) output_tokens: Option<u64>,
    pub(crate) elapsed_ms: u128,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) failure_code: Option<String>,
}

pub(crate) async fn execute_prepared_case(
    app_state: Arc<AppState>,
    actor: DiagnosticActor,
    credential: DiagnosticExecutionCredential,
    cancellation: DiagnosticRequestCancellation,
) -> DiagnosticCaseExecutionResponse {
    // Native case futures are large; keep them on the heap for both HTTP adapters.
    Box::pin(execute_prepared_case_internal(
        app_state,
        actor,
        credential,
        cancellation,
    ))
    .await
}

async fn execute_prepared_case_internal(
    app_state: Arc<AppState>,
    actor: DiagnosticActor,
    credential: DiagnosticExecutionCredential,
    cancellation: DiagnosticRequestCancellation,
) -> DiagnosticCaseExecutionResponse {
    let started = std::time::Instant::now();
    let requested_model = match app_state.catalog().get_models_catalog().await {
        Ok(catalog) => catalog
            .models
            .iter()
            .find(|model| model.id == credential.model_id)
            .and_then(|model| model.real_model_name.clone())
            .unwrap_or_default(),
        Err(error) => {
            return failed(started, format!("catalog unavailable: {error}"));
        }
    };
    if requested_model.is_empty() {
        return failed(started, "diagnostic model is unavailable".to_string());
    }
    let target = DiagnosticSequenceTarget {
        actor: actor.clone(),
        provider_id: credential.provider_id,
        provider_version_id: credential.provider_version_id,
        model_id: credential.model_id,
        model_version_id: credential.model_version_id,
        credential_id: credential.credential_id,
        api: credential.api,
        downstream_protocol: downstream_protocol(credential.api),
        requested_model: requested_model.clone(),
        requested_patch_suffix: None,
    };
    match credential.case_id {
        DiagnosticCaseId::ConversationToolNonStreaming => {
            let sequence =
                execute_tool_sequence(app_state, target, false, cancellation, CASE_TIMEOUT).await;
            project_sequence(sequence)
        }
        DiagnosticCaseId::ConversationToolStreaming => {
            let sequence =
                execute_tool_sequence(app_state, target, true, cancellation, CASE_TIMEOUT).await;
            project_sequence(sequence)
        }
        DiagnosticCaseId::ConversationMultiTurn => {
            let sequence =
                execute_multi_turn_sequence(app_state, target, cancellation, CASE_TIMEOUT).await;
            project_sequence(sequence)
        }
        DiagnosticCaseId::EmbeddingBasic
        | DiagnosticCaseId::RerankBasic
        | DiagnosticCaseId::CountTokensBasic => {
            execute_utility_case(
                app_state,
                actor,
                credential,
                requested_model,
                cancellation,
                started,
            )
            .await
        }
        DiagnosticCaseId::ImageGeneration | DiagnosticCaseId::ImageEdit => {
            execute_image_case(
                app_state,
                actor,
                credential,
                requested_model,
                cancellation,
                started,
            )
            .await
        }
        DiagnosticCaseId::ConversationImageOutput | DiagnosticCaseId::HostedImageTool => {
            execute_conversation_image_case(
                app_state,
                actor,
                credential,
                requested_model,
                cancellation,
                started,
            )
            .await
        }
        _ => {
            execute_conversation_case(
                app_state,
                actor,
                credential,
                requested_model,
                cancellation,
                started,
            )
            .await
        }
    }
}

async fn execute_conversation_case(
    app_state: Arc<AppState>,
    actor: DiagnosticActor,
    credential: DiagnosticExecutionCredential,
    requested_model: String,
    cancellation: DiagnosticRequestCancellation,
    started: std::time::Instant,
) -> DiagnosticCaseExecutionResponse {
    let template =
        match build_conversation_template(credential.api, credential.case_id, &requested_model) {
            Ok(template) => template,
            Err(error) => return failed(started, error.to_string()),
        };
    let outcome = execute_diagnostic_conversation(
        app_state,
        DiagnosticConversationInput {
            actor,
            entry_kind: credential.entry_kind,
            case_id: credential.case_id,
            provider_id: credential.provider_id,
            provider_version_id: credential.provider_version_id,
            model_id: credential.model_id,
            model_version_id: credential.model_version_id,
            credential_id: credential.credential_id,
            api: credential.api,
            downstream_protocol: template.downstream_protocol,
            is_stream: template.is_stream,
            requested_patch_suffix: None,
            step_ordinal: 1,
            request: template.request,
            completion_deadline: tokio::time::Instant::now() + CASE_TIMEOUT,
            cancellation,
        },
    )
    .await;
    match outcome {
        Ok(outcome) => {
            let assertion = assess_conversation_case(
                credential.api,
                credential.case_id,
                outcome.response.as_ref(),
            )
            .map(|_| ())
            .map_err(|error| error.to_string());
            project_single(started, outcome, assertion)
        }
        Err(error) => failed(started, error.to_string()),
    }
}

async fn execute_utility_case(
    app_state: Arc<AppState>,
    actor: DiagnosticActor,
    credential: DiagnosticExecutionCredential,
    requested_model: String,
    cancellation: DiagnosticRequestCancellation,
    started: std::time::Instant,
) -> DiagnosticCaseExecutionResponse {
    let template =
        match build_utility_template(credential.api, credential.case_id, &requested_model) {
            Ok(template) => template,
            Err(error) => return failed(started, error.to_string()),
        };
    let outcome = execute_diagnostic_utility(
        app_state,
        DiagnosticUtilityInput {
            actor,
            entry_kind: credential.entry_kind,
            case_id: credential.case_id,
            provider_id: credential.provider_id,
            provider_version_id: credential.provider_version_id,
            model_id: credential.model_id,
            model_version_id: credential.model_version_id,
            credential_id: credential.credential_id,
            api: credential.api,
            operation: UtilityOperation {
                request_operation: diagnostic_case(credential.case_id).operation,
                downstream_protocol: template.downstream_protocol,
            },
            requested_patch_suffix: None,
            step_ordinal: 1,
            request: template.request,
            completion_deadline: tokio::time::Instant::now() + CASE_TIMEOUT,
            cancellation,
        },
    )
    .await;
    match outcome {
        Ok(outcome) => {
            let assertion = outcome
                .response
                .as_ref()
                .map_err(ToString::to_string)
                .and_then(|response| {
                    assert_utility_response(credential.case_id, response)
                        .map_err(|error| error.to_string())
                });
            project_single(started, outcome, assertion)
        }
        Err(error) => failed(started, error.to_string()),
    }
}

async fn execute_image_case(
    app_state: Arc<AppState>,
    actor: DiagnosticActor,
    credential: DiagnosticExecutionCredential,
    requested_model: String,
    cancellation: DiagnosticRequestCancellation,
    started: std::time::Instant,
) -> DiagnosticCaseExecutionResponse {
    let template = match build_image_template(credential.api, credential.case_id, &requested_model)
    {
        Ok(template) => template,
        Err(error) => return failed(started, error.to_string()),
    };
    let outcome = execute_diagnostic_images(
        app_state,
        DiagnosticImagesInput {
            actor,
            entry_kind: credential.entry_kind,
            case_id: credential.case_id,
            provider_id: credential.provider_id,
            provider_version_id: credential.provider_version_id,
            model_id: credential.model_id,
            model_version_id: credential.model_version_id,
            credential_id: credential.credential_id,
            api: credential.api,
            operation: template.operation,
            is_stream: false,
            requested_patch_suffix: None,
            step_ordinal: 1,
            content_type: template.content_type,
            body: template.body,
            completion_deadline: tokio::time::Instant::now() + CASE_TIMEOUT,
            cancellation,
        },
    )
    .await;
    match outcome {
        Ok(outcome) => {
            let assertion = match (&outcome.response, &outcome.completion) {
                (Ok(response), Ok(receipt)) => assert_images_response(response, receipt)
                    .map(|_| ())
                    .map_err(|error| error.to_string()),
                (Err(error), _) => Err(error.to_string()),
                (_, Err(error)) => Err(error.to_string()),
            };
            project_single(started, outcome, assertion)
        }
        Err(error) => failed(started, error.to_string()),
    }
}

async fn execute_conversation_image_case(
    app_state: Arc<AppState>,
    actor: DiagnosticActor,
    credential: DiagnosticExecutionCredential,
    requested_model: String,
    cancellation: DiagnosticRequestCancellation,
    started: std::time::Instant,
) -> DiagnosticCaseExecutionResponse {
    let request =
        match conversation_image_request(credential.api, credential.case_id, &requested_model) {
            Some(request) => request,
            None => {
                return failed(
                    started,
                    "selected API has no native image-output template".into(),
                );
            }
        };
    let outcome = execute_diagnostic_conversation(
        app_state,
        DiagnosticConversationInput {
            actor,
            entry_kind: credential.entry_kind,
            case_id: credential.case_id,
            provider_id: credential.provider_id,
            provider_version_id: credential.provider_version_id,
            model_id: credential.model_id,
            model_version_id: credential.model_version_id,
            credential_id: credential.credential_id,
            api: credential.api,
            downstream_protocol: downstream_protocol(credential.api),
            is_stream: false,
            requested_patch_suffix: None,
            step_ordinal: 1,
            request,
            completion_deadline: tokio::time::Instant::now() + CASE_TIMEOUT,
            cancellation,
        },
    )
    .await;
    match outcome {
        Ok(outcome) => {
            let assertion = match (&outcome.response, &outcome.completion) {
                (Ok(response), Ok(receipt)) => assert_conversation_image_response(
                    credential.api,
                    credential.case_id,
                    response,
                    receipt,
                )
                .map(|_| ())
                .map_err(|error| error.to_string()),
                (Err(error), _) => Err(error.to_string()),
                (_, Err(error)) => Err(error.to_string()),
            };
            project_single(started, outcome, assertion)
        }
        Err(error) => failed(started, error.to_string()),
    }
}

fn conversation_image_request(
    api: ChannelApiIdentity,
    case_id: DiagnosticCaseId,
    model: &str,
) -> Option<Value> {
    let contract = api.definition().ok()?.request_contract;
    match (case_id, contract) {
        (DiagnosticCaseId::HostedImageTool, ApiRequestContractId::Responses) => Some(json!({
            "model":model,"input":"Create exactly one simple red square.",
            "tools":[{"type":"image_generation"}],"tool_choice":{"type":"image_generation"}
        })),
        (DiagnosticCaseId::ConversationImageOutput, ApiRequestContractId::Responses) => {
            Some(json!({
                "model":model,"input":"Create exactly one simple red square.",
                "tools":[{"type":"image_generation"}]
            }))
        }
        (
            DiagnosticCaseId::ConversationImageOutput,
            ApiRequestContractId::GeminiGenerateContent,
        ) => Some(json!({
            "contents":[{"role":"user","parts":[{"text":"Create exactly one simple red square."}]}],
            "generationConfig":{"responseModalities":["TEXT","IMAGE"]}
        })),
        (DiagnosticCaseId::ConversationImageOutput, ApiRequestContractId::ChatCompletions)
            if matches!(
                api.channel_type,
                ChannelType::Openrouter | ChannelType::NewApi
            ) =>
        {
            Some(json!({
                "model":model,
                "messages":[{"role":"user","content":"Create exactly one simple red square."}],
                "modalities":["image","text"]
            }))
        }
        _ => None,
    }
}

fn downstream_protocol(api: ChannelApiIdentity) -> DownstreamProtocol {
    match api
        .definition()
        .map(|definition| definition.request_contract)
    {
        Ok(ApiRequestContractId::Responses) => DownstreamProtocol::Responses,
        Ok(ApiRequestContractId::AnthropicMessages) => DownstreamProtocol::Anthropic,
        Ok(
            ApiRequestContractId::GeminiGenerateContent | ApiRequestContractId::GeminiCountTokens,
        ) => DownstreamProtocol::Gemini,
        _ => DownstreamProtocol::Openai,
    }
}

fn project_single(
    started: std::time::Instant,
    outcome: DiagnosticConversationOutcome,
    assertion: Result<(), String>,
) -> DiagnosticCaseExecutionResponse {
    let request_id = outcome.request_id.clone();
    let mut response = project_receipts(started.elapsed(), vec![request_id], [&outcome.completion]);
    response.assertion_status = if assertion.is_ok() {
        DiagnosticAssertionStatus::Passed
    } else {
        DiagnosticAssertionStatus::Failed
    };
    if response.status == DiagnosticExecutionStatus::Succeeded && assertion.is_err() {
        response.status = DiagnosticExecutionStatus::Failed;
    }
    response.error = merge_errors(response.error, assertion.err());
    append_request_failure(&mut response, 1, &outcome);
    response
}

pub(super) fn project_sequence(
    sequence: super::tools::DiagnosticSequenceOutcome,
) -> DiagnosticCaseExecutionResponse {
    let request_ids = sequence
        .steps
        .iter()
        .map(|step| step.request_id.clone())
        .collect();
    let mut response = project_receipts(
        sequence.elapsed,
        request_ids,
        sequence.steps.iter().map(|step| &step.completion),
    );
    response.assertion_status = if sequence.failure.is_none() {
        DiagnosticAssertionStatus::Passed
    } else {
        DiagnosticAssertionStatus::Failed
    };
    if sequence.failure.is_some() {
        response.status = if sequence.failure.is_some_and(|failure| {
            failure == super::tools::DiagnosticSequenceFailure::CancelledBeforeSecondRequest
        }) {
            DiagnosticExecutionStatus::Interrupted
        } else {
            DiagnosticExecutionStatus::Failed
        };
    }
    response.error = merge_errors(
        response.error,
        sequence.failure.map(|failure| failure.to_string()),
    );
    for (index, step) in sequence.steps.iter().enumerate() {
        append_request_failure(&mut response, index + 1, step);
    }
    response
}

fn append_request_failure(
    result: &mut DiagnosticCaseExecutionResponse,
    step: usize,
    outcome: &DiagnosticConversationOutcome,
) {
    let (detail, code) = match &outcome.response {
        Err(error) => (
            diagnostic_request_error(step, error),
            Some(error.code().as_str().to_string()),
        ),
        Ok(response) if !response.status.is_success() => {
            let value = serde_json::from_slice::<Value>(&response.body).unwrap_or(Value::Null);
            let stage = outcome
                .completion
                .as_ref()
                .ok()
                .map(|receipt| receipt.terminal_stage.as_str())
                .unwrap_or("UNKNOWN");
            let mut detail = format!("Step {step} [{stage}]: HTTP {}", response.status.as_u16());
            if let Some(message) = value.pointer("/error/message").and_then(Value::as_str) {
                detail.push_str(&format!(
                    ": {}",
                    message.chars().take(1_024).collect::<String>()
                ));
            }
            if let Some(upstream) = value.get("upstream_error") {
                if let Some(status) = upstream.get("status").and_then(Value::as_u64) {
                    detail.push_str(&format!("; Upstream HTTP {status}"));
                }
                if let Some(message) = upstream
                    .pointer("/body/error/message")
                    .or_else(|| upstream.pointer("/body/message"))
                    .or_else(|| upstream.get("body_text"))
                    .and_then(Value::as_str)
                {
                    detail.push_str(&format!(
                        ": {}",
                        message.chars().take(1_024).collect::<String>()
                    ));
                }
            }
            let code = value
                .pointer("/error/code")
                .and_then(Value::as_str)
                .map(str::to_owned);
            (detail, code)
        }
        _ => return,
    };
    result.error = merge_errors(result.error.take(), Some(detail));
    if result.failure_code.is_none() {
        result.failure_code = code;
    }
}

fn diagnostic_request_error(step: usize, error: &crate::proxy::ProxyError) -> String {
    let mut detail = format!(
        "Step {step} [{} / {}]: {}",
        error.stage().as_str(),
        error.code().as_str(),
        error.operator_message(),
    );
    if let Some(upstream) = error.upstream_error() {
        detail.push_str(&format!(" Upstream HTTP {}", upstream.status()));
        if let Some(message) = upstream.diagnostic_message() {
            let bounded: String = message.chars().take(1_024).collect();
            detail.push_str(&format!(": {bounded}"));
        }
    }
    detail
}

fn project_receipts<'a>(
    elapsed: Duration,
    request_ids: Vec<String>,
    completions: impl IntoIterator<
        Item = &'a Result<
            RequestCompletionReceipt,
            crate::service::request_evidence::RequestCompletionWaitError,
        >,
    >,
) -> DiagnosticCaseExecutionResponse {
    let mut statuses = Vec::new();
    let mut persistence_statuses = Vec::new();
    let mut totals = BTreeMap::<CurrencyCode, ExactPicos>::new();
    let mut overflowed_currencies = BTreeSet::new();
    let mut exemptions = BTreeSet::new();
    let mut dispatched = false;
    let mut unknown = 0u32;
    let mut components = 0u32;
    let mut input_tokens = Some(0_u64);
    let mut output_tokens = Some(0_u64);
    let mut receipt_count = 0_u32;
    let mut persistence_error = None;
    for completion in completions {
        let receipt = match completion {
            Ok(receipt) => receipt,
            Err(error) => {
                persistence_statuses.push(DiagnosticPersistenceStatus::Unavailable);
                unknown = unknown.saturating_add(1);
                input_tokens = None;
                output_tokens = None;
                persistence_error.get_or_insert_with(|| error.to_string());
                continue;
            }
        };
        receipt_count = receipt_count.saturating_add(1);
        statuses.push(receipt.request_status);
        let applicable =
            receipt.cost.applicability != RequestCompletionCostApplicability::NotApplicable;
        dispatched |= applicable;
        let mut request_unknown = receipt.cost.completeness != CostCompleteness::Complete;
        let confirmed = match receipt.persistence {
            RequestCompletionPersistence::Inserted => {
                persistence_statuses.push(DiagnosticPersistenceStatus::Inserted);
                true
            }
            RequestCompletionPersistence::AlreadyPersisted => {
                persistence_statuses.push(DiagnosticPersistenceStatus::AlreadyPersisted);
                true
            }
            RequestCompletionPersistence::Failed {
                reason,
                error_category,
            } => {
                persistence_statuses.push(DiagnosticPersistenceStatus::Failed);
                request_unknown |= applicable;
                persistence_error.get_or_insert_with(|| match error_category {
                    Some(category) => format!(
                        "request evidence persistence failed: {} ({})",
                        reason.as_str(),
                        category.as_str()
                    ),
                    None => format!("request evidence persistence failed: {}", reason.as_str()),
                });
                false
            }
        };
        components = components.saturating_add(u32::from(receipt.cost.component_count));
        input_tokens = input_tokens
            .zip(receipt.usage.input_tokens)
            .and_then(|(total, value)| total.checked_add(value));
        output_tokens = output_tokens
            .zip(receipt.usage.output_tokens)
            .and_then(|(total, value)| total.checked_add(value));
        if confirmed {
            exemptions.extend(&receipt.cost.exemptions);
            for subtotal in &receipt.cost.known_totals {
                let currency = &subtotal.currency;
                if overflowed_currencies.contains(currency) {
                    request_unknown = true;
                    continue;
                }
                let current = totals.entry(currency.clone()).or_insert(ExactPicos::ZERO);
                match current.checked_add(subtotal.amount_picos) {
                    Ok(next) => *current = next,
                    Err(_) => {
                        totals.remove(currency);
                        overflowed_currencies.insert(currency.clone());
                        request_unknown = true;
                    }
                }
            }
        }
        if request_unknown {
            unknown = unknown.saturating_add(1);
        }
    }
    if !overflowed_currencies.is_empty() {
        persistence_error = merge_errors(
            persistence_error,
            Some("diagnostic cost subtotal exceeds the supported amount".into()),
        );
    }
    let cost_status = match (unknown > 0, totals.is_empty(), dispatched) {
        (true, true, _) => DiagnosticCostStatus::Unknown,
        (true, false, _) => DiagnosticCostStatus::Partial,
        (false, false, _) => DiagnosticCostStatus::Complete,
        (false, true, true) => DiagnosticCostStatus::NotBillable,
        (false, true, false) => DiagnosticCostStatus::NotApplicable,
    };
    let billing_confirmed = !request_ids.is_empty()
        && persistence_statuses.len() == request_ids.len()
        && persistence_statuses.iter().all(|status| {
            matches!(
                status,
                DiagnosticPersistenceStatus::Inserted
                    | DiagnosticPersistenceStatus::AlreadyPersisted
            )
        });
    let status = if statuses
        .iter()
        .any(|status| *status == RequestRecordStatus::Cancelled)
    {
        DiagnosticExecutionStatus::Interrupted
    } else if billing_confirmed
        && !statuses.is_empty()
        && statuses
            .iter()
            .all(|status| *status == RequestRecordStatus::Success)
    {
        DiagnosticExecutionStatus::Succeeded
    } else {
        DiagnosticExecutionStatus::Failed
    };
    DiagnosticCaseExecutionResponse {
        status,
        assertion_status: DiagnosticAssertionStatus::NotEvaluated,
        request_ids,
        request_statuses: statuses,
        persistence_statuses,
        billing_confirmed,
        known_costs: totals
            .into_iter()
            .map(|(currency, amount_picos)| DiagnosticMoneyTotal {
                currency,
                amount_picos,
            })
            .collect(),
        cost_status,
        cost_exemptions: exemptions,
        unknown_cost_request_count: unknown,
        component_count: components,
        input_tokens: (receipt_count > 0).then_some(input_tokens).flatten(),
        output_tokens: (receipt_count > 0).then_some(output_tokens).flatten(),
        elapsed_ms: elapsed.as_millis(),
        error: persistence_error,
        failure_code: None,
    }
}

fn failed(started: std::time::Instant, error: String) -> DiagnosticCaseExecutionResponse {
    DiagnosticCaseExecutionResponse {
        status: DiagnosticExecutionStatus::Failed,
        assertion_status: DiagnosticAssertionStatus::NotEvaluated,
        request_ids: Vec::new(),
        request_statuses: Vec::new(),
        persistence_statuses: Vec::new(),
        billing_confirmed: false,
        known_costs: Vec::new(),
        cost_status: DiagnosticCostStatus::NotApplicable,
        cost_exemptions: BTreeSet::new(),
        unknown_cost_request_count: 0,
        component_count: 0,
        input_tokens: None,
        output_tokens: None,
        elapsed_ms: started.elapsed().as_millis(),
        error: Some(error),
        failure_code: None,
    }
}

fn merge_errors(first: Option<String>, second: Option<String>) -> Option<String> {
    match (first, second) {
        (Some(first), Some(second)) if first != second => Some(format!("{first}; {second}")),
        (Some(first), _) => Some(first),
        (None, second) => second,
    }
}

#[cfg(test)]
mod projection_tests {
    use super::*;
    use crate::service::request_evidence::{
        RequestCompletionCost, RequestCompletionCostApplicability, RequestCompletionUsage,
        RequestCompletionWaitError,
    };
    use cyder_domain::{
        enums::ExecutionStage,
        model_diagnostics::CostCompleteness,
        request_evidence::{EvidenceErrorCategory, EvidenceGapReason, RequestRecordId},
    };

    fn receipt(persistence: RequestCompletionPersistence) -> RequestCompletionReceipt {
        RequestCompletionReceipt {
            request_id: RequestRecordId::parse("00000000-0000-4000-8000-000000000001").unwrap(),
            request_status: RequestRecordStatus::Success,
            terminal_stage: ExecutionStage::DownstreamSend,
            cost: RequestCompletionCost {
                applicability: RequestCompletionCostApplicability::Applicable,
                known_totals: vec![DiagnosticMoneyTotal {
                    currency: CurrencyCode::parse("USD").unwrap(),
                    amount_picos: ExactPicos::try_new(7).unwrap(),
                }],
                exemptions: BTreeSet::new(),
                completeness: CostCompleteness::Complete,
                component_count: 1,
                unknown_component_count: 0,
                incomplete_component_count: 0,
                settlement_status: None,
            },
            usage: RequestCompletionUsage {
                input_tokens: Some(2),
                output_tokens: Some(3),
            },
            persistence,
        }
    }

    #[test]
    fn sequence_error_keeps_step_stage_and_upstream_message_separate_from_transport_status() {
        let error = crate::proxy::error::classify_upstream_status(
            axum::http::StatusCode::BAD_REQUEST, None,
            br#"{"error":{"message":"Thinking mode does not support this tool_choice","type":"invalid_request_error"}}"#,
            4096, crate::proxy::ResponseVisibility::NotVisible,
        );
        let mut completion = receipt(RequestCompletionPersistence::Inserted);
        completion.request_status = RequestRecordStatus::Error;
        let result = project_sequence(super::super::tools::DiagnosticSequenceOutcome {
            steps: vec![super::super::execution::DiagnosticConversationOutcome {
                request_id: completion.request_id.as_str().to_string(),
                response: Err(error),
                completion: Ok(completion),
            }],
            failure: Some(super::super::tools::DiagnosticSequenceFailure::FirstRequestFailed),
            elapsed: Duration::ZERO,
        });
        let message = result.error.unwrap();
        assert!(message.contains("Step 1"));
        assert!(message.contains("Upstream HTTP 400"));
        assert!(message.contains("Thinking mode does not support this tool_choice"));
        assert_eq!(
            result.failure_code.as_deref(),
            Some("upstream_invalid_request_error")
        );
        assert_eq!(result.status, DiagnosticExecutionStatus::Failed);
    }

    #[test]
    fn buffered_http_failures_show_provider_reason_even_when_assertion_also_failed() {
        let mut completion = receipt(RequestCompletionPersistence::Inserted);
        completion.request_status = RequestRecordStatus::Error;
        completion.terminal_stage = ExecutionStage::UpstreamResponse;
        let result = project_single(std::time::Instant::now(), DiagnosticConversationOutcome {
            request_id: completion.request_id.as_str().to_string(),
            response: Ok(super::super::execution::DiagnosticBufferedResponse {
                status: axum::http::StatusCode::BAD_REQUEST,
                headers: axum::http::HeaderMap::new(),
                body: serde_json::to_vec(&json!({
                    "error":{"code":"upstream_invalid_request_error","message":"Upstream provider rejected the request."},
                    "upstream_error":{"status":400,"body":{"error":{"message":"Thinking mode does not support this tool_choice"}}}
                })).unwrap().into(),
            }),
            completion: Ok(completion),
        }, Err("the request failed".into()));
        let message = result.error.unwrap();
        assert!(message.contains("Step 1"));
        assert!(message.contains("Upstream HTTP 400"));
        assert!(message.contains("Thinking mode does not support this tool_choice"));
        assert_eq!(
            result.failure_code.as_deref(),
            Some("upstream_invalid_request_error")
        );
    }

    #[test]
    fn persistence_failure_never_claims_a_successful_billing_confirmation() {
        let completion = Ok(receipt(RequestCompletionPersistence::Failed {
            reason: EvidenceGapReason::RetryExhausted,
            error_category: Some(EvidenceErrorCategory::SqliteBusy),
        }));
        let response = project_receipts(
            Duration::ZERO,
            vec!["00000000-0000-4000-8000-000000000001".into()],
            [&completion],
        );

        assert_eq!(response.status, DiagnosticExecutionStatus::Failed);
        assert!(!response.billing_confirmed);
        assert_eq!(
            response.persistence_statuses,
            vec![DiagnosticPersistenceStatus::Failed]
        );
        assert_eq!(response.unknown_cost_request_count, 1);
        assert_eq!(response.cost_status, DiagnosticCostStatus::Unknown);
        assert!(response.known_costs.is_empty());
        assert!(response.error.unwrap().contains("retry_exhausted"));
    }

    #[test]
    fn committed_zero_both_currencies_and_partial_usage_keep_separate_subtotals() {
        let mut fact = receipt(RequestCompletionPersistence::Inserted);
        fact.cost.completeness = CostCompleteness::Partial;
        fact.cost.unknown_component_count = 2;
        fact.cost.incomplete_component_count = 3;
        fact.cost.known_totals.extend([
            DiagnosticMoneyTotal {
                currency: CurrencyCode::parse("USD").unwrap(),
                amount_picos: ExactPicos::try_new(8).unwrap(),
            },
            DiagnosticMoneyTotal {
                currency: CurrencyCode::parse("CNY").unwrap(),
                amount_picos: ExactPicos::ZERO,
            },
        ]);
        let request_ids = vec![fact.request_id.as_str().to_owned()];
        let response = project_receipts(Duration::ZERO, request_ids, [&Ok(fact)]);
        assert!(response.billing_confirmed);
        assert_eq!(response.cost_status, DiagnosticCostStatus::Partial);
        assert_eq!(response.unknown_cost_request_count, 1);
        assert_eq!(
            serde_json::to_value(&response.known_costs).unwrap(),
            json!([{"currency":"CNY","amount_picos":"0"},{"currency":"USD","amount_picos":"15"}])
        );
    }

    #[test]
    fn multiple_exemptions_and_undispatched_requests_have_no_unknown_cost() {
        for (applicability, status) in [
            (
                RequestCompletionCostApplicability::Exempt,
                DiagnosticCostStatus::NotBillable,
            ),
            (
                RequestCompletionCostApplicability::NotApplicable,
                DiagnosticCostStatus::NotApplicable,
            ),
        ] {
            let mut fact = receipt(RequestCompletionPersistence::Inserted);
            fact.cost.applicability = applicability;
            fact.cost.known_totals.clear();
            if applicability == RequestCompletionCostApplicability::Exempt {
                fact.cost.exemptions.extend([
                    DiagnosticCostExemption::CostDisabled,
                    DiagnosticCostExemption::NoEffectiveRateCard,
                ]);
            }
            let ids = vec![fact.request_id.as_str().to_owned()];
            let response = project_receipts(Duration::ZERO, ids, [&Ok(fact)]);
            assert!(response.billing_confirmed);
            assert!(response.known_costs.is_empty());
            assert_eq!(response.cost_status, status);
            assert_eq!(response.unknown_cost_request_count, 0);
            assert_eq!(
                response.cost_exemptions.len(),
                if applicability == RequestCompletionCostApplicability::Exempt {
                    2
                } else {
                    0
                }
            );
        }
    }

    #[test]
    fn subtotal_overflow_preserves_the_other_currency_and_does_not_publish_a_truncated_total() {
        let mut first = receipt(RequestCompletionPersistence::Inserted);
        first.cost.known_totals[0].amount_picos = ExactPicos::try_new(i128::MAX).unwrap();
        let mut second = receipt(RequestCompletionPersistence::AlreadyPersisted);
        second.request_id = RequestRecordId::parse("00000000-0000-4000-8000-000000000002").unwrap();
        second.cost.known_totals.push(DiagnosticMoneyTotal {
            currency: CurrencyCode::parse("CNY").unwrap(),
            amount_picos: ExactPicos::ZERO,
        });
        let ids = vec![
            first.request_id.as_str().to_owned(),
            second.request_id.as_str().to_owned(),
        ];
        let response = project_receipts(Duration::ZERO, ids, [&Ok(first), &Ok(second)]);
        assert!(response.billing_confirmed);
        assert_eq!(response.cost_status, DiagnosticCostStatus::Partial);
        assert_eq!(response.unknown_cost_request_count, 1);
        assert_eq!(
            serde_json::to_value(&response.known_costs).unwrap(),
            json!([{"currency":"CNY","amount_picos":"0"}])
        );
        assert!(response.error.unwrap().contains("subtotal"));
    }

    #[test]
    fn missing_completion_receipt_is_explicitly_unavailable() {
        let completion = Err(RequestCompletionWaitError::DeadlineExceeded);
        let response = project_receipts(
            Duration::ZERO,
            vec!["00000000-0000-4000-8000-000000000001".into()],
            [&completion],
        );

        assert_eq!(response.status, DiagnosticExecutionStatus::Failed);
        assert!(!response.billing_confirmed);
        assert_eq!(
            response.persistence_statuses,
            vec![DiagnosticPersistenceStatus::Unavailable]
        );
        assert_eq!(response.unknown_cost_request_count, 1);
        assert!(response.error.unwrap().contains("deadline exceeded"));
    }

    #[test]
    fn openrouter_chat_image_output_uses_the_native_modalities_template() {
        let request = conversation_image_request(
            ChannelApiIdentity {
                channel_type: ChannelType::Openrouter,
                api_id: cyder_domain::channel::ChannelApiId::ChatCompletions,
            },
            DiagnosticCaseId::ConversationImageOutput,
            "image-model",
        )
        .expect("OpenRouter Chat has a native image-output template");

        assert_eq!(request["model"], "image-model");
        assert_eq!(request["modalities"], json!(["image", "text"]));
        assert_eq!(request["messages"][0]["role"], "user");
    }

    #[test]
    fn newapi_chat_image_output_and_xai_hosted_tool_use_native_templates() {
        let chat = conversation_image_request(
            ChannelApiIdentity {
                channel_type: ChannelType::NewApi,
                api_id: cyder_domain::channel::ChannelApiId::ChatCompletions,
            },
            DiagnosticCaseId::ConversationImageOutput,
            "newapi-image",
        )
        .unwrap();
        assert_eq!(chat["modalities"], json!(["image", "text"]));
        let hosted = conversation_image_request(
            ChannelApiIdentity {
                channel_type: ChannelType::Xai,
                api_id: cyder_domain::channel::ChannelApiId::Responses,
            },
            DiagnosticCaseId::HostedImageTool,
            "grok-host",
        )
        .unwrap();
        assert_eq!(hosted["tools"][0]["type"], "image_generation");
        assert!(hosted["tools"][0].get("model").is_none());
    }
}
