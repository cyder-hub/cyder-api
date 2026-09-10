use super::*;
use cyder_domain::enums::{ActualResponseMode, UpstreamOutcome};
use cyder_domain::request_evidence::{
    ApiKeySnapshot, ErrorFacts, ModelSnapshot, ProviderCredentialSnapshot, ProviderSnapshot,
    RequestRecordId, RequestRecordInput, RequestTiming, RequestTimingInput, SourceSelectionReason,
    SourceSnapshot, TargetSnapshot, TerminalOutcome, UpstreamSnapshot, normalize_url,
};

#[cfg(any(test, feature = "test-support"))]
pub fn success_record_fixture(request_id: &str, received_at: i64) -> DomainRequestRecord {
    let timing = RequestTiming::try_new(RequestTimingInput {
        received_at,
        total_duration_ms: 50,
        upstream_request_sent_at: Some(received_at + 10),
        upstream_request_sent_after_ms: Some(10),
        upstream_response_headers_after_ms: Some(20),
        upstream_first_body_chunk_after_ms: Some(25),
        first_response_body_after_ms: Some(30),
        first_token_after_ms: None,
        max_upstream_response_idle_ms: Some(10),
    })
    .expect("request timing should be valid");
    DomainRequestRecord::try_new(RequestRecordInput {
        request_id: RequestRecordId::parse(request_id).expect("request id should be valid"),
        client_request_id: Some(format!("client-{request_id}")),
        api_key: ApiKeySnapshot {
            id: 101,
            version_id: 102,
            credential_id: 103,
            name: "deleted-later-api-key".to_string(),
            key_prefix: "cyde".to_string(),
            key_last4: "last".to_string(),
        },
        client_ip: Some("127.0.0.1".to_string()),
        operation: RequestOperation::Generation,
        downstream_protocol: DownstreamProtocol::Openai,
        stream_mode: RequestStreamMode::NonStreaming,
        downstream_method: "POST".to_string(),
        downstream_request_url: normalize_url("/ai/openai/v1/chat/completions?token=secret"),
        requested_model_name: Some("gateway-model".to_string()),
        base_requested_model_name: Some("gateway-model".to_string()),
        resolved_patch_suffix: None,
        logical_model: None,
        target: Some(TargetSnapshot {
            provider: ProviderSnapshot {
                id: 201,
                version_id: 202,
                provider_key: "provider-key".to_string(),
                name: "deleted-later-provider".to_string(),
            },
            model: ModelSnapshot {
                id: 301,
                version_id: 302,
                name: "gateway-model".to_string(),
                real_model_name: "upstream-model".to_string(),
                model_kind: ModelKind::Chat,
            },
            source: Some(SourceSnapshot {
                id: 401,
                version_id: 402,
                profile_type: UpstreamProfileType::Openai,
                base_url: normalize_url("https://upstream.example/v1"),
                upstream_protocol: UpstreamProtocol::Openai,
                selection_reason: SourceSelectionReason::ProtocolMatch,
                provider_credential: Some(ProviderCredentialSnapshot {
                    id: 501,
                    key_prefix: "sk-test".to_string(),
                    key_last4: "test".to_string(),
                }),
            }),
        }),
        upstream: Some(UpstreamSnapshot {
            method: Some("POST".to_string()),
            request_url: normalize_url(
                "https://upstream.example/v1/chat/completions?api_key=secret",
            ),
            http_status: Some(200),
        }),
        upstream_outcome: UpstreamOutcome::Succeeded,
        actual_response_mode: ActualResponseMode::NonStreaming,
        downstream_http_status: Some(200),
        outcome: TerminalOutcome::success(ResponseVisibility::HeadersCommitted),
        timing,
    })
    .expect("success record should be valid")
}

#[cfg(any(test, feature = "test-support"))]
pub fn models_list_record_fixture(request_id: &str, received_at: i64) -> DomainRequestRecord {
    DomainRequestRecord::try_new(RequestRecordInput {
        request_id: RequestRecordId::parse(request_id).expect("request id should be valid"),
        client_request_id: None,
        api_key: ApiKeySnapshot {
            id: 101,
            version_id: 102,
            credential_id: 103,
            name: "deleted-later-api-key".to_string(),
            key_prefix: "cyde".to_string(),
            key_last4: "last".to_string(),
        },
        client_ip: Some("127.0.0.1".to_string()),
        operation: RequestOperation::ModelsList,
        downstream_protocol: DownstreamProtocol::Openai,
        stream_mode: RequestStreamMode::NonStreaming,
        downstream_method: "GET".to_string(),
        downstream_request_url: normalize_url("/ai/openai/v1/models"),
        requested_model_name: None,
        base_requested_model_name: None,
        resolved_patch_suffix: None,
        logical_model: None,
        target: None,
        upstream: None,
        upstream_outcome: UpstreamOutcome::NotDispatched,
        actual_response_mode: ActualResponseMode::NonStreaming,
        downstream_http_status: Some(200),
        outcome: TerminalOutcome::success(ResponseVisibility::HeadersCommitted),
        timing: RequestTiming::try_new(RequestTimingInput {
            received_at,
            total_duration_ms: 25,
            upstream_request_sent_at: None,
            upstream_request_sent_after_ms: None,
            upstream_response_headers_after_ms: None,
            upstream_first_body_chunk_after_ms: None,
            first_response_body_after_ms: None,
            first_token_after_ms: None,
            max_upstream_response_idle_ms: None,
        })
        .expect("Models List timing should be valid"),
    })
    .expect("Models List record should be valid")
}

#[cfg(any(test, feature = "test-support"))]
pub fn parse_error_record_fixture(request_id: &str, received_at: i64) -> DomainRequestRecord {
    DomainRequestRecord::try_new(RequestRecordInput {
        request_id: RequestRecordId::parse(request_id).expect("request id should be valid"),
        client_request_id: Some("parse-error-client".to_string()),
        api_key: ApiKeySnapshot {
            id: 101,
            version_id: 102,
            credential_id: 103,
            name: "deleted-later-api-key".to_string(),
            key_prefix: "cyde".to_string(),
            key_last4: "last".to_string(),
        },
        client_ip: Some("127.0.0.1".to_string()),
        operation: RequestOperation::Generation,
        downstream_protocol: DownstreamProtocol::Openai,
        stream_mode: RequestStreamMode::Unknown,
        downstream_method: "POST".to_string(),
        downstream_request_url: normalize_url("/ai/openai/v1/chat/completions"),
        requested_model_name: None,
        base_requested_model_name: None,
        resolved_patch_suffix: None,
        logical_model: None,
        target: None,
        upstream: None,
        upstream_outcome: UpstreamOutcome::NotDispatched,
        actual_response_mode: ActualResponseMode::NonStreaming,
        downstream_http_status: Some(400),
        outcome: TerminalOutcome::error(
            ExecutionStage::Parse,
            ResponseVisibility::NotVisible,
            ErrorFacts::try_new(
                ProxyErrorCode::InvalidRequestError,
                400,
                None,
                None,
                "The request body is invalid.",
            )
            .expect("error facts should be valid"),
        )
        .expect("error outcome should be valid"),
        timing: RequestTiming::try_new(RequestTimingInput {
            received_at,
            total_duration_ms: 10,
            upstream_request_sent_at: None,
            upstream_request_sent_after_ms: None,
            upstream_response_headers_after_ms: None,
            upstream_first_body_chunk_after_ms: None,
            first_response_body_after_ms: None,
            first_token_after_ms: None,
            max_upstream_response_idle_ms: None,
        })
        .expect("parse error timing should be valid"),
    })
    .expect("parse error record should be valid")
}
