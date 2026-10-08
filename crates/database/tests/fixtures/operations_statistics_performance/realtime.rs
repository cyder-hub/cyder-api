use super::*;
use cyder_database::{
    terminal_v19::TerminalRequestInputV19,
    terminal_v20::{TerminalRequestInputV20, TerminalStoreV20},
};
use cyder_domain::{
    enums::{DownstreamProtocol, RequestOperation},
    request_evidence::{
        RequestRecordId,
        v17::{
            EvidenceTerminalStageV17, EvidenceTerminalStatusV17, EvidenceTerminalV17,
            RequestRecordV17,
        },
        v19::{EvidenceEnvelopeV19, EvidenceEnvelopeV19Input},
        v20::{EvidenceEnvelopeV20, EvidenceEnvelopeV20Input},
    },
    usage::v2::RequestUsageFact,
    user::UserIdentity,
};

pub(super) async fn realtime_receipt(
    database: &cyder_database::runtime::DatabaseRuntime,
    fixture: &Fixture,
) -> i64 {
    let received_at = fixture.as_of_ms + 1000;
    let record = RequestRecordV17::try_new(RequestRecordV17 {
        request_id: RequestRecordId::parse(uuid::Uuid::new_v4().to_string()).unwrap(),
        api_key_id: 8000,
        operation: RequestOperation::Conversation,
        downstream_protocol: DownstreamProtocol::Openai,
        execution: None,
        terminal: EvidenceTerminalV17 {
            status: EvidenceTerminalStatusV17::Cancelled,
            stage: EvidenceTerminalStageV17::PreDispatch,
            downstream_formed: false,
        },
    })
    .unwrap();
    let graph_input = EvidenceEnvelopeV19Input {
        request_record: record,
        usage_fact: RequestUsageFact::not_applicable(),
        rating_context: None,
        cost_fact: None,
        terminal_credit: None,
        diagnostics: vec![],
        artifact_initial_manifests: vec![],
    };
    let envelope = EvidenceEnvelopeV20::try_new(EvidenceEnvelopeV20Input {
        user_identity: UserIdentity::try_new(fixture.users[0], "pre1_capacity_0").unwrap(),
        graph: graph_input.clone(),
    })
    .unwrap();
    let graph = TerminalRequestInputV19 {
        record_id: RECORD_BASE + fixture.requests() + 1,
        api_key_version_id: 9000,
        api_key_credential_id: 10000,
        client_request_id: None,
        client_ip: Some("127.0.0.1".into()),
        logical_model_id: None,
        logical_model_version_id: None,
        requested_model_name: "unidentified-call".into(),
        base_requested_model_name: Some("unidentified-call".into()),
        resolved_patch_suffix: None,
        requested_model_namespace: "PHYSICAL".into(),
        requested_model_variant: "BASE".into(),
        visibility: "not_visible".into(),
        upstream_outcome: "NOT_DISPATCHED".into(),
        actual_response_mode: "NOT_FORMED".into(),
        error_code: Some("REQUEST_CANCELLED".into()),
        received_at,
        persisted_at: received_at + 1,
        total_duration_ms: 1,
        upstream_request_sent_after_ms: None,
        first_response_body_after_ms: None,
        first_token_after_ms: None,
        upstream_request_sent_at: None,
        upstream_response_headers_after_ms: None,
        upstream_first_body_chunk_after_ms: None,
        max_upstream_response_idle_ms: None,
        downstream_route_id: "openai.chat".into(),
        upstream_http_status: None,
        downstream_http_status: None,
        error_http_status: None,
        timeout_phase: None,
        retry_after_seconds: None,
        error_summary: Some("capacity cancellation".into()),
        error_summary_truncated: Some(false),
        error_summary_original_bytes: Some(21),
        channel: None,
        diagnostic_context: None,
        billing_profiles: vec![],
        envelope: EvidenceEnvelopeV19::try_new(graph_input).unwrap(),
    };
    TerminalStoreV20::persist(
        database,
        TerminalRequestInputV20 {
            graph,
            envelope,
            sensitive_content_summary: None,
        },
    )
    .await
    .unwrap();
    RECORD_BASE + fixture.requests() + 1
}
