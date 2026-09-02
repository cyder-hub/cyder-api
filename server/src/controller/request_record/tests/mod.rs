use cyder_domain::request_evidence::{
    ArtifactContentEncodingV4, ArtifactContentTypeV4, ArtifactFailureCodeV4,
    ArtifactInitialManifestV4, ArtifactKindV4, ArtifactObjectStateV4, ArtifactPartialReasonV4,
    ArtifactStorageBackendV4, DIAGNOSTIC_EVENT_SCHEMA_VERSION_V3, DiagnosticCollectorV3,
    EvidenceErrorCategory, EvidenceGapReason, FailedArtifactManifestInputV4,
    MAX_DIAGNOSTIC_EVENTS_V3, RequestRecordId, TransformSegmentV3,
};
use std::{fs, io::Read, path::PathBuf, sync::Arc};

use axum::{
    body::{Body, to_bytes},
    http::{
        HeaderMap, HeaderValue, Method, Request, StatusCode,
        header::{
            self, ACCEPT_ENCODING, CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_ENCODING,
            CONTENT_LENGTH, CONTENT_TYPE,
        },
    },
};
use bytes::Bytes;
use flate2::read::GzDecoder;
use serde_json::{Value, json};
use tower::ServiceExt;

use super::artifact::{RequestArtifactApiError, negotiate_artifact_encoding, parse_artifact_kind};
use super::create_request_record_router;
use super::record::RequestRecordQueryParams;
use {
    crate::service::{
        admin::request_record::RequestRecordListInput,
        admin::request_record::diagnostic::{
            DIAGNOSTICS_API_SCHEMA_VERSION_V3, RequestDiagnosticDetailResponse,
            TransformContextResponse, TransformEventPresence, TransformSegmentEvidence,
            TransformSegmentStatusResponse, request_transform_classification,
            request_transform_status, response_transform_context, response_transform_status,
            transform_request_classification,
        },
        app_state::{AppState, create_test_app_state},
        artifact::{
            ArtifactCaptureRequestV4, ArtifactReadEncoding, ArtifactStreamCaptureRequestV4,
            ArtifactStreamFinalOutcomeV4,
        },
    },
    cyder_database::{
        TestDatabase,
        cost_fact::CostFactRepository,
        request_diagnostic::RequestDiagnosticRecordContext,
        request_record::{
            RequestRecordRepository, models_list_record_fixture, parse_error_record_fixture,
            success_record_fixture,
        },
    },
    cyder_domain::cost::rating::{
        RatingEngineInput, RatingRequestOutcome, RatingStatus, rate_cost_fact,
    },
    cyder_domain::enums::{
        ActualResponseMode, DownstreamProtocol, ExecutionStage, ProxyErrorCode, RequestOperation,
        RequestRecordStatus, RequestStreamMode, ResponseVisibility, UpstreamProtocol,
    },
    cyder_domain::logical_model::{RequestedModelNamespace, RequestedModelVariant},
    cyder_domain::request_evidence::{
        EvidenceEnvelopeV11, EvidenceEnvelopeV12, LogicalModelSnapshot, TransformAction,
        TransformFailureOrigin, TransformOutcomeKind, TransformReasonCode,
    },
    cyder_domain::transform_diagnostics::{TransformDiagnosticOutcome, TransformIssueOutcome},
    cyder_domain::usage::{
        UsageDetail, UsageEvidenceSource, UsageFact, UsageFinality, UsageMeter, UsageObservation,
        UsageProducerProfile,
    },
};

fn complete_openai_usage_fact() -> UsageFact {
    let mut observation = UsageObservation::dispatched(UsageProducerProfile::OpenAiGeneration);
    for (meter, quantity, source) in [
        (
            UsageMeter::TokenUncachedInput,
            7,
            UsageEvidenceSource::DerivedExact,
        ),
        (
            UsageMeter::TokenCacheRead,
            3,
            UsageEvidenceSource::ProviderReported,
        ),
        (
            UsageMeter::TokenOutput,
            5,
            UsageEvidenceSource::ProviderReported,
        ),
        (
            UsageMeter::ImageInputCount,
            0,
            UsageEvidenceSource::DerivedExact,
        ),
        (
            UsageMeter::ImageOutputCount,
            0,
            UsageEvidenceSource::DerivedExact,
        ),
    ] {
        observation
            .observe_meter(meter, quantity, source)
            .expect("UsageFact meter fixture should be valid");
    }
    observation
        .observe_detail(
            UsageDetail::ReasoningOutputTokens,
            2,
            UsageEvidenceSource::ProviderReported,
        )
        .expect("UsageFact detail fixture should be valid");
    UsageFact::freeze(observation, UsageFinality::Final)
        .expect("UsageFact fixture should freeze")
        .fact
}

fn partial_openai_usage_fact() -> UsageFact {
    let mut observation = UsageObservation::dispatched(UsageProducerProfile::OpenAiGeneration);
    observation
        .observe_meter(
            UsageMeter::TokenUncachedInput,
            7,
            UsageEvidenceSource::ProviderReported,
        )
        .expect("partial UsageFact meter fixture should be valid");
    UsageFact::freeze(observation, UsageFinality::NonFinal)
        .expect("partial UsageFact fixture should freeze")
        .fact
}

