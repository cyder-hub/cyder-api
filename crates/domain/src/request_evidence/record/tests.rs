use super::*;
use crate::{
    channel::{
        ApiRequestContractId, CHANNEL_RULES_VERSION, ChannelApiId, ChannelApiIdentity,
        ChannelCredentialForm, ChannelType, FrozenChannelApiIdentity,
        FrozenChannelApiIdentityInput,
    },
    enums::{ModelKind, ProxyErrorCode},
    provider::ProviderCredentialSummary,
    request_patch::evaluate_request_patch_variants_for_channel,
};

fn identity() -> FrozenChannelApiIdentity {
    FrozenChannelApiIdentity::try_from(FrozenChannelApiIdentityInput {
        provider_id: 1,
        provider_version_id: 11,
        model_id: 2,
        model_version_id: 22,
        api: ChannelApiIdentity {
            channel_type: ChannelType::Openai,
            api_id: ChannelApiId::Responses,
        },
        request_contract: ApiRequestContractId::Responses,
        rules_version: CHANNEL_RULES_VERSION,
    })
    .unwrap()
}

fn credential() -> ProviderCredentialSummary {
    ProviderCredentialSummary {
        id: 5,
        provider_id: 1,
        credential_form: ChannelCredentialForm::ApiKey,
        description: Some("not part of evidence".into()),
        key_prefix: "sk-demo".into(),
        key_last4: "1234".into(),
        is_enabled: true,
        created_at: 0,
        updated_at: 0,
    }
}

fn patch() -> FrozenRequestPatchSnapshot {
    let evaluation = evaluate_request_patch_variants_for_channel(
        &[],
        1,
        ChannelType::Openai,
        ApiRequestContractId::Responses,
        Some(2),
        None,
    );
    FrozenRequestPatchSnapshot::capture(identity(), &evaluation).unwrap()
}

pub(crate) fn input() -> RequestRecordInput {
    RequestRecordInput {
        request_id: RequestRecordId::parse("7a24ee24-6268-47f0-89ce-e76e501ef101").unwrap(),
        client_request_id: None,
        api_key: ApiKeySnapshot {
            id: 3,
            version_id: 33,
            credential_id: 4,
            name: "downstream".into(),
            key_prefix: "cyder-a".into(),
            key_last4: "5678".into(),
        },
        client_ip: None,
        operation: RequestOperation::Generation,
        downstream_protocol: DownstreamProtocol::Openai,
        stream_mode: RequestStreamMode::NonStreaming,
        downstream_method: "POST".into(),
        downstream_request_url: None,
        requested_model_name: Some("provider/model".into()),
        base_requested_model_name: Some("provider/model".into()),
        resolved_patch_suffix: None,
        logical_model: None,
        target: Some(TargetSnapshot {
            provider: ProviderSnapshot {
                id: 1,
                version_id: 11,
                provider_key: "provider".into(),
                name: "provider-at-dispatch".into(),
            },
            model: ModelSnapshot {
                id: 2,
                version_id: 22,
                name: "model".into(),
                real_model_name: "remote-model".into(),
                model_kind: ModelKind::Chat,
            },
            channel_api: Some(
                SelectedChannelApiSnapshot::try_new(
                    identity(),
                    ChannelApiSelectionReason::ChannelDefault,
                    Some(&credential()),
                    Some(patch()),
                )
                .unwrap(),
            ),
        }),
        upstream: Some(UpstreamSnapshot {
            method: Some("POST".into()),
            request_url: normalize_url("https://example.com/v1/responses?key=sensitive#sensitive"),
            http_status: Some(200),
        }),
        upstream_outcome: UpstreamOutcome::Succeeded,
        actual_response_mode: ActualResponseMode::NonStreaming,
        downstream_http_status: Some(200),
        outcome: TerminalOutcome::success(ResponseVisibility::HeadersCommitted),
        timing: RequestTiming::try_new(RequestTimingInput {
            received_at: 1_000,
            total_duration_ms: 10,
            upstream_request_sent_at: Some(1_001),
            upstream_request_sent_after_ms: Some(1),
            upstream_response_headers_after_ms: Some(5),
            upstream_first_body_chunk_after_ms: Some(6),
            first_response_body_after_ms: Some(9),
            first_token_after_ms: None,
            max_upstream_response_idle_ms: Some(1),
        })
        .unwrap(),
    }
}

