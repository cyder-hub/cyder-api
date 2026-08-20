use axum::{
    body::{Body, Bytes},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use chrono::Utc;

use super::{
    ExecutionStage, ProtocolErrorResponseAdapter, ProxyError, ProxyErrorCode, ResponseVisibility,
    request_context::RequestId,
};
use crate::{
    schema::enum_def::{ActualResponseMode, DownstreamProtocol},
    service::{
        artifact::{
            ArtifactCaptureHandle, ArtifactCaptureRequestV2, ArtifactContentEncodingV2,
            ArtifactContentTypeV2, ArtifactFailureCodeV2, ArtifactKindV2, ArtifactStore,
            FailedArtifactManifestInputV2,
        },
        request_evidence::{RequestEvidenceHandle, RequestRecordId},
        upstream_response::normalize_content_type,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DownstreamArtifactApplicability {
    Applicable,
    NotApplicable,
}

pub(crate) struct MaterializedHttpResponse {
    status: StatusCode,
    headers: HeaderMap,
    body: Bytes,
}

impl MaterializedHttpResponse {
    pub(crate) fn new(status: StatusCode, headers: HeaderMap, body: Bytes) -> Self {
        Self {
            status,
            headers,
            body,
        }
    }

    pub(crate) const fn status(&self) -> StatusCode {
        self.status
    }

    pub(crate) fn into_response(self) -> Response<Body> {
        let mut response = Response::new(Body::from(self.body));
        *response.status_mut() = self.status;
        *response.headers_mut() = self.headers;
        response
    }
}

pub(crate) struct FinalResponseMaterialization {
    pub(crate) response: Option<Response<Body>>,
    pub(crate) terminal_error: Option<ProxyError>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ResponseBuildFailure;

pub(crate) fn materialize_ready_response(
    artifact_store: &dyn ArtifactStore,
    evidence: &RequestEvidenceHandle,
    request_id: &RequestId,
    downstream_protocol: DownstreamProtocol,
    response_visibility: ResponseVisibility,
    artifact_applicability: DownstreamArtifactApplicability,
    response: MaterializedHttpResponse,
) -> FinalResponseMaterialization {
    let adapter = ProtocolErrorResponseAdapter::new(downstream_protocol, request_id.clone());
    commit_primary_or_fallback(
        artifact_store,
        evidence,
        request_id,
        artifact_applicability,
        Ok(response),
        None,
        downstream_build_error(response_visibility, "final downstream response"),
        |fallback_error| {
            adapter
                .try_proxy_error_response(fallback_error)
                .map_err(|_| ResponseBuildFailure)
        },
    )
}

pub(crate) fn materialize_error_response(
    artifact_store: &dyn ArtifactStore,
    evidence: &RequestEvidenceHandle,
    request_id: &RequestId,
    downstream_protocol: DownstreamProtocol,
    artifact_applicability: DownstreamArtifactApplicability,
    error: &ProxyError,
) -> FinalResponseMaterialization {
    let adapter = ProtocolErrorResponseAdapter::new(downstream_protocol, request_id.clone());
    let primary = adapter
        .try_proxy_error_response(error)
        .map_err(|_| ResponseBuildFailure);
    commit_primary_or_fallback(
        artifact_store,
        evidence,
        request_id,
        artifact_applicability,
        primary,
        Some(error.clone()),
        downstream_build_error(error.response_visibility(), "protocol error response"),
        |fallback_error| {
            adapter
                .try_proxy_error_response(fallback_error)
                .map_err(|_| ResponseBuildFailure)
        },
    )
}

fn commit_primary_or_fallback<F>(
    artifact_store: &dyn ArtifactStore,
    evidence: &RequestEvidenceHandle,
    request_id: &RequestId,
    artifact_applicability: DownstreamArtifactApplicability,
    primary: Result<MaterializedHttpResponse, ResponseBuildFailure>,
    primary_terminal_error: Option<ProxyError>,
    fallback_error: ProxyError,
    fallback: F,
) -> FinalResponseMaterialization
where
    F: FnOnce(&ProxyError) -> Result<MaterializedHttpResponse, ResponseBuildFailure>,
{
    match primary {
        Ok(response) => {
            record_formed_response(
                artifact_store,
                evidence,
                request_id,
                artifact_applicability,
                &response,
            );
            FinalResponseMaterialization {
                response: Some(response.into_response()),
                terminal_error: primary_terminal_error,
            }
        }
        Err(_) => match fallback(&fallback_error) {
            Ok(response) => {
                record_formed_response(
                    artifact_store,
                    evidence,
                    request_id,
                    artifact_applicability,
                    &response,
                );
                FinalResponseMaterialization {
                    response: Some(response.into_response()),
                    terminal_error: Some(fallback_error),
                }
            }
            Err(_) => {
                record_not_formed_response(evidence, request_id, artifact_applicability);
                FinalResponseMaterialization {
                    response: None,
                    terminal_error: Some(fallback_error),
                }
            }
        },
    }
}

fn record_formed_response(
    artifact_store: &dyn ArtifactStore,
    evidence: &RequestEvidenceHandle,
    request_id: &RequestId,
    artifact_applicability: DownstreamArtifactApplicability,
    response: &MaterializedHttpResponse,
) {
    if artifact_applicability == DownstreamArtifactApplicability::Applicable {
        record_downstream_capture(
            evidence,
            complete_downstream_capture(artifact_store, request_id, response),
        );
    }
    if !evidence.record_actual_response(
        ActualResponseMode::NonStreaming,
        Some(response.status().as_u16()),
    ) {
        crate::error_event!(
            "persistence.actual_response_not_recorded",
            actual_response_mode = ActualResponseMode::NonStreaming.as_str(),
            reason = "duplicate_conflict_or_terminal",
        );
    }
}

fn record_not_formed_response(
    evidence: &RequestEvidenceHandle,
    request_id: &RequestId,
    artifact_applicability: DownstreamArtifactApplicability,
) {
    if artifact_applicability == DownstreamArtifactApplicability::Applicable {
        record_downstream_capture(evidence, failed_build_capture(request_id));
    }
    if !evidence.record_actual_response(ActualResponseMode::NotFormed, None) {
        crate::error_event!(
            "persistence.actual_response_not_recorded",
            actual_response_mode = ActualResponseMode::NotFormed.as_str(),
            reason = "duplicate_conflict_or_terminal",
        );
    }
}

pub(crate) fn record_streaming_response(
    evidence: &RequestEvidenceHandle,
    downstream_http_status: StatusCode,
) -> bool {
    evidence.record_actual_response(
        ActualResponseMode::Streaming,
        Some(downstream_http_status.as_u16()),
    )
}

fn complete_downstream_capture(
    artifact_store: &dyn ArtifactStore,
    request_id: &RequestId,
    response: &MaterializedHttpResponse,
) -> ArtifactCaptureHandle {
    let content_type = downstream_content_type(&response.headers);
    let original_size_bytes = i64::try_from(response.body.len())
        .expect("bounded downstream response Body size must fit i64");
    let request = ArtifactCaptureRequestV2::try_new(
        request_id.as_str(),
        ArtifactKindV2::DownstreamResponse,
        content_type,
        ArtifactContentEncodingV2::Identity,
        response.body.clone(),
        Utc::now().timestamp_millis().max(0),
    );
    match request {
        Ok(request) => artifact_store.capture(request),
        Err(error) => {
            crate::error_event!(
                "artifact.downstream_response_capture_contract_invalid",
                error = error.to_string(),
            );
            ArtifactCaptureHandle::try_ready_failed(FailedArtifactManifestInputV2 {
                request_id: RequestRecordId::parse(request_id.as_str())
                    .expect("authenticated proxy request id must remain valid"),
                artifact_kind: ArtifactKindV2::DownstreamResponse,
                failure_code: ArtifactFailureCodeV2::WriterUnavailable,
                content_type,
                content_encoding: ArtifactContentEncodingV2::Identity,
                original_size_bytes: Some(original_size_bytes),
                captured_at: Utc::now().timestamp_millis().max(0),
            })
            .expect("typed downstream response failure must form an Artifact manifest")
        }
    }
}

fn failed_build_capture(request_id: &RequestId) -> ArtifactCaptureHandle {
    ArtifactCaptureHandle::try_ready_failed(FailedArtifactManifestInputV2 {
        request_id: RequestRecordId::parse(request_id.as_str())
            .expect("authenticated proxy request id must remain valid"),
        artifact_kind: ArtifactKindV2::DownstreamResponse,
        failure_code: ArtifactFailureCodeV2::BodyBuildFailed,
        content_type: ArtifactContentTypeV2::Unknown,
        content_encoding: ArtifactContentEncodingV2::Identity,
        original_size_bytes: None,
        captured_at: Utc::now().timestamp_millis().max(0),
    })
    .expect("typed downstream response build failure must form an Artifact manifest")
}

fn record_downstream_capture(evidence: &RequestEvidenceHandle, capture: ArtifactCaptureHandle) {
    if !evidence.record_artifact_capture(ArtifactKindV2::DownstreamResponse, capture) {
        crate::error_event!(
            "artifact.downstream_response_capture_not_recorded",
            artifact_kind = ArtifactKindV2::DownstreamResponse.as_str(),
            reason = "duplicate_or_terminal",
        );
    }
}

fn downstream_content_type(headers: &HeaderMap) -> ArtifactContentTypeV2 {
    ArtifactContentTypeV2::classify(
        normalize_content_type(headers)
            .as_ref()
            .map(|content_type| content_type.value.as_str()),
    )
}

fn downstream_build_error(
    response_visibility: ResponseVisibility,
    response_kind: &'static str,
) -> ProxyError {
    ProxyError::gateway(
        ProxyErrorCode::DownstreamSendError,
        ExecutionStage::DownstreamSend,
        response_visibility,
        None,
        format!("Failed to build {response_kind}."),
    )
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{Arc, Mutex},
        time::Instant,
    };

    use axum::{body::to_bytes, http::header::CONTENT_TYPE};

    use super::*;
    use crate::{
        database::{TestDatabase, request_record::RequestRecordRepository},
        proxy::runtime::log_writer::finish_request_evidence_error_async,
        schema::enum_def::{
            RequestOperation, RequestRecordStatus, RequestStreamMode, ResponseVisibility,
        },
        service::{
            artifact::{
                ArtifactCaptureOutcomeV2, ArtifactInitialManifestV2, ArtifactObjectKeyV1,
                ArtifactPlaintextReservation, CompleteArtifactManifestInputV2,
            },
            request_evidence::{
                ApiKeySnapshot, EvidenceWriter, RequestEvidenceFinish, RequestEvidenceStart,
                normalize_url,
            },
        },
    };

    struct RecordingArtifactStore {
        fail_capture: bool,
        bodies: Mutex<Vec<Bytes>>,
    }

    impl RecordingArtifactStore {
        fn complete() -> Self {
            Self {
                fail_capture: false,
                bodies: Mutex::new(Vec::new()),
            }
        }

        fn failing() -> Self {
            Self {
                fail_capture: true,
                bodies: Mutex::new(Vec::new()),
            }
        }
    }

    impl ArtifactStore for RecordingArtifactStore {
        fn try_reserve_plaintext(
            &self,
            _plaintext_bytes: usize,
        ) -> Result<ArtifactPlaintextReservation, ArtifactFailureCodeV2> {
            Err(ArtifactFailureCodeV2::ByteCapacityExhausted)
        }

        fn capture(&self, request: ArtifactCaptureRequestV2) -> ArtifactCaptureHandle {
            let parts = request.into_parts();
            self.bodies.lock().unwrap().push(parts.body.clone());
            let manifest = if self.fail_capture {
                ArtifactInitialManifestV2::try_failed(FailedArtifactManifestInputV2 {
                    request_id: parts.request_id,
                    artifact_kind: parts.artifact_kind,
                    failure_code: ArtifactFailureCodeV2::WriterUnavailable,
                    content_type: parts.content_type,
                    content_encoding: parts.content_encoding,
                    original_size_bytes: Some(parts.original_size_bytes),
                    captured_at: parts.captured_at,
                })
                .unwrap()
            } else {
                let object_key =
                    ArtifactObjectKeyV1::for_request(&parts.request_id, parts.artifact_kind);
                ArtifactInitialManifestV2::try_complete(CompleteArtifactManifestInputV2 {
                    request_id: parts.request_id,
                    artifact_kind: parts.artifact_kind,
                    content_type: parts.content_type,
                    content_encoding: parts.content_encoding,
                    original_size_bytes: parts.original_size_bytes,
                    stored_size_bytes: parts.original_size_bytes.max(1),
                    content_sha256: "a".repeat(64),
                    object_sha256: "b".repeat(64),
                    object_key,
                    captured_at: parts.captured_at,
                })
                .unwrap()
            };
            ArtifactCaptureHandle::ready(manifest)
        }

        fn capture_with_plaintext_reservation(
            &self,
            _request: ArtifactCaptureRequestV2,
            _reservation: ArtifactPlaintextReservation,
        ) -> ArtifactCaptureHandle {
            panic!("downstream materialization must submit an already formed Body normally")
        }
    }

    async fn evidence_fixture(
        name: &str,
    ) -> (
        TestDatabase,
        Arc<EvidenceWriter>,
        RequestEvidenceHandle,
        RequestId,
    ) {
        let database = TestDatabase::new_sqlite_default(name).await;
        let writer = Arc::new(EvidenceWriter::new(database.runtime()));
        let request_id = RequestId::new();
        let evidence = RequestEvidenceHandle::try_new(
            Arc::clone(&writer),
            RequestEvidenceStart {
                request_id: request_id.as_str().to_string(),
                client_request_id: None,
                api_key: ApiKeySnapshot {
                    id: 1,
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
                received_instant: Instant::now(),
            },
        )
        .unwrap();
        (database, writer, evidence, request_id)
    }

    #[tokio::test]
    async fn formed_body_is_shared_with_capture_and_artifact_failure_does_not_change_wire() {
        let (database, writer, evidence, request_id) =
            evidence_fixture("response-materializer-formed.sqlite").await;
        let store = RecordingArtifactStore::failing();
        let body = Bytes::from_static(b"{\"ok\":true}");
        let retained = body.clone();
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, "application/json".parse().unwrap());

        let outcome = materialize_ready_response(
            &store,
            &evidence,
            &request_id,
            DownstreamProtocol::Openai,
            ResponseVisibility::NotVisible,
            DownstreamArtifactApplicability::Applicable,
            MaterializedHttpResponse::new(StatusCode::OK, headers, body),
        );
        assert!(outcome.terminal_error.is_none());
        let captured = store.bodies.lock().unwrap()[0].clone();
        assert_eq!(captured.as_ptr(), retained.as_ptr());
        let manifest = evidence
            .take_artifact_capture_for_test(ArtifactKindV2::DownstreamResponse)
            .unwrap()
            .resolve()
            .await
            .unwrap();
        assert_eq!(manifest.capture_outcome(), ArtifactCaptureOutcomeV2::Failed);
        assert_eq!(
            manifest.failure_code(),
            Some(ArtifactFailureCodeV2::WriterUnavailable)
        );
        assert_eq!(manifest.original_size_bytes(), Some(11));
        let response = outcome.response.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            to_bytes(response.into_body(), usize::MAX).await.unwrap(),
            retained
        );

        assert_eq!(
            evidence
                .finish_success_async(ResponseVisibility::HeadersCommitted)
                .await,
            RequestEvidenceFinish::Submitted
        );
        writer.flush().await.unwrap();
        let row = RequestRecordRepository::get_by_request_id(&database, request_id.as_str())
            .await
            .unwrap();
        assert_eq!(row.actual_response_mode, ActualResponseMode::NonStreaming);
        assert_eq!(row.downstream_http_status, Some(200));
        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn primary_build_failure_records_only_the_formed_fallback() {
        let (database, writer, evidence, request_id) =
            evidence_fixture("response-materializer-fallback.sqlite").await;
        let store = RecordingArtifactStore::complete();
        let fallback_error =
            downstream_build_error(ResponseVisibility::NotVisible, "injected primary response");
        let outcome = commit_primary_or_fallback(
            &store,
            &evidence,
            &request_id,
            DownstreamArtifactApplicability::Applicable,
            Err(ResponseBuildFailure),
            None,
            fallback_error.clone(),
            |_| {
                Ok(MaterializedHttpResponse::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    HeaderMap::new(),
                    Bytes::from_static(b"fallback"),
                ))
            },
        );
        assert_eq!(
            outcome.terminal_error.as_ref().unwrap().code(),
            ProxyErrorCode::DownstreamSendError
        );
        let response = outcome.response.unwrap();
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(
            to_bytes(response.into_body(), usize::MAX).await.unwrap(),
            "fallback"
        );
        assert_eq!(
            store.bodies.lock().unwrap().as_slice(),
            [Bytes::from_static(b"fallback")]
        );
        let manifest = evidence
            .take_artifact_capture_for_test(ArtifactKindV2::DownstreamResponse)
            .unwrap()
            .resolve()
            .await
            .unwrap();
        assert_eq!(
            manifest.capture_outcome(),
            ArtifactCaptureOutcomeV2::Complete
        );
        assert_eq!(manifest.original_size_bytes(), Some(8));

        assert_eq!(
            finish_request_evidence_error_async(&evidence, &fallback_error).await,
            RequestEvidenceFinish::Submitted
        );
        writer.flush().await.unwrap();
        let row = RequestRecordRepository::get_by_request_id(&database, request_id.as_str())
            .await
            .unwrap();
        assert_eq!(row.status, RequestRecordStatus::Error);
        assert_eq!(row.actual_response_mode, ActualResponseMode::NonStreaming);
        assert_eq!(row.downstream_http_status, Some(500));
        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn double_build_failure_records_typed_not_formed_without_submitting_a_body() {
        let (database, writer, evidence, request_id) =
            evidence_fixture("response-materializer-double-failure.sqlite").await;
        let store = RecordingArtifactStore::complete();
        let fallback_error =
            downstream_build_error(ResponseVisibility::NotVisible, "injected primary response");
        let outcome = commit_primary_or_fallback(
            &store,
            &evidence,
            &request_id,
            DownstreamArtifactApplicability::Applicable,
            Err(ResponseBuildFailure),
            None,
            fallback_error.clone(),
            |_| Err(ResponseBuildFailure),
        );
        assert!(outcome.response.is_none());
        assert_eq!(
            outcome.terminal_error.as_ref().unwrap().code(),
            ProxyErrorCode::DownstreamSendError
        );
        assert!(store.bodies.lock().unwrap().is_empty());
        let manifest = evidence
            .take_artifact_capture_for_test(ArtifactKindV2::DownstreamResponse)
            .unwrap()
            .resolve()
            .await
            .unwrap();
        assert_eq!(manifest.capture_outcome(), ArtifactCaptureOutcomeV2::Failed);
        assert_eq!(
            manifest.failure_code(),
            Some(ArtifactFailureCodeV2::BodyBuildFailed)
        );
        assert_eq!(manifest.original_size_bytes(), None);

        assert_eq!(
            finish_request_evidence_error_async(&evidence, &fallback_error).await,
            RequestEvidenceFinish::Submitted
        );
        writer.flush().await.unwrap();
        let row = RequestRecordRepository::get_by_request_id(&database, request_id.as_str())
            .await
            .unwrap();
        assert_eq!(row.status, RequestRecordStatus::Error);
        assert_eq!(row.actual_response_mode, ActualResponseMode::NotFormed);
        assert_eq!(row.downstream_http_status, None);
        writer.close_and_drain().await;
    }
}
