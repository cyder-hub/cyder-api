use super::{
    ExecutionPlanBuildError, ModelSource, RequestEvidenceDropFinalizer, StreamMode,
    await_registered_execution, execution_plan_build_error, execution_plan_build_error_kind,
    log_execution_plan_build_failure, resolve_model_source, resolve_stream_mode,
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
    crate::{
        config::ShutdownConfig,
        service::lifecycle::{
            AppLifecycle, CriticalTaskFault, ShutdownCause, TaskFailureCategory, TaskId,
            WorkerPolicy,
        },
    },
    cyder_database::{TestDatabase, request_record::RequestRecordRepository},
    cyder_domain::enums::{
        ActualResponseMode, DownstreamProtocol, RequestOperation, RequestRecordStatus,
        RequestStreamMode,
    },
};

#[tokio::test]
async fn injected_request_cancellation_preempts_a_pending_pipeline_execution() {
    let lifecycle = Arc::new(AppLifecycle::new(
        WorkerPolicy::default(),
        ShutdownConfig::default(),
    ));
    let guard = lifecycle.register_proxy_request().unwrap();
    let cancellation = ProxyCancellationContext::from_request_cancellation(guard.cancellation());
    let request_context = Arc::new(crate::proxy::ProxyRequestContext::from_headers(
        &axum::http::HeaderMap::new(),
    ));
    let task = tokio::spawn(await_registered_execution(
        cancellation,
        request_context,
        std::future::pending(),
    ));
    lifecycle.begin_shutdown(ShutdownCause::CriticalTask(CriticalTaskFault {
        task_id: TaskId::RequestEvidencePersistence,
        category: TaskFailureCategory::Panic,
    }));

    let error = task.await.unwrap().unwrap_err();
    assert_eq!(error.code(), ProxyErrorCode::GatewayShutdownError);
    assert_eq!(error.stage(), ExecutionStage::Receive);
    assert_eq!(error.response_visibility(), ResponseVisibility::NotVisible);
    drop(guard);
    assert_eq!(lifecycle.lifecycle_snapshot().proxy_requests.active, 0);
}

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
            ExecutionPlanBuildError::InvalidRequest("invalid request".to_string()),
            ProxyErrorCode::InvalidRequestError,
            ExecutionStage::Transform,
        ),
        (
            ExecutionPlanBuildError::InvalidPatch("invalid patch".to_string()),
            ProxyErrorCode::InvalidRequestError,
            ExecutionStage::Patch,
        ),
        (
            ExecutionPlanBuildError::PatchConfiguration("invalid patch config".to_string()),
            ProxyErrorCode::ProviderConfigurationError,
            ExecutionStage::Patch,
        ),
        (
            ExecutionPlanBuildError::TargetNotFound("missing target".to_string()),
            ProxyErrorCode::UnsupportedCapabilityError,
            ExecutionStage::Capability,
        ),
        (
            ExecutionPlanBuildError::UnsupportedCapability(
                "unsupported channel capability".to_string(),
            ),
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
async fn execution_plan_failure_event_uses_typed_contract_without_model_or_error_text() {
    let observer = crate::logging::TestEventObserver::default();
    let request_context = crate::proxy::ProxyRequestContext::from_headers_with_test_observer(
        &axum::http::HeaderMap::new(),
        observer.clone(),
    );
    let observation = request_context.observation();
    observation
        .attach_api_key(42)
        .expect("test API key identity should attach");

    crate::logging::with_request_observation_scope(observation, async {
        log_execution_plan_build_failure(
            DownstreamProtocol::Responses,
            RequestOperation::Generation,
            &ExecutionPlanBuildError::TargetInvariant("secret model input".to_string()),
        );
    })
    .await;

    let events = observer.events_for("proxy.execution_plan_build_failed");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].field("api_key_id"), Some("42"));
    assert_eq!(events[0].field("downstream_protocol"), Some("responses"));
    assert_eq!(events[0].field("operation"), Some("GENERATION"));
    assert_eq!(events[0].field("failure_kind"), Some("target_invariant"));
    assert_eq!(events[0].field("error_code"), Some("server_error"));
    assert_eq!(events[0].field("stage"), Some("capability"));
    assert!(
        events[0]
            .fields
            .iter()
            .all(|(_, value)| !value.contains("secret model input"))
    );
    assert!(
        observer
            .events_for("logging.structured_event_rejected")
            .is_empty()
    );

    for error in [
        ExecutionPlanBuildError::InvalidModelFormat(String::new()),
        ExecutionPlanBuildError::InvalidRequest(String::new()),
        ExecutionPlanBuildError::InvalidPatch(String::new()),
        ExecutionPlanBuildError::PatchConfiguration(String::new()),
        ExecutionPlanBuildError::TargetNotFound(String::new()),
        ExecutionPlanBuildError::UnsupportedCapability(String::new()),
        ExecutionPlanBuildError::AccessDenied(String::new()),
        ExecutionPlanBuildError::ModelKindMismatch(String::new()),
        ExecutionPlanBuildError::TargetInvariant(String::new()),
        ExecutionPlanBuildError::ProviderConfiguration(String::new()),
        ExecutionPlanBuildError::CatalogUnavailable(String::new()),
    ] {
        assert!(!execution_plan_build_error_kind(&error).is_empty());
    }
}

