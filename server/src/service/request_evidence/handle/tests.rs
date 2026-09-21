use std::{sync::Arc, time::Instant};

use cyder_database::TestDatabase;
use cyder_domain::{
    enums::{
        DownstreamProtocol, ExecutionStage, ProxyErrorCode, RequestOperation, RequestStreamMode,
        ResponseVisibility,
    },
    request_evidence::{ApiKeySnapshot, ErrorFacts},
};

use super::*;

fn start(request_id: &str) -> RequestEvidenceStart {
    RequestEvidenceStart {
        request_id: request_id.to_owned(),
        observation: crate::logging::RequestObservationContext::for_test(request_id),
        client_request_id: Some("client-1".into()),
        api_key: ApiKeySnapshot {
            id: 50,
            version_id: 51,
            credential_id: 52,
            name: "key".into(),
            key_prefix: "cyder".into(),
            key_last4: "last".into(),
        },
        client_ip: Some("127.0.0.1".into()),
        operation: RequestOperation::Conversation,
        downstream_protocol: DownstreamProtocol::Openai,
        stream_mode: RequestStreamMode::NonStreaming,
        downstream_method: "POST".into(),
        downstream_request_url: None,
        received_at: 1,
        received_instant: Instant::now(),
    }
}

#[tokio::test]
async fn terminal_latch_remains_the_only_finalization_owner() {
    let database = TestDatabase::new_sqlite_default("v17-terminal-latch.sqlite").await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let handle = RequestEvidenceHandle::try_new(
        Arc::clone(&writer),
        start("13000000-0000-4000-8000-000000000001"),
    )
    .unwrap();
    let error = ErrorFacts::try_new(
        ProxyErrorCode::InvalidRequestError,
        400,
        None,
        None,
        "invalid request",
    )
    .unwrap();
    assert_eq!(
        handle
            .finish_error_async(
                ExecutionStage::Parse,
                ResponseVisibility::NotVisible,
                error.clone(),
            )
            .await,
        RequestEvidenceFinish::Submitted
    );
    assert_eq!(
        handle
            .finish_error_async(ExecutionStage::Parse, ResponseVisibility::NotVisible, error,)
            .await,
        RequestEvidenceFinish::AlreadyTerminal
    );
    let flush = writer.flush().await.unwrap();
    assert_eq!(flush.target_sequence.get(), 1);
    assert_eq!(flush.inserted + flush.gaps, 1);
    assert!(writer.close_and_drain().await.completed);
}

#[tokio::test]
async fn invalid_request_identity_is_rejected_before_a_terminal_owner_is_created() {
    let database = TestDatabase::new_sqlite_default("v17-invalid-id.sqlite").await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let result = RequestEvidenceHandle::try_new(writer, start("not-a-request-id"));
    assert!(result.is_err());
}

#[test]
fn channel_cumulative_usage_snapshots_replace_increasing_values() {
    for profile in [
        WireUsageProfile::CliproxyapiChatConversation,
        WireUsageProfile::CliproxyapiResponsesConversation,
        WireUsageProfile::CliproxyapiMessagesConversation,
        WireUsageProfile::CliproxyapiGeminiConversation,
        WireUsageProfile::OpenrouterChatConversation,
        WireUsageProfile::OpenrouterResponsesConversation,
        WireUsageProfile::OpenrouterMessagesConversation,
        WireUsageProfile::OpencodeZenChatConversation,
        WireUsageProfile::OpencodeZenResponsesConversation,
        WireUsageProfile::OpencodeZenMessagesConversation,
        WireUsageProfile::OpencodeZenGeminiConversation,
    ] {
        let mut current = WireUsageObservation::dispatched(profile);
        current
            .observe_meter(
                WireMeter::TokenOutput,
                2,
                WireEvidenceSource::ProviderReported,
            )
            .unwrap();
        let mut observed = WireUsageObservation::dispatched(profile);
        observed
            .observe_meter(
                WireMeter::TokenOutput,
                5,
                WireEvidenceSource::ProviderReported,
            )
            .unwrap();

        merge_usage_observation(&mut current, &observed).unwrap();

        assert_eq!(
            current.meters().get(WireMeter::TokenOutput),
            WireValue::known(5, WireEvidenceSource::ProviderReported).unwrap(),
            "{profile:?}"
        );
        assert!(current.issues().is_empty(), "{profile:?}");
    }
}
