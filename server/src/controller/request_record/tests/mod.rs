use cyder_domain::request_evidence::{
    ArtifactContentEncodingV4, ArtifactContentTypeV4, ArtifactFailureCodeV4,
    ArtifactInitialManifestV4, ArtifactKindV4, ArtifactObjectStateV4, ArtifactPartialReasonV4,
    ArtifactStorageBackendV4, DIAGNOSTIC_EVENT_SCHEMA_VERSION_V5, DiagnosticCollectorV5,
    DiagnosticEventV5, EvidenceEnvelopeV16, EvidenceEnvelopeV16Input, EvidenceErrorCategory,
    EvidenceGapReason, FailedArtifactManifestInputV4, MAX_DIAGNOSTIC_EVENTS_V5, RequestRecord,
    RequestRecordId, TransformSegmentV3, build_initial_cost_fact,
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
            DIAGNOSTICS_API_SCHEMA_VERSION_V4, RequestDiagnosticDetailResponse,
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
        request_diagnostic::RequestDiagnosticRecordContext,
        request_record::{
            RequestRecordRepository, models_list_record_fixture, parse_error_record_fixture,
            success_record_fixture, terminal_envelope_fixture,
        },
    },
    cyder_domain::enums::{
        ActualResponseMode, DownstreamProtocol, ExecutionStage, ProxyErrorCode, RequestOperation,
        RequestRecordStatus, RequestStreamMode, ResponseVisibility, UpstreamProtocol,
    },
    cyder_domain::logical_model::{RequestedModelNamespace, RequestedModelVariant},
    cyder_domain::request_evidence::{
        LogicalModelSnapshot, TransformAction, TransformFailureOrigin, TransformOutcomeKind,
        TransformReasonCode,
    },
    cyder_domain::usage::{
        UsageDetail, UsageEvidenceSource, UsageFact, UsageFinality, UsageMeter, UsageObservation,
        UsageProducerProfile,
    },
};

fn current_envelope(
    record: RequestRecord,
    diagnostic_events: Vec<DiagnosticEventV5>,
    artifact_initial_manifests: Vec<ArtifactInitialManifestV4>,
    usage_fact: Option<UsageFact>,
) -> EvidenceEnvelopeV16 {
    let base = terminal_envelope_fixture(record.clone())
        .expect("Request Record test fixture should form a valid current Envelope");
    let usage_fact = usage_fact.or_else(|| base.usage_fact().cloned());
    let billing_context = base.billing_context().cloned();
    let initial_cost_fact =
        build_initial_cost_fact(&record, usage_fact.as_ref(), billing_context.as_ref(), None)
            .expect("Request Record test CostFact should follow current admission");
    EvidenceEnvelopeV16::try_new(EvidenceEnvelopeV16Input {
        request_record: record,
        usage_fact,
        billing_context,
        rating_context: None,
        initial_cost_fact,
        usd_initial_capture: None,
        terminal_credit: None,
        diagnostic_events,
        artifact_initial_manifests,
    })
    .expect("Request Record test Evidence should satisfy V15 admission")
}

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
    let envelope = current_envelope(record, Vec::new(), manifests.clone(), None);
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
    let mut input = success_record_fixture(request_id, 1_700_000_010_500).into_input_for_test();
    input.stream_mode = RequestStreamMode::Streaming;
    input.actual_response_mode = ActualResponseMode::Streaming;
    input.outcome.visibility = ResponseVisibility::BodyStarted;
    let record = RequestRecord::try_new(input).expect("streaming Artifact record should be valid");
    let envelope = current_envelope(record, Vec::new(), manifests.clone(), None);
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