#[tokio::test]
async fn dropping_an_authenticated_operation_future_submits_cancelled_evidence() {
    let database = TestDatabase::new_sqlite_default("pipeline-drop-evidence.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let request_id = "6f1cc9e5-12f7-45eb-a020-71a0b742fef6";
    let evidence = RequestEvidenceHandle::try_new(
        Arc::clone(&writer),
        RequestEvidenceStart {
            request_id: request_id.to_string(),
            observation: crate::logging::RequestObservationContext::for_test(request_id),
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

#[tokio::test]
async fn shutdown_first_authenticated_drop_submits_gateway_cancelled_evidence() {
    let database = TestDatabase::new_sqlite_default("pipeline-shutdown-drop-evidence.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let writer = Arc::new(EvidenceWriter::new(database.runtime()));
    let request_id = "66952bb0-bb14-4e1a-9155-2896565818cc";
    let evidence = RequestEvidenceHandle::try_new(
        Arc::clone(&writer),
        RequestEvidenceStart {
            request_id: request_id.to_string(),
            observation: crate::logging::RequestObservationContext::for_test(request_id),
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
            received_instant: Instant::now(),
        },
    )
    .expect("request evidence should construct");
    let lifecycle = Arc::new(AppLifecycle::new(
        WorkerPolicy::default(),
        ShutdownConfig::default(),
    ));
    let request_guard = lifecycle.register_proxy_request().unwrap();
    let cancellation =
        ProxyCancellationContext::from_request_cancellation(request_guard.cancellation());
    cancellation.set_stage(ExecutionStage::Governance);
    lifecycle.begin_shutdown(ShutdownCause::CriticalTask(CriticalTaskFault {
        task_id: TaskId::RequestEvidencePersistence,
        category: TaskFailureCategory::Panic,
    }));

    drop(RequestEvidenceDropFinalizer::new(
        cancellation,
        evidence,
        ResponseVisibilityTracker::new(),
    ));
    let _ = writer.flush().await;

    let row = RequestRecordRepository::get_by_request_id(&database, request_id)
        .await
        .expect("shutdown drop finalizer should persist terminal evidence");
    assert_eq!(row.status, RequestRecordStatus::Cancelled);
    assert_eq!(row.terminal_stage, ExecutionStage::Governance);
    assert_eq!(row.visibility, ResponseVisibility::NotVisible);
    assert_eq!(row.error_code.as_deref(), Some("gateway_shutdown_error"));
    assert_eq!(row.actual_response_mode, ActualResponseMode::NotFormed);
    assert_eq!(row.downstream_http_status, None);
    assert!(
        RequestRecordRepository::get_artifacts_by_request_id(&database, request_id)
            .await
            .unwrap()
            .is_empty()
    );
    drop(request_guard);
    writer.close_and_drain().await;
}