#[test]
fn frozen_selection_reason_cannot_claim_a_non_default_api_or_mismatched_wire() {
    let mut input = input();
    let api = input.target.as_ref().unwrap().channel_api.as_ref().unwrap();
    let identity = api.identity();
    input.target.as_mut().unwrap().channel_api = Some(
        SelectedChannelApiSnapshot::try_new(
            identity,
            ChannelApiSelectionReason::ProtocolMatch,
            Some(&credential()),
            Some(patch()),
        )
        .unwrap(),
    );
    assert!(RequestRecord::try_new(input.clone()).is_err());
    input.downstream_protocol = DownstreamProtocol::Responses;
    assert!(RequestRecord::try_new(input).is_ok());
    let identity = FrozenChannelApiIdentity::try_from(FrozenChannelApiIdentityInput {
        provider_id: 1,
        provider_version_id: 11,
        model_id: 2,
        model_version_id: 22,
        api: ChannelApiIdentity {
            channel_type: ChannelType::Openai,
            api_id: ChannelApiId::ChatCompletions,
        },
        request_contract: ApiRequestContractId::ChatCompletions,
        rules_version: CHANNEL_RULES_VERSION,
    })
    .unwrap();
    assert!(
        SelectedChannelApiSnapshot::try_new(
            identity,
            ChannelApiSelectionReason::ChannelDefault,
            None,
            None
        )
        .is_err()
    );
    assert!(
        SelectedChannelApiSnapshot::try_new(
            identity,
            ChannelApiSelectionReason::OnlyLegalApi,
            None,
            None
        )
        .is_ok()
    );
}

fn before_dispatch() -> RequestRecordInput {
    let mut input = input();
    input.target = None;
    input.upstream = None;
    input.upstream_outcome = UpstreamOutcome::NotDispatched;
    input.stream_mode = RequestStreamMode::Unknown;
    input.actual_response_mode = ActualResponseMode::NotFormed;
    input.downstream_http_status = None;
    input.outcome = TerminalOutcome::error(
        ExecutionStage::Parse,
        ResponseVisibility::NotVisible,
        ErrorFacts::try_new(
            ProxyErrorCode::InvalidRequestError,
            400,
            None,
            None,
            "invalid request",
        )
        .unwrap(),
    )
    .unwrap();
    input.timing = RequestTiming::try_new(RequestTimingInput {
        received_at: 1_000,
        total_duration_ms: 0,
        upstream_request_sent_at: None,
        upstream_request_sent_after_ms: None,
        upstream_response_headers_after_ms: None,
        upstream_first_body_chunk_after_ms: None,
        first_response_body_after_ms: None,
        first_token_after_ms: None,
        max_upstream_response_idle_ms: None,
    })
    .unwrap();
    input
}

#[test]
fn current_record_freezes_channel_credential_patch_and_actual_target_without_source() {
    let mut input = input();
    let record = RequestRecord::try_new(input.clone()).unwrap();
    input.target.as_mut().unwrap().provider.version_id = 12;
    input.target.as_mut().unwrap().model.real_model_name = "changed".into();
    let api = record.target().unwrap().channel_api.as_ref().unwrap();
    assert_eq!(api.identity().provider_version_id(), 11);
    assert_eq!(api.identity().model_version_id(), 22);
    assert_eq!(
        api.selection_reason(),
        ChannelApiSelectionReason::ChannelDefault
    );
    assert_eq!(api.provider_credential().unwrap().id(), 5);
    assert_eq!(
        api.provider_credential().unwrap().credential_form(),
        ChannelCredentialForm::ApiKey
    );
    assert_eq!(api.provider_credential().unwrap().key_prefix(), "sk-demo");
    assert_eq!(api.provider_credential().unwrap().key_last4(), "1234");
    assert!(api.request_patch().unwrap().executable());
    assert_eq!(
        record.target().unwrap().model.real_model_name,
        "remote-model"
    );
    let json = serde_json::to_string(&record).unwrap();
    assert_eq!(
        json,
        include_str!("fixtures/channel_record.json").trim_end()
    );
    use sha2::{Digest, Sha256};
    assert_eq!(
        format!("{:x}", Sha256::digest(json.as_bytes())),
        "76d1271cef047c27146291f050824eaffe57ffe4d09950723d80280a644948de"
    );
    assert!(!json.contains("source_id"));
    assert!(!json.contains("profile_type"));
    assert!(!json.contains("sensitive"));
    assert!(!json.contains("not part of evidence"));
    assert!(!json.contains("_sealed"));
    assert!(json.contains("\"api_id\":\"responses\""));
    assert!(json.contains("\"provider_base\":null"));
}

