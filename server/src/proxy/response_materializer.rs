use axum::{
    body::{Body, Bytes},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use chrono::Utc;
use cyder_domain::request_evidence::{
    ArtifactContentEncodingV4, ArtifactContentTypeV4, ArtifactFailureCodeV4, ArtifactKindV4,
    FailedArtifactManifestInputV4, RequestRecordId,
};

use super::{
    ExecutionStage, ProtocolErrorResponseAdapter, ProxyError, ProxyErrorCode, ResponseVisibility,
    request_context::RequestId,
};
use {
    crate::service::{
        artifact::{ArtifactCaptureHandle, ArtifactCaptureRequestV4, ArtifactStore},
        request_evidence::RequestEvidenceHandle,
        upstream_response::normalize_content_type,
    },
    cyder_domain::enums::{ActualResponseMode, DownstreamProtocol},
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

pub(crate) async fn materialize_ready_response(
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
    .await
}

pub(crate) async fn materialize_error_response(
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
    .await
}

async fn commit_primary_or_fallback<F>(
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
            )
            .await;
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
                )
                .await;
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

async fn record_formed_response(
    artifact_store: &dyn ArtifactStore,
    evidence: &RequestEvidenceHandle,
    request_id: &RequestId,
    artifact_applicability: DownstreamArtifactApplicability,
    response: &MaterializedHttpResponse,
) {
    if artifact_applicability == DownstreamArtifactApplicability::Applicable {
        record_downstream_capture(
            evidence,
            complete_downstream_capture(artifact_store, request_id, response).await,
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

async fn complete_downstream_capture(
    artifact_store: &dyn ArtifactStore,
    request_id: &RequestId,
    response: &MaterializedHttpResponse,
) -> ArtifactCaptureHandle {
    let content_type = downstream_content_type(&response.headers);
    let original_size_bytes = i64::try_from(response.body.len())
        .expect("bounded downstream response Body size must fit i64");
    let request = ArtifactCaptureRequestV4::try_new(
        request_id.as_str(),
        ArtifactKindV4::DownstreamResponse,
        content_type,
        ArtifactContentEncodingV4::Identity,
        response.body.clone(),
        Utc::now().timestamp_millis().max(0),
    );
    match request {
        Ok(request) => artifact_store.capture_when_available(request).await,
        Err(_error) => {
            crate::error_event!("artifact.downstream_response_capture_contract_invalid",);
            ArtifactCaptureHandle::try_ready_failed(FailedArtifactManifestInputV4 {
                request_id: RequestRecordId::parse(request_id.as_str())
                    .expect("authenticated proxy request id must remain valid"),
                artifact_kind: ArtifactKindV4::DownstreamResponse,
                failure_code: ArtifactFailureCodeV4::WriterUnavailable,
                content_type,
                content_encoding: ArtifactContentEncodingV4::Identity,
                original_size_bytes: Some(original_size_bytes),
                captured_at: Utc::now().timestamp_millis().max(0),
            })
            .expect("typed downstream response failure must form an Artifact manifest")
        }
    }
}

fn failed_build_capture(request_id: &RequestId) -> ArtifactCaptureHandle {
    ArtifactCaptureHandle::try_ready_failed(FailedArtifactManifestInputV4 {
        request_id: RequestRecordId::parse(request_id.as_str())
            .expect("authenticated proxy request id must remain valid"),
        artifact_kind: ArtifactKindV4::DownstreamResponse,
        failure_code: ArtifactFailureCodeV4::BodyBuildFailed,
        content_type: ArtifactContentTypeV4::Unknown,
        content_encoding: ArtifactContentEncodingV4::Identity,
        original_size_bytes: None,
        captured_at: Utc::now().timestamp_millis().max(0),
    })
    .expect("typed downstream response build failure must form an Artifact manifest")
}

fn record_downstream_capture(evidence: &RequestEvidenceHandle, capture: ArtifactCaptureHandle) {
    if !evidence.record_artifact_capture(ArtifactKindV4::DownstreamResponse, capture) {
        crate::error_event!(
            "artifact.downstream_response_capture_not_recorded",
            artifact_kind = ArtifactKindV4::DownstreamResponse.as_str(),
            reason = "duplicate_or_terminal",
        );
    }
}

fn downstream_content_type(headers: &HeaderMap) -> ArtifactContentTypeV4 {
    ArtifactContentTypeV4::classify(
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
