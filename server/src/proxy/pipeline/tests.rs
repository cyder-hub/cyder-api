use super::{
    ExecutionPlanBuildError, ModelSource, RequestEvidenceDropFinalizer, StreamMode,
    execution_plan_build_error, resolve_model_source, resolve_stream_mode,
};
use cyder_domain::request_evidence::{ApiKeySnapshot, normalize_url};
use serde_json::json;
use std::{sync::Arc, time::Instant};
use tokio::sync::Notify;
use {
    crate::proxy::{
        ExecutionStage, ProxyCancellationContext, ProxyErrorCode, ResponseVisibility,
        ResponseVisibilityTracker,
    },
    crate::service::request_evidence::{
        EvidenceWriter, RequestEvidenceHandle, RequestEvidenceStart,
    },
    cyder_database::{TestDatabase, request_record::RequestRecordRepository},
    cyder_domain::enums::{
        ActualResponseMode, DownstreamProtocol, RequestOperation, RequestRecordStatus,
        RequestStreamMode,
    },
};

#[test]
fn resolve_model_source_reads_request_body_field() {
    let data = json!({ "model": "provider/model" });
    assert_eq!(
        resolve_model_source(&ModelSource::RequestBodyField, &data).unwrap(),
        "provider/model"
    );
}

#[test]
fn resolve_model_source_supports_fixed_model() {
    let data = json!({});
    assert_eq!(
        resolve_model_source(&ModelSource::Fixed("gemini-2.5-pro".to_string()), &data).unwrap(),
        "gemini-2.5-pro"
    );
}

#[test]
fn resolve_model_source_rejects_missing_model_field() {
    let data = json!({});
    let error = resolve_model_source(&ModelSource::RequestBodyField, &data).unwrap_err();
    assert_eq!(error.code(), ProxyErrorCode::InvalidRequestError);
}

#[test]
fn resolve_stream_mode_supports_request_body_and_fixed_values() {
    let streaming = json!({ "stream": true });
    let non_streaming = json!({});

    assert!(resolve_stream_mode(
        StreamMode::RequestBodyField,
        &streaming
    ));
    assert!(!resolve_stream_mode(
        StreamMode::RequestBodyField,
        &non_streaming
    ));
    assert!(resolve_stream_mode(StreamMode::Fixed(true), &non_streaming));
    assert!(!resolve_stream_mode(StreamMode::Fixed(false), &streaming));
}

#[test]
fn execution_plan_errors_preserve_stable_error_classification() {
    for (resolver_error, expected_code, expected_stage) in [
        (
            ExecutionPlanBuildError::InvalidModelFormat("invalid model".to_string()),
            ProxyErrorCode::InvalidRequestError,
            ExecutionStage::Parse,
        ),
        (
            ExecutionPlanBuildError::TargetNotFound("missing target".to_string()),
            ProxyErrorCode::UnsupportedCapabilityError,
            ExecutionStage::Capability,
        ),
        (
            ExecutionPlanBuildError::ProviderConfiguration("invalid source".to_string()),
            ProxyErrorCode::ProviderConfigurationError,
            ExecutionStage::Capability,
        ),
        (
            ExecutionPlanBuildError::TargetInvariant("corrupt binding".to_string()),
            ProxyErrorCode::ServerError,
            ExecutionStage::Capability,
        ),
        (
            ExecutionPlanBuildError::CatalogUnavailable("catalog offline".to_string()),
            ProxyErrorCode::ServerError,
            ExecutionStage::Capability,
        ),
    ] {
        let error = execution_plan_build_error(resolver_error);
        assert_eq!(error.code(), expected_code);
        assert_eq!(error.stage(), expected_stage);
    }
}

#[tokio::test]
async fn dropping_an_authenticated_operation_future_submits_cancelled_evidence() {
    let database = TestDatabase::new_sqlite_default("pipeline-drop-evidence.sqlite").await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let request_id = "6f1cc9e5-12f7-45eb-a020-71a0b742fef6";
    let evidence = RequestEvidenceHandle::try_new(
        Arc::clone(&writer),
        RequestEvidenceStart {
            request_id: request_id.to_string(),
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
    .expect("request evidence should construct");
    let cancellation = ProxyCancellationContext::new();
    cancellation.set_stage(ExecutionStage::Governance);
    let started = Arc::new(Notify::new());
    let task = {
        let started = Arc::clone(&started);
        let guard = RequestEvidenceDropFinalizer::new(
            cancellation,
            evidence,
            ResponseVisibilityTracker::new(),
        );
        tokio::spawn(async move {
            let _guard = guard;
            started.notify_one();
            std::future::pending::<()>().await;
        })
    };
    started.notified().await;

    task.abort();
    let _ = task.await;
    let _ = writer.flush().await;

    let row = RequestRecordRepository::get_by_request_id(&database, request_id)
        .await
        .expect("drop finalizer should persist terminal evidence");
    assert_eq!(row.status, RequestRecordStatus::Cancelled);
    assert_eq!(row.terminal_stage, ExecutionStage::Governance);
    assert_eq!(row.visibility, ResponseVisibility::NotVisible);
    assert_eq!(row.error_code.as_deref(), Some("client_cancelled_error"));
    assert_eq!(row.actual_response_mode, ActualResponseMode::NotFormed);
    assert_eq!(row.downstream_http_status, None);
    assert!(
        RequestRecordRepository::get_artifacts_by_request_id(&database, request_id)
            .await
            .unwrap()
            .is_empty()
    );
    writer.close_and_drain().await;
}