#[test]
fn parse_failure_has_no_fabricated_target_or_credential() {
    let record = RequestRecord::try_new(before_dispatch()).unwrap();
    assert!(record.target().is_none());
    assert!(record.upstream().is_none());
    assert_eq!(record.upstream_outcome(), UpstreamOutcome::NotDispatched);
    assert_eq!(
        record.requested_model_namespace(),
        RequestedModelNamespace::Physical
    );
    assert_eq!(
        record.requested_model_variant(),
        RequestedModelVariant::Base
    );
}

#[test]
fn frozen_root_or_version_mismatch_cannot_enter_current_record() {
    for field in 0..4 {
        let mut invalid = input();
        let target = invalid.target.as_mut().unwrap();
        match field {
            0 => target.provider.id = 2,
            1 => target.provider.version_id = 12,
            2 => target.model.id = 3,
            _ => target.model.version_id = 23,
        }
        assert_eq!(
            RequestRecord::try_new(invalid).unwrap_err().field,
            "target.channel_api"
        );
    }
    let mut invalid = input();
    invalid.operation = RequestOperation::Embedding;
    assert_eq!(
        RequestRecord::try_new(invalid).unwrap_err().field,
        "target.channel_api"
    );
}

#[test]
fn dispatch_cannot_omit_api_credential_patch_method_or_actual_url() {
    for field in 0..5 {
        let mut invalid = input();
        match field {
            0 => invalid.target.as_mut().unwrap().channel_api = None,
            1 => {
                invalid.target.as_mut().unwrap().channel_api = Some(
                    SelectedChannelApiSnapshot::try_new(
                        identity(),
                        ChannelApiSelectionReason::OnlyLegalApi,
                        None,
                        Some(patch()),
                    )
                    .unwrap(),
                )
            }
            2 => {
                invalid.target.as_mut().unwrap().channel_api = Some(
                    SelectedChannelApiSnapshot::try_new(
                        identity(),
                        ChannelApiSelectionReason::OnlyLegalApi,
                        Some(&credential()),
                        None,
                    )
                    .unwrap(),
                )
            }
            3 => invalid.upstream.as_mut().unwrap().method = None,
            _ => invalid.upstream.as_mut().unwrap().request_url = None,
        }
        assert!(RequestRecord::try_new(invalid).is_err());
    }
}

#[test]
fn foreign_disabled_or_wrong_form_credentials_are_rejected_before_freeze() {
    for field in 0..4 {
        let mut invalid = credential();
        match field {
            0 => invalid.id = 0,
            1 => invalid.provider_id = 2,
            2 => invalid.is_enabled = false,
            _ => invalid.credential_form = ChannelCredentialForm::VertexServiceAccount,
        }
        assert!(
            SelectedChannelApiSnapshot::try_new(
                identity(),
                ChannelApiSelectionReason::ProtocolMatch,
                Some(&invalid),
                Some(patch())
            )
            .is_err()
        );
    }
    let mut invalid = credential();
    invalid.key_prefix = "x".repeat(17);
    assert!(
        SelectedChannelApiSnapshot::try_new(
            identity(),
            ChannelApiSelectionReason::ProtocolMatch,
            Some(&invalid),
            None
        )
        .is_err()
    );
}

#[test]
fn local_directory_downstream_body_timing_is_not_a_business_dispatch() {
    let mut input = before_dispatch();
    input.operation = RequestOperation::ModelsList;
    input.stream_mode = RequestStreamMode::NonStreaming;
    input.downstream_method = "GET".into();
    input.actual_response_mode = ActualResponseMode::NonStreaming;
    input.downstream_http_status = Some(200);
    input.outcome = TerminalOutcome::success(ResponseVisibility::HeadersCommitted);
    input.timing.first_response_body_after_ms = Some(0);
    let record = RequestRecord::try_new(input).unwrap();
    assert_eq!(record.upstream_outcome(), UpstreamOutcome::NotDispatched);
    assert!(record.target().is_none());
}

