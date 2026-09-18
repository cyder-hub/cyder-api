use super::*;
use cyder_domain::enums::{ActualResponseMode, UpstreamOutcome};
use cyder_domain::request_evidence::{
    ApiKeySnapshot, ChannelApiSelectionReason, ErrorFacts, FrozenRequestPatchSnapshot,
    ModelSnapshot, ProviderSnapshot, RequestRecordId, RequestRecordInput, RequestTiming,
    RequestTimingInput, SelectedChannelApiSnapshot, TargetSnapshot, TerminalOutcome,
    UpstreamSnapshot, normalize_url,
};
use cyder_domain::{
    channel::{
        ApiRequestContractId, CHANNEL_RULES_VERSION, ChannelApiId, ChannelApiIdentity,
        ChannelCredentialForm, ChannelType, FrozenChannelApiIdentity,
        FrozenChannelApiIdentityInput,
    },
    provider::ProviderCredentialSummary,
    request_patch::evaluate_request_patch_variants_for_channel,
};

/// Current fixture admission. Unknown observed meters remain unknown; free
/// billing does not manufacture provider-reported zero usage.
#[cfg(any(test, feature = "test-support"))]
pub fn terminal_envelope_fixture(
    record: DomainRequestRecord,
) -> Result<
    cyder_domain::request_evidence::EvidenceEnvelopeV15,
    cyder_domain::request_evidence::EvidenceEnvelopeValidationError,
> {
    use cyder_domain::{
        enums::BillingMode,
        request_evidence::{
            EvidenceEnvelopeV15, EvidenceEnvelopeV15Input, build_initial_cost_fact,
        },
        usage::{UsageFinality, UsageObservation, UsageProducerProfile},
    };
    let dispatched = record.timing().upstream_request_sent_at;
    let usage = dispatched.map(|_| {
        let api = record
            .target()
            .expect("validated dispatched fixture has a target")
            .channel_api
            .as_ref()
            .expect("validated dispatched fixture has a selected API");
        let profile = UsageProducerProfile::for_request(
            api.identity().request_contract().wire_protocol(),
            record.operation(),
        )
        .expect("validated fixture has a supported usage profile");
        UsageFact::freeze(UsageObservation::dispatched(profile), UsageFinality::Final)
            .expect("empty dispatched observation is a valid unknown-usage fixture")
            .fact
    });
    let billing = dispatched
        .filter(|_| {
            usage.as_ref().is_some_and(|fact| {
                fact.billability() == cyder_domain::usage::UsageBillability::Billable
            })
        })
        .map(|timestamp| {
            BillingContextSnapshot::try_new(timestamp, BillingMode::Free, None, None, None)
                .expect("validated dispatch timestamp is a valid free billing fixture")
        });
    let cost = build_initial_cost_fact(&record, usage.as_ref(), billing.as_ref(), None)?;
    EvidenceEnvelopeV15::try_new(EvidenceEnvelopeV15Input {
        request_record: record,
        usage_fact: usage,
        billing_context: billing,
        rating_context: None,
        initial_cost_fact: cost,
        usd_initial_capture: None,
        terminal_credit: None,
        diagnostic_events: vec![],
        artifact_initial_manifests: vec![],
    })
}

#[cfg(any(test, feature = "test-support"))]
pub fn success_record_fixture(request_id: &str, received_at: i64) -> DomainRequestRecord {
    let identity = FrozenChannelApiIdentity::try_from(FrozenChannelApiIdentityInput {
        provider_id: 201,
        provider_version_id: 202,
        model_id: 301,
        model_version_id: 302,
        api: ChannelApiIdentity {
            channel_type: ChannelType::Openai,
            api_id: ChannelApiId::ChatCompletions,
        },
        request_contract: ApiRequestContractId::ChatCompletions,
        rules_version: CHANNEL_RULES_VERSION,
    })
    .expect("fixture selected API identity should be valid");
    let patch = FrozenRequestPatchSnapshot::capture(
        identity,
        &evaluate_request_patch_variants_for_channel(
            &[],
            201,
            ChannelType::Openai,
            ApiRequestContractId::ChatCompletions,
            Some(301),
            None,
        ),
    )
    .expect("fixture empty four-layer Patch evaluation should be valid");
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
            channel_api: Some(
                SelectedChannelApiSnapshot::try_new(
                    identity,
                    ChannelApiSelectionReason::ProtocolMatch,
                    Some(&ProviderCredentialSummary {
                        id: 501,
                        provider_id: 201,
                        credential_form: ChannelCredentialForm::ApiKey,
                        description: None,
                        key_prefix: "sk-test".to_string(),
                        key_last4: "test".to_string(),
                        is_enabled: true,
                        created_at: received_at - 1,
                        updated_at: received_at - 1,
                    }),
                    Some(patch),
                )
                .expect("fixture selected API snapshot should be valid"),
            ),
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
