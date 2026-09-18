use cyder_domain::request_evidence::{
    ApiKeySnapshot, ArtifactFailureCodeV4, DiagnosticDetailV5, TransformOutcomeKind,
    TransformReasonCode, TransformSegmentV3, normalize_url,
};
use std::{cell::Cell, sync::Arc, time::Duration};

use axum::body::Bytes;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header::CONTENT_ENCODING};

use super::{
    aggregate_stream_transform_failure, commit_streaming_response_headers,
    downstream_response_build_error, encode_guarded_transform_terminal,
    start_streaming_response_captures, upstream_stream_error, validate_sse_content_encoding,
    validate_stream_chunk,
};
use crate::config::RequestArtifactConfig;
use crate::proxy::request_context::RequestId;
use crate::proxy::{ExecutionStage, ProxyErrorCode, ResponseVisibility, ResponseVisibilityTracker};
use crate::service::{
    artifact::{
        ArtifactCaptureHandle, ArtifactCaptureRequestV4, ArtifactPlaintextReservation,
        ArtifactStore, ArtifactWriter, local::test_object_store,
    },
    request_evidence::{
        EvidenceWriter, RequestEvidenceFinish, RequestEvidenceHandle, RequestEvidenceStart,
        project_transform_segment,
    },
};
use cyder_database::{TestDatabase, request_record::RequestRecordRepository};
use cyder_domain::enums::{
    ActualResponseMode, DownstreamProtocol, RequestOperation, RequestStreamMode, UpstreamProtocol,
};
use cyder_transform::SseEvent;
use cyder_transform::{FatalStreamEncodeError, StreamTransformer};
use tokio::time::Instant;

fn transform_context() -> cyder_transform::TransformContext {
    cyder_transform::TransformContext::new(Arc::new(cyder_domain::id::IdGenerator::new(0)))
}

struct DefaultStreamArtifactStore;

impl ArtifactStore for DefaultStreamArtifactStore {
    fn try_reserve_plaintext(
        &self,
        _plaintext_bytes: usize,
    ) -> Result<ArtifactPlaintextReservation, ArtifactFailureCodeV4> {
        Err(ArtifactFailureCodeV4::WriterUnavailable)
    }

    fn capture(&self, _request: ArtifactCaptureRequestV4) -> ArtifactCaptureHandle {
        unreachable!("stream commit test does not use finite capture")
    }

    fn capture_with_plaintext_reservation(
        &self,
        _request: ArtifactCaptureRequestV4,
        _reservation: ArtifactPlaintextReservation,
    ) -> ArtifactCaptureHandle {
        unreachable!("stream commit test does not use finite capture")
    }
}