async fn send(app_state: &Arc<AppState>, uri: &str) -> axum::response::Response {
    create_request_record_router()
        .with_state(Arc::clone(app_state))
        .oneshot(
            Request::builder()
                .uri(uri)
                .body(Body::empty())
                .expect("request should build"),
        )
        .await
        .expect("request record router should respond")
}

async fn json_body(response: axum::response::Response) -> Value {
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should read");
    serde_json::from_slice(&body).expect("response should be JSON")
}

fn decode_gzip(body: &[u8]) -> Vec<u8> {
    let mut decoder = GzDecoder::new(body);
    let mut decoded = Vec::new();
    decoder.read_to_end(&mut decoded).unwrap();
    decoded
}

async fn send_with_headers(
    app_state: &Arc<AppState>,
    uri: &str,
    headers: &[(&str, &str)],
) -> axum::response::Response {
    let mut request = Request::builder().uri(uri).body(Body::empty()).unwrap();
    for (name, value) in headers {
        request.headers_mut().insert(
            name.parse::<axum::http::HeaderName>().unwrap(),
            HeaderValue::from_str(value).unwrap(),
        );
    }
    create_request_record_router()
        .with_state(Arc::clone(app_state))
        .oneshot(request)
        .await
        .expect("request Artifact router should respond")
}

async fn persist_artifact_record(
    app_state: &Arc<AppState>,
    request_id: &str,
    captures: Vec<(
        ArtifactKindV4,
        ArtifactContentTypeV4,
        ArtifactContentEncodingV4,
        Bytes,
    )>,
) -> Vec<ArtifactInitialManifestV4> {
    let mut manifests = Vec::with_capacity(captures.len());
    for (index, (kind, content_type, content_encoding, body)) in captures.into_iter().enumerate() {
        manifests.push(
            app_state
                .artifact_writer()
                .capture(
                    ArtifactCaptureRequestV4::try_new(
                        request_id,
                        kind,
                        content_type,
                        content_encoding,
                        body,
                        1_700_000_010_000 + index as i64,
                    )
                    .expect("Artifact capture fixture should be valid"),
                )
                .resolve()
                .await
                .expect("Artifact capture fixture should resolve"),
        );
    }
    manifests.sort_by_key(|manifest| manifest.artifact_kind().canonical_order());
    let record = success_record_fixture(request_id, 1_700_000_009_000);
    let envelope = EvidenceEnvelopeV11::try_new(
        record.request_id.clone(),
        record,
        Vec::new(),
        manifests.clone(),
    )
    .expect("Artifact Evidence fixture should be valid");
    RequestRecordRepository::persist_envelope(&app_state.database(), &envelope)
        .await
        .expect("Artifact Evidence fixture should persist");
    manifests
}

async fn persist_partial_response_artifacts(
    app_state: &Arc<AppState>,
    request_id: &str,
    captures: Vec<(ArtifactKindV4, ArtifactPartialReasonV4, Bytes)>,
) -> Vec<ArtifactInitialManifestV4> {
    let mut manifests = Vec::with_capacity(captures.len());
    for (index, (kind, reason, body)) in captures.into_iter().enumerate() {
        let (mut session, handle) = app_state
            .artifact_writer()
            .start_stream(
                ArtifactStreamCaptureRequestV4::try_new(
                    request_id,
                    kind,
                    ArtifactContentTypeV4::Text,
                    ArtifactContentEncodingV4::Identity,
                    1_700_000_011_000 + index as i64,
                )
                .unwrap(),
            )
            .into_parts();
        session.try_append(body).unwrap();
        session.finish(ArtifactStreamFinalOutcomeV4::Partial(reason));
        manifests.push(handle.resolve().await.unwrap());
    }
    manifests.sort_by_key(|manifest| manifest.artifact_kind().canonical_order());
    let mut record = success_record_fixture(request_id, 1_700_000_010_500);
    record.stream_mode = RequestStreamMode::Streaming;
    record.actual_response_mode = ActualResponseMode::Streaming;
    record.outcome.visibility = ResponseVisibility::BodyStarted;
    let envelope = EvidenceEnvelopeV11::try_new(
        record.request_id.clone(),
        record,
        Vec::new(),
        manifests.clone(),
    )
    .unwrap();
    RequestRecordRepository::persist_envelope(&app_state.database(), &envelope)
        .await
        .unwrap();
    manifests
}

fn artifact_object_path(app_state: &AppState, manifest: &ArtifactInitialManifestV4) -> PathBuf {
    app_state
        .request_artifact_config()
        .local_backend()
        .and_then(|local| local.root.as_ref())
        .expect("test Artifact root should be configured")
        .join(
            manifest
                .object_key()
                .expect("complete fixture should have an Object Key")
                .as_str(),
        )
}

async fn assert_artifact_error(response: axum::response::Response, status: StatusCode, code: u16) {
    assert_eq!(response.status(), status);
    assert_eq!(
        response.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    assert_eq!(
        response.headers().get("x-content-type-options").unwrap(),
        "nosniff"
    );
    let body = json_body(response).await;
    assert_eq!(body["code"], code);
    assert!(body["code"].is_number());
    assert!(body["msg"].as_str().is_some_and(|msg| !msg.is_empty()));
    assert_eq!(body.as_object().unwrap().len(), 2);
}

mod artifact;
mod cost;
mod diagnostic;
mod record;
