use std::collections::BTreeSet;

use cyder_domain::{
    channel::ChannelApiIdentity,
    enums::DownstreamProtocol,
    model::{ModelCapability, ModelCapabilitySet},
    model_diagnostics::{DIAGNOSTIC_TEMPLATE_VERSION, DiagnosticCaseId, diagnostic_case},
};
use serde_json::{Value, json};
use thiserror::Error;

use super::execution::DiagnosticBufferedResponse;
use crate::proxy::utility::observe_gemini_count_tokens_response;

const QUICK_CASE_ORDER: [DiagnosticCaseId; 7] = [
    DiagnosticCaseId::ConversationTextNonStreaming,
    DiagnosticCaseId::EmbeddingBasic,
    DiagnosticCaseId::RerankBasic,
    DiagnosticCaseId::CountTokensBasic,
    DiagnosticCaseId::ImageGeneration,
    DiagnosticCaseId::ImageEdit,
    DiagnosticCaseId::HostedImageTool,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct QuickDiagnosticSelection {
    pub(crate) case_id: DiagnosticCaseId,
    pub(crate) api: ChannelApiIdentity,
}

pub(crate) fn select_quick_diagnostic(
    capabilities: &ModelCapabilitySet,
    apis: &[ChannelApiIdentity],
) -> Option<QuickDiagnosticSelection> {
    QUICK_CASE_ORDER.iter().find_map(|case_id| {
        let definition = diagnostic_case(*case_id);
        if !capabilities.contains(definition.required_capability) {
            return None;
        }
        apis.iter().copied().find_map(|api| {
            api.definition()
                .ok()
                .filter(|api| api.implements_operation(definition.operation))
                .map(|_| QuickDiagnosticSelection {
                    case_id: *case_id,
                    api,
                })
        })
    })
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct UtilityDiagnosticTemplate {
    pub(crate) template_version: u32,
    pub(crate) case_id: DiagnosticCaseId,
    pub(crate) downstream_protocol: DownstreamProtocol,
    pub(crate) operation_name: &'static str,
    pub(crate) request: Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub(crate) enum UtilityTemplateError {
    #[error("the case is not a Utility diagnostic")]
    UnsupportedCase,
    #[error("the selected API does not implement the Utility operation")]
    UnsupportedApi,
}

pub(crate) fn build_utility_template(
    api: ChannelApiIdentity,
    case_id: DiagnosticCaseId,
    requested_model: &str,
) -> Result<UtilityDiagnosticTemplate, UtilityTemplateError> {
    let definition = diagnostic_case(case_id);
    let api_definition = api
        .definition()
        .map_err(|_| UtilityTemplateError::UnsupportedApi)?;
    if !api_definition.implements_operation(definition.operation) {
        return Err(UtilityTemplateError::UnsupportedApi);
    }
    let (downstream_protocol, operation_name, request) = match case_id {
        DiagnosticCaseId::EmbeddingBasic => (
            DownstreamProtocol::Openai,
            "embeddings",
            json!({"model":requested_model,"input":"cyder diagnostic embedding"}),
        ),
        DiagnosticCaseId::RerankBasic => (
            DownstreamProtocol::Openai,
            "rerank",
            json!({
                "model":requested_model,
                "query":"gateway stability",
                "documents":["gateway stability and observability","decorative marketing copy"],
                "top_n":2,
                "return_documents":true
            }),
        ),
        DiagnosticCaseId::CountTokensBasic => (
            DownstreamProtocol::Gemini,
            "countTokens",
            json!({"contents":[{"role":"user","parts":[{"text":"count these diagnostic tokens"}]}]}),
        ),
        _ => return Err(UtilityTemplateError::UnsupportedCase),
    };
    Ok(UtilityDiagnosticTemplate {
        template_version: DIAGNOSTIC_TEMPLATE_VERSION,
        case_id,
        downstream_protocol,
        operation_name,
        request,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub(crate) enum UtilityAssertionFailure {
    #[error("the HTTP response was not successful")]
    HttpFailure,
    #[error("the response JSON is invalid")]
    InvalidJson,
    #[error("the response is missing recognized usage")]
    MissingUsage,
    #[error("the embedding response has an invalid vector contract")]
    InvalidEmbedding,
    #[error("the rerank response has invalid indexes, scores, or ordering")]
    InvalidRerank,
    #[error("the countTokens response has an invalid count contract")]
    InvalidCountTokens,
}

pub(crate) fn assert_utility_response(
    case_id: DiagnosticCaseId,
    response: &DiagnosticBufferedResponse,
) -> Result<(), UtilityAssertionFailure> {
    if !response.status.is_success() {
        return Err(UtilityAssertionFailure::HttpFailure);
    }
    let value: Value =
        serde_json::from_slice(&response.body).map_err(|_| UtilityAssertionFailure::InvalidJson)?;
    match case_id {
        DiagnosticCaseId::EmbeddingBasic => assert_embedding(&value),
        DiagnosticCaseId::RerankBasic => assert_rerank(&value),
        DiagnosticCaseId::CountTokensBasic => assert_count_tokens(&value),
        _ => Err(UtilityAssertionFailure::InvalidJson),
    }
}

fn assert_embedding(value: &Value) -> Result<(), UtilityAssertionFailure> {
    let data = value
        .get("data")
        .and_then(Value::as_array)
        .filter(|data| data.len() == 1)
        .ok_or(UtilityAssertionFailure::InvalidEmbedding)?;
    let item = &data[0];
    if item.get("index").and_then(Value::as_u64) != Some(0) {
        return Err(UtilityAssertionFailure::InvalidEmbedding);
    }
    let vector = item
        .get("embedding")
        .and_then(Value::as_array)
        .filter(|vector| !vector.is_empty())
        .ok_or(UtilityAssertionFailure::InvalidEmbedding)?;
    if !vector
        .iter()
        .all(|value| value.as_f64().is_some_and(f64::is_finite))
    {
        return Err(UtilityAssertionFailure::InvalidEmbedding);
    }
    if value
        .pointer("/usage/total_tokens")
        .and_then(Value::as_u64)
        .is_none()
    {
        return Err(UtilityAssertionFailure::MissingUsage);
    }
    Ok(())
}

fn assert_rerank(value: &Value) -> Result<(), UtilityAssertionFailure> {
    let results = value
        .get("results")
        .and_then(Value::as_array)
        .filter(|results| !results.is_empty() && results.len() <= 2)
        .ok_or(UtilityAssertionFailure::InvalidRerank)?;
    let mut indexes = BTreeSet::new();
    let mut previous_score = f64::INFINITY;
    for result in results {
        let index = result
            .get("index")
            .and_then(Value::as_u64)
            .filter(|index| *index < 2)
            .ok_or(UtilityAssertionFailure::InvalidRerank)?;
        let score = result
            .get("relevance_score")
            .and_then(Value::as_f64)
            .filter(|score| score.is_finite())
            .ok_or(UtilityAssertionFailure::InvalidRerank)?;
        if !indexes.insert(index) || score > previous_score {
            return Err(UtilityAssertionFailure::InvalidRerank);
        }
        previous_score = score;
    }
    let has_usage = value
        .pointer("/usage/total_tokens")
        .and_then(Value::as_u64)
        .is_some()
        || value
            .pointer("/meta/tokens/input_tokens")
            .and_then(Value::as_u64)
            .is_some()
        || value
            .pointer("/meta/billed_units/search_units")
            .and_then(Value::as_u64)
            .is_some();
    if !has_usage {
        return Err(UtilityAssertionFailure::MissingUsage);
    }
    Ok(())
}

fn assert_count_tokens(value: &Value) -> Result<(), UtilityAssertionFailure> {
    observe_gemini_count_tokens_response(value)
        .map(|_| ())
        .map_err(|_| UtilityAssertionFailure::InvalidCountTokens)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Bytes, http::HeaderMap};
    use cyder_domain::{
        channel::{ChannelApiId, ChannelType},
        enums::RequestOperation,
    };

    fn response(value: Value) -> DiagnosticBufferedResponse {
        DiagnosticBufferedResponse {
            status: axum::http::StatusCode::OK,
            headers: HeaderMap::new(),
            body: Bytes::from(serde_json::to_vec(&value).unwrap()),
        }
    }

    #[test]
    fn quick_selection_uses_the_fixed_capability_order() {
        let apis = [
            ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::Embeddings,
            },
            ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::ChatCompletions,
            },
        ];
        let capabilities = ModelCapabilitySet::from_array([
            ModelCapability::Embedding,
            ModelCapability::Conversation,
            ModelCapability::ConversationImageOutput,
        ]);
        let selected = select_quick_diagnostic(&capabilities, &apis).unwrap();
        assert_eq!(
            selected.case_id,
            DiagnosticCaseId::ConversationTextNonStreaming
        );
        assert_eq!(selected.api.api_id, ChannelApiId::ChatCompletions);

        let embedding = select_quick_diagnostic(
            &ModelCapabilitySet::from_array([ModelCapability::Embedding]),
            &apis,
        )
        .unwrap();
        assert_eq!(embedding.case_id, DiagnosticCaseId::EmbeddingBasic);
    }

    #[test]
    fn utility_templates_use_the_actual_operation_contract() {
        let cases = [
            (
                ChannelApiIdentity {
                    channel_type: ChannelType::Openai,
                    api_id: ChannelApiId::Embeddings,
                },
                DiagnosticCaseId::EmbeddingBasic,
                RequestOperation::Embedding,
            ),
            (
                ChannelApiIdentity {
                    channel_type: ChannelType::Siliconflow,
                    api_id: ChannelApiId::Rerank,
                },
                DiagnosticCaseId::RerankBasic,
                RequestOperation::Rerank,
            ),
            (
                ChannelApiIdentity {
                    channel_type: ChannelType::NewApi,
                    api_id: ChannelApiId::Embeddings,
                },
                DiagnosticCaseId::EmbeddingBasic,
                RequestOperation::Embedding,
            ),
            (
                ChannelApiIdentity {
                    channel_type: ChannelType::NewApi,
                    api_id: ChannelApiId::Rerank,
                },
                DiagnosticCaseId::RerankBasic,
                RequestOperation::Rerank,
            ),
            (
                ChannelApiIdentity {
                    channel_type: ChannelType::Gemini,
                    api_id: ChannelApiId::CountTokens,
                },
                DiagnosticCaseId::CountTokensBasic,
                RequestOperation::CountTokens,
            ),
        ];
        for (api, case_id, operation) in cases {
            let template = build_utility_template(api, case_id, "model").unwrap();
            assert_eq!(template.template_version, DIAGNOSTIC_TEMPLATE_VERSION);
            assert!(api.definition().unwrap().implements_operation(operation));
            if operation == RequestOperation::CountTokens {
                assert!(template.request.get("model").is_none());
            }
        }
    }

    #[test]
    fn embedding_rerank_and_count_tokens_assertions_have_positive_and_negative_cases() {
        assert!(
            assert_utility_response(
                DiagnosticCaseId::EmbeddingBasic,
                &response(
                    json!({"data":[{"index":0,"embedding":[0.1,-0.2]}],"usage":{"total_tokens":2}})
                )
            )
            .is_ok()
        );
        assert_eq!(
            assert_utility_response(
                DiagnosticCaseId::EmbeddingBasic,
                &response(json!({"data":[{"index":0,"embedding":[0.1]}]}))
            ),
            Err(UtilityAssertionFailure::MissingUsage)
        );
        assert_eq!(
            assert_utility_response(
                DiagnosticCaseId::EmbeddingBasic,
                &response(json!({"data":[{"index":0,"embedding":[]}],"usage":{"total_tokens":1}}))
            ),
            Err(UtilityAssertionFailure::InvalidEmbedding)
        );

        assert!(
            assert_utility_response(
                DiagnosticCaseId::RerankBasic,
                &response(json!({
                    "results":[{"index":1,"relevance_score":0.9},{"index":0,"relevance_score":0.4}],
                    "meta":{"billed_units":{"search_units":1}}
                }))
            )
            .is_ok()
        );
        assert_eq!(
            assert_utility_response(
                DiagnosticCaseId::RerankBasic,
                &response(json!({
                    "results":[{"index":0,"relevance_score":0.4},{"index":1,"relevance_score":0.9}],
                    "usage":{"total_tokens":2}
                }))
            ),
            Err(UtilityAssertionFailure::InvalidRerank)
        );
        assert!(
            assert_utility_response(
                DiagnosticCaseId::CountTokensBasic,
                &response(json!({"totalTokens":3}))
            )
            .is_ok()
        );
        assert_eq!(
            assert_utility_response(
                DiagnosticCaseId::CountTokensBasic,
                &response(json!({"totalTokens":-1}))
            ),
            Err(UtilityAssertionFailure::InvalidCountTokens)
        );
    }
}