#[tokio::test]
async fn streaming_facts_are_committed_before_the_worker_is_released() {
    let database = TestDatabase::new_sqlite_default("stream-response-commit-order.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let request_id = RequestId::new();
    let evidence = RequestEvidenceHandle::try_new(
        Arc::clone(&writer),
        RequestEvidenceStart {
            request_id: request_id.as_str().to_string(),
            observation: crate::logging::RequestObservationContext::for_test(request_id.as_str()),
            client_request_id: None,
            api_key: ApiKeySnapshot {
                id: 101,
                version_id: 102,
                credential_id: 103,
                name: "test key".to_string(),
                key_prefix: "cyde".to_string(),
                key_last4: "last".to_string(),
            },
            client_ip: Some("127.0.0.1".to_string()),
            operation: RequestOperation::ModelsList,
            downstream_protocol: DownstreamProtocol::Openai,
            stream_mode: RequestStreamMode::NonStreaming,
            downstream_method: "GET".to_string(),
            downstream_request_url: normalize_url("/ai/openai/v1/models"),
            received_at: 1_700_000_000_000,
            received_instant: std::time::Instant::now(),
        },
    )
    .expect("stream evidence should construct");
    let visibility = ResponseVisibilityTracker::new();
    let conflicting_release_write = Cell::new(None);
    let pending =
        start_streaming_response_captures(&DefaultStreamArtifactStore, &request_id, 1).await;

    assert!(commit_streaming_response_headers(
        &evidence,
        StatusCode::OK,
        &visibility,
        pending,
        |sessions| {
            assert!(evidence.has_artifact_capture_for_test(
                cyder_domain::request_evidence::ArtifactKindV4::UpstreamResponse
            ));
            assert!(evidence.has_artifact_capture_for_test(
                cyder_domain::request_evidence::ArtifactKindV4::DownstreamResponse
            ));
            conflicting_release_write.set(Some(
                evidence.record_actual_response(ActualResponseMode::NotFormed, None),
            ));
            sessions.abort();
        },
    ));

    assert_eq!(conflicting_release_write.get(), Some(false));
    assert!(evidence.record_actual_response(ActualResponseMode::Streaming, Some(200)));
    assert_eq!(visibility.current(), ResponseVisibility::HeadersCommitted);
    assert_eq!(
        evidence
            .finish_success_async(ResponseVisibility::HeadersCommitted)
            .await,
        RequestEvidenceFinish::Submitted
    );
    writer.flush().await.unwrap();
    let record = RequestRecordRepository::get_by_request_id(&database, request_id.as_str())
        .await
        .expect("atomic streaming response facts should persist");
    assert_eq!(record.actual_response_mode, ActualResponseMode::Streaming);
    assert_eq!(record.downstream_http_status, Some(200));
    let artifacts =
        RequestRecordRepository::get_artifacts_by_request_id(&database, request_id.as_str())
            .await
            .unwrap();
    assert_eq!(artifacts.len(), 2);
    for (artifact, kind) in artifacts.into_iter().zip([
        cyder_domain::request_evidence::ArtifactKindV4::UpstreamResponse,
        cyder_domain::request_evidence::ArtifactKindV4::DownstreamResponse,
    ]) {
        assert_eq!(artifact.initial_manifest.artifact_kind(), kind);
        assert_eq!(
            artifact.initial_manifest.failure_code(),
            Some(ArtifactFailureCodeV4::WriterUnavailable)
        );
    }
    writer.close_and_drain().await;
}

#[tokio::test]
async fn builder_and_atomic_commit_failures_abort_unregistered_stream_sessions() {
    let temp = tempfile::tempdir().unwrap();
    let root = test_object_store(&temp, temp.path().join("artifacts"));
    let artifact_writer = Arc::new(
        ArtifactWriter::start(
            root,
            RequestArtifactConfig {
                backend: crate::config::RequestArtifactBackendConfig::Local(
                    crate::config::RequestArtifactLocalBackendConfig {
                        min_free_bytes: 1,
                        min_free_percent: 1,
                        ..Default::default()
                    },
                ),
                queue_capacity: 8,
                worker_concurrency: 1,
                completion_timeout_seconds: 30,
                shutdown_drain_timeout_seconds: 30,
                ..RequestArtifactConfig::default()
            },
        )
        .await,
    );

    let builder_failure_id = RequestId::new();
    start_streaming_response_captures(artifact_writer.as_ref(), &builder_failure_id, 1)
        .await
        .abort();

    let database =
        TestDatabase::new_sqlite_default("stream-response-commit-reject-cleanup.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let evidence_writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let commit_failure_id = RequestId::new();
    let evidence = RequestEvidenceHandle::try_new(
        Arc::clone(&evidence_writer),
        RequestEvidenceStart {
            request_id: commit_failure_id.as_str().to_string(),
            observation: crate::logging::RequestObservationContext::for_test(
                commit_failure_id.as_str(),
            ),
            client_request_id: None,
            api_key: ApiKeySnapshot {
                id: 101,
                version_id: 102,
                credential_id: 103,
                name: "test key".to_string(),
                key_prefix: "cyde".to_string(),
                key_last4: "last".to_string(),
            },
            client_ip: Some("127.0.0.1".to_string()),
            operation: RequestOperation::Generation,
            downstream_protocol: DownstreamProtocol::Openai,
            stream_mode: RequestStreamMode::Streaming,
            downstream_method: "POST".to_string(),
            downstream_request_url: normalize_url("/ai/openai/v1/chat/completions"),
            received_at: 1_700_000_000_000,
            received_instant: std::time::Instant::now(),
        },
    )
    .unwrap();
    assert!(evidence.record_actual_response(ActualResponseMode::NotFormed, None));
    let visibility = ResponseVisibilityTracker::new();
    let released = Cell::new(false);
    let pending =
        start_streaming_response_captures(artifact_writer.as_ref(), &commit_failure_id, 2).await;
    assert!(!commit_streaming_response_headers(
        &evidence,
        StatusCode::OK,
        &visibility,
        pending,
        |sessions| {
            released.set(true);
            sessions.abort();
        },
    ));
    assert!(!released.get());
    assert_eq!(visibility.current(), ResponseVisibility::NotVisible);
    assert!(!evidence.has_artifact_capture_for_test(
        cyder_domain::request_evidence::ArtifactKindV4::UpstreamResponse
    ));
    assert!(!evidence.has_artifact_capture_for_test(
        cyder_domain::request_evidence::ArtifactKindV4::DownstreamResponse
    ));

    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let snapshot = artifact_writer.runtime_snapshot();
            if snapshot.active_stream_sessions == 0
                && snapshot.queue_depth == 0
                && snapshot.stream_disk_reserved_bytes == 0
            {
                assert_eq!(snapshot.stream_failed_total, 4);
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("aborted unregistered stream sessions must release all resources");

    artifact_writer.close_and_drain().await;
    evidence_writer.close_and_drain().await;
}

#[test]
fn terminal_encoder_failure_remains_an_explicit_body_error_fallback_signal() {
    let error = crate::proxy::ProxyError::gateway(
        ProxyErrorCode::ProtocolTransformError,
        ExecutionStage::Transform,
        ResponseVisibility::HeadersCommitted,
        None,
        "private transform detail",
    );
    let result = encode_guarded_transform_terminal(
        DownstreamProtocol::Responses,
        "invalid\nrequest-id",
        &error,
    );
    assert_eq!(
        result.unwrap_err(),
        FatalStreamEncodeError::InvalidRequestIdentity
    );
}

#[test]
fn upstream_stream_facts_capture_visibility_before_and_after_first_body_chunk() {
    let tracker = ResponseVisibilityTracker::new();
    tracker.advance_to(ResponseVisibility::HeadersCommitted);

    let before_first_chunk = upstream_stream_error(
        ProxyErrorCode::UpstreamTimeoutError,
        &tracker,
        "first chunk timeout",
    );
    assert_eq!(before_first_chunk.stage(), ExecutionStage::UpstreamResponse);
    assert_eq!(
        before_first_chunk.status_code(),
        StatusCode::GATEWAY_TIMEOUT
    );
    assert_eq!(
        before_first_chunk.response_visibility(),
        ResponseVisibility::HeadersCommitted
    );

    tracker.advance_to(ResponseVisibility::BodyStarted);
    let after_first_chunk = upstream_stream_error(
        ProxyErrorCode::UpstreamResponseError,
        &tracker,
        "stream interrupted",
    );
    assert_eq!(after_first_chunk.stage(), ExecutionStage::UpstreamResponse);
    assert_eq!(after_first_chunk.status_code(), StatusCode::BAD_GATEWAY);
    assert_eq!(
        after_first_chunk.response_visibility(),
        ResponseVisibility::BodyStarted
    );
}

#[test]
fn response_builder_failure_remains_not_visible() {
    let tracker = ResponseVisibilityTracker::new();
    let error = downstream_response_build_error(&tracker, "response builder failed");

    assert_eq!(error.code(), ProxyErrorCode::DownstreamSendError);
    assert_eq!(error.stage(), ExecutionStage::DownstreamSend);
    assert_eq!(error.response_visibility(), ResponseVisibility::NotVisible);
    assert!(error.upstream_error().is_none());
}

#[test]
fn source_meaningful_fact_sets_transport_ttft_once_before_downstream_encoding() {
    let mut transformer = StreamTransformer::new(
        &transform_context(),
        UpstreamProtocol::Openai,
        DownstreamProtocol::Anthropic,
    );
    let timing = crate::proxy::runtime::transport::timing::TransportTimingState::default();
    let base = Instant::now();
    assert!(timing.mark_upstream_request_sent(1_000, base));

    let role = transformer
        .transform_event_with_observation(SseEvent {
            data:
                "{\"id\":\"1\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\"}}]}"
                    .to_string(),
            ..Default::default()
        })
        .expect("role observation transform must succeed");
    assert!(!role.value.meaningful_output_observed);
    let content = transformer.transform_event_with_observation(SseEvent {
        data: "{\"id\":\"1\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hello\"}}]}".to_string(),
        ..Default::default()
    }).expect("content observation transform must succeed");
    assert!(content.value.meaningful_output_observed);
    assert!(timing.mark_first_token(1_120, base + std::time::Duration::from_millis(120)));
    assert!(!timing.mark_first_token(1_130, base + std::time::Duration::from_millis(130)));
    assert_eq!(timing.snapshot().first_token_at, Some(1_120));
    assert_eq!(timing.time_to_first_token_ms(), Some(120));
}

#[test]
fn terminal_failure_snapshot_adds_missing_control_once_and_never_double_counts_absorbed_control() {
    let empty = StreamTransformer::new(
        &transform_context(),
        UpstreamProtocol::Responses,
        DownstreamProtocol::Openai,
    );
    let validation_failure = empty
        .validate_source_termination()
        .expect_err("empty Responses stream must fail terminal validation");
    let aggregate = aggregate_stream_transform_failure(&empty, &validation_failure);
    assert_eq!(aggregate.summary.total_fact_count, 1);
    assert_eq!(
        aggregate
            .summary
            .outcome_counts
            .get(&TransformOutcomeKind::FatalError),
        Some(&1)
    );
    assert_eq!(
        aggregate.reason_code,
        TransformReasonCode::IllegalUpstreamTerminal
    );
    assert!(
        project_transform_segment(
            TransformSegmentV3::StreamResponse,
            false,
            &aggregate.summary,
            Some(&aggregate),
        )
        .expect("generated terminal failure should project")
        .iter()
        .any(|detail| matches!(detail, DiagnosticDetailV5::TransformIssueGrouped(_)))
    );

    let mut absorbed = StreamTransformer::new(
        &transform_context(),
        UpstreamProtocol::Openai,
        DownstreamProtocol::Anthropic,
    );
    let failure = absorbed
        .transform_event(SseEvent {
            data: "{not-json}".to_string(),
            ..Default::default()
        })
        .expect_err("malformed cross-wire frame must fail");
    let before = absorbed.diagnostics_snapshot();
    let aggregate = aggregate_stream_transform_failure(&absorbed, &failure);
    assert_eq!(aggregate.summary.total_fact_count, before.total_fact_count);
    assert_eq!(
        aggregate
            .summary
            .outcome_counts
            .get(&TransformOutcomeKind::FatalError),
        Some(&1)
    );
}

#[test]
fn late_stream_control_fact_survives_internal_fact_limit_without_recount() {
    let mut transformer = StreamTransformer::new(
        &transform_context(),
        UpstreamProtocol::Openai,
        DownstreamProtocol::Anthropic,
    );
    for _ in 0..40 {
        transformer
            .transform_event(SseEvent::default())
            .expect("empty frames should remain benign");
    }
    let failure = transformer
        .transform_event(SseEvent {
            data: "{late-control-not-json}".to_string(),
            ..Default::default()
        })
        .expect_err("late malformed frame must fail");
    let before = transformer.diagnostics_snapshot();
    assert_eq!(before.total_fact_count, 41);
    assert_eq!(before.facts.len(), 32);

    let aggregate = aggregate_stream_transform_failure(&transformer, &failure);
    assert_eq!(aggregate.summary.total_fact_count, 41);
    assert_eq!(
        aggregate
            .summary
            .outcome_counts
            .get(&TransformOutcomeKind::FatalError),
        Some(&1)
    );
    let details = project_transform_segment(
        TransformSegmentV3::StreamResponse,
        false,
        &aggregate.summary,
        Some(&aggregate),
    )
    .expect("late control fact should remain projectable");
    assert_eq!(details.len(), 2, "frame count must not determine row count");
    assert!(details.iter().any(|detail| matches!(
        detail,
        DiagnosticDetailV5::TransformIssueGrouped(issue)
            if issue.failure_origin == Some(aggregate.origin)
    )));
}

#[test]
fn sse_content_encoding_accepts_only_absent_or_identity_before_commit() {
    let tracker = ResponseVisibilityTracker::new();
    let absent = HeaderMap::new();
    assert!(validate_sse_content_encoding(&absent, &tracker).is_ok());

    let mut identity = HeaderMap::new();
    identity.insert(CONTENT_ENCODING, HeaderValue::from_static("IDENTITY"));
    assert!(validate_sse_content_encoding(&identity, &tracker).is_ok());

    for value in ["gzip", "br", "gzip, identity", ""] {
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_ENCODING, HeaderValue::from_str(value).unwrap());
        let error = validate_sse_content_encoding(&headers, &tracker).unwrap_err();
        assert_eq!(error.code(), ProxyErrorCode::UpstreamResponseError);
        assert_eq!(error.stage(), ExecutionStage::UpstreamResponse);
        assert_eq!(error.response_visibility(), ResponseVisibility::NotVisible);
        assert!(error.upstream_error().is_none());
    }
}

#[test]
fn stream_chunk_limit_is_checked_before_channel_enqueue() {
    let tracker = ResponseVisibilityTracker::new();
    tracker.advance_to(ResponseVisibility::HeadersCommitted);

    let Ok(exact) = validate_stream_chunk(Bytes::from(vec![b'x'; 1_024]), 1_024, &tracker) else {
        panic!("exact chunk limit should pass");
    };
    assert_eq!(exact.len(), 1_024);

    let error = validate_stream_chunk(Bytes::from(vec![b'x'; 1_025]), 1_024, &tracker)
        .expect_err("chunk over the retained-buffer limit should fail before enqueue");
    assert_eq!(
        error.operator_message,
        "SSE response chunk exceeded 1024 bytes (observed at least 1025)"
    );
    assert_eq!(
        error.response_visibility.current(),
        ResponseVisibility::HeadersCommitted
    );
}