#[test]
fn invalid_uuid_terminal_timing_and_forged_cancellation_status_are_rejected() {
    let mut invalid = before_dispatch();
    invalid.request_id = serde_json::from_str("\"not-a-uuid\"").unwrap();
    assert_eq!(
        RequestRecord::try_new(invalid).unwrap_err().field,
        "request_id"
    );
    let mut invalid = input();
    invalid.timing.completed_at += 1;
    assert_eq!(RequestRecord::try_new(invalid).unwrap_err().field, "timing");
    let mut invalid = before_dispatch();
    invalid.outcome.status = RequestRecordStatus::Cancelled;
    assert_eq!(
        RequestRecord::try_new(invalid).unwrap_err().field,
        "outcome.status"
    );
    let mut invalid = before_dispatch();
    invalid.timing.upstream_response_headers_after_ms = Some(0);
    assert_eq!(RequestRecord::try_new(invalid).unwrap_err().field, "timing");
}

#[test]
fn successful_model_response_cannot_claim_no_dispatch() {
    let mut invalid = input();
    invalid.upstream_outcome = UpstreamOutcome::NotDispatched;
    invalid.timing = before_dispatch().timing;
    assert!(RequestRecord::try_new(invalid).is_err());
}

#[test]
fn embedding_dispatch_has_independent_utility_identity_and_no_patch_snapshot() {
    let identity = FrozenChannelApiIdentity::try_from(FrozenChannelApiIdentityInput {
        provider_id: 1,
        provider_version_id: 11,
        model_id: 2,
        model_version_id: 22,
        api: ChannelApiIdentity {
            channel_type: ChannelType::Openai,
            api_id: ChannelApiId::Embeddings,
        },
        request_contract: ApiRequestContractId::OpenaiEmbeddings,
        rules_version: CHANNEL_RULES_VERSION,
    })
    .unwrap();
    let mut input = input();
    input.operation = RequestOperation::Embedding;
    input.target.as_mut().unwrap().model.model_kind = ModelKind::Embedding;
    input.target.as_mut().unwrap().channel_api = Some(
        SelectedChannelApiSnapshot::try_new(
            identity,
            ChannelApiSelectionReason::OnlyLegalApi,
            Some(&credential()),
            None,
        )
        .unwrap(),
    );
    input.upstream.as_mut().unwrap().request_url =
        normalize_url("https://example.com/v1/embeddings");
    let record = RequestRecord::try_new(input.clone()).unwrap();
    assert!(
        record
            .target()
            .unwrap()
            .channel_api
            .as_ref()
            .unwrap()
            .request_patch()
            .is_none()
    );
    input.resolved_patch_suffix = Some("precise".into());
    assert_eq!(
        RequestRecord::try_new(input).unwrap_err().field,
        "request.resolved_patch_suffix"
    );
}

#[test]
fn vertex_service_account_identity_is_frozen_without_oauth_material() {
    let identity = FrozenChannelApiIdentity::try_from(FrozenChannelApiIdentityInput {
        provider_id: 1,
        provider_version_id: 11,
        model_id: 2,
        model_version_id: 22,
        api: ChannelApiIdentity {
            channel_type: ChannelType::VertexAi,
            api_id: ChannelApiId::GenerateContent,
        },
        request_contract: ApiRequestContractId::GeminiGenerateContent,
        rules_version: CHANNEL_RULES_VERSION,
    })
    .unwrap();
    let mut credential = credential();
    credential.credential_form = ChannelCredentialForm::VertexServiceAccount;
    let evaluation = evaluate_request_patch_variants_for_channel(
        &[],
        1,
        ChannelType::VertexAi,
        ApiRequestContractId::GeminiGenerateContent,
        Some(2),
        None,
    );
    let patch = FrozenRequestPatchSnapshot::capture(identity, &evaluation).unwrap();
    let mut input = input();
    input.target.as_mut().unwrap().channel_api = Some(
        SelectedChannelApiSnapshot::try_new(
            identity,
            ChannelApiSelectionReason::OnlyLegalApi,
            Some(&credential),
            Some(patch),
        )
        .unwrap(),
    );
    input.upstream.as_mut().unwrap().request_url = normalize_url(
        "https://aiplatform.googleapis.com/v1/projects/example/locations/global/publishers/google/models/remote-model:generateContent",
    );
    let record = RequestRecord::try_new(input).unwrap();
    let api = record.target().unwrap().channel_api.as_ref().unwrap();
    assert_eq!(
        api.provider_credential().unwrap().credential_form(),
        ChannelCredentialForm::VertexServiceAccount
    );
    assert_eq!(
        api.identity().request_contract().wire_protocol(),
        crate::enums::UpstreamProtocol::Gemini
    );
    let json = serde_json::to_string(&record).unwrap();
    assert!(!json.contains("private_key"));
    assert!(!json.contains("access_token"));
    assert!(!json.contains("token_uri"));
}
