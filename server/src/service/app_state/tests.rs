use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::{AppState, ServeOutcome};
use crate::config::{
    CONFIG, MetricsConfig, PrometheusConfig, RedisConfig, RuntimeStateBackendType, ShutdownConfig,
};
use crate::service::cost_analysis::{
    CostAnalysisInterval, CostAnalysisQueryRequest, CostAnalysisScopeRequest, CostAnalysisTimezone,
};
use crate::service::lifecycle::{ShutdownPhase, TaskFailureCategory, TaskId, TaskState};
use crate::service::metrics::process::ScrapeResult;
use crate::service::runtime::RuntimeStateBackendBundle;
use bb8::Pool;
use bb8_redis::RedisConnectionManager;
use cyder_database::manager_auth::ManagerAuthInstance;
use cyder_database::request_record::{RequestRecordRepository, success_record_fixture};
use cyder_database::{TestDatabase, runtime::DatabaseRuntime};
use cyder_domain::cost::analysis::{CostAnalysisFilter, CostAnalysisTimeRange};
use cyder_domain::request_evidence::EvidenceEnvelopeV11;
use std::sync::Arc;
use tokio::sync::Semaphore;
use uuid::Uuid;

async fn test_app_state() -> AppState {
    crate::service::bootstrap::TestAppStateBuilder::new(
        TestDatabase::new_sqlite_default("app-state-unit.sqlite").await,
    )
    .build()
    .await
}

#[test]
fn serve_outcome_maps_external_and_critical_shutdown_to_stable_exit_codes() {
    assert_eq!(ServeOutcome::ExternalShutdown.process_exit_code(), 0);
    assert_eq!(ServeOutcome::CriticalTaskShutdown.process_exit_code(), 1);
}

#[tokio::test(start_paused = true)]
async fn app_state_builder_passes_typed_shutdown_config_to_lifecycle() {
    let app_state = crate::service::bootstrap::TestAppStateBuilder::new(
        TestDatabase::new_sqlite_default("app-state-shutdown-config.sqlite").await,
    )
    .shutdown_config(ShutdownConfig {
        request_grace_seconds: 7,
        force_cancel_grace_seconds: 4,
        total_timeout_seconds: 31,
    })
    .build()
    .await;
    let origin = tokio::time::Instant::now();

    assert_eq!(
        app_state.select_shutdown_outcome(async {}).await,
        ServeOutcome::ExternalShutdown
    );
    let draining = app_state.lifecycle_snapshot();
    assert_eq!(draining.phase, ShutdownPhase::Draining);
    assert_eq!(
        draining.global_deadline,
        Some(origin + Duration::from_secs(31))
    );

    let request_grace = app_state
        .advance_shutdown_phase(ShutdownPhase::RequestGrace)
        .unwrap();
    assert_eq!(
        request_grace.request_grace_deadline,
        Some(origin + Duration::from_secs(7))
    );
}

#[test]
fn artifact_lifecycle_to_task_projection_is_exhaustive_and_preserves_terminal_failure() {
    use crate::service::artifact::ArtifactRuntimeLifecycle;

    assert_eq!(
        super::artifact_supervision_state(
            ArtifactRuntimeLifecycle::Starting,
            TaskState::Starting,
            None,
        ),
        TaskState::Starting
    );
    assert_eq!(
        super::artifact_supervision_state(ArtifactRuntimeLifecycle::Open, TaskState::Running, None,),
        TaskState::Running
    );
    assert_eq!(
        super::artifact_supervision_state(
            ArtifactRuntimeLifecycle::Degraded,
            TaskState::Running,
            Some(TaskFailureCategory::TickFailed),
        ),
        TaskState::Degraded
    );
    assert_eq!(
        super::artifact_supervision_state(
            ArtifactRuntimeLifecycle::Draining,
            TaskState::Running,
            None,
        ),
        TaskState::Stopping
    );
    assert_eq!(
        super::artifact_supervision_state(
            ArtifactRuntimeLifecycle::Closed,
            TaskState::Stopping,
            None,
        ),
        TaskState::Stopped
    );
    assert_eq!(
        super::artifact_supervision_state(
            ArtifactRuntimeLifecycle::Closed,
            TaskState::Degraded,
            Some(TaskFailureCategory::JoinFailed),
        ),
        TaskState::Degraded
    );
}

#[tokio::test]
async fn app_state_exposes_target_module_handles() {
    let app_state = test_app_state().await;

    assert_eq!(Arc::strong_count(&app_state.infra()), 1);
    assert_eq!(Arc::strong_count(&app_state.evidence_writer()), 2);
    assert_eq!(Arc::strong_count(&app_state.evidence_finalizer()), 1);
    assert!(
        app_state
            .request_artifact_config()
            .local_backend()
            .and_then(|local| local.root.as_deref())
            .is_some_and(std::path::Path::is_absolute)
    );
    assert_eq!(app_state.artifact_backend().unknown_root_entries(), 0);
    assert!(matches!(
        app_state.artifact_writer().runtime_snapshot().lifecycle,
        crate::service::artifact::ArtifactRuntimeLifecycle::Open
            | crate::service::artifact::ArtifactRuntimeLifecycle::Degraded
    ));
    assert_eq!(Arc::strong_count(&app_state.artifact_reader()), 1);
    assert_eq!(Arc::strong_count(&app_state.artifact_reconciler()), 1);
    assert_eq!(
        app_state.evidence_writer().snapshot().lifecycle,
        cyder_domain::request_evidence::EvidenceWriterLifecycle::Open
    );
    assert_eq!(Arc::strong_count(&app_state.catalog()), 3);
    assert_eq!(Arc::strong_count(&app_state.admin()), 1);
    assert_eq!(Arc::strong_count(&app_state.provider_key_selector()), 1);
    assert_eq!(Arc::strong_count(&app_state.api_key_governance()), 2);
    assert_eq!(Arc::strong_count(&app_state.runtime_backend_status()), 1);
    assert_eq!(Arc::strong_count(&app_state.runtime_backend_health()), 1);
    assert!(Arc::ptr_eq(
        &app_state.secret_encryption(),
        &app_state.admin().secret_encryption,
    ));
    assert!(Arc::ptr_eq(
        &app_state.database(),
        &app_state.catalog().database(),
    ));
    assert!(std::ptr::eq(
        app_state.database().as_ref(),
        app_state.metrics().database(),
    ));
    assert!(!app_state.process_metrics().enabled());
    assert!(app_state.prometheus_exporter().is_none());
    assert!(std::ptr::eq(
        app_state.database().as_ref(),
        app_state.api_key_governance().database(),
    ));
    assert!(std::ptr::eq(
        app_state.database().as_ref(),
        app_state.admin().auth.database(),
    ));
    assert!(Arc::ptr_eq(
        app_state.id_generator(),
        app_state.database().id_generator(),
    ));
    assert!(
        app_state
            .transform_context()
            .shares_id_generator(app_state.id_generator())
    );
}

#[tokio::test]
async fn app_states_own_isolated_prometheus_registries() {
    let first = crate::service::bootstrap::TestAppStateBuilder::new(
        TestDatabase::new_sqlite_default("app-state-prometheus-first.sqlite").await,
    )
    .prometheus_config(PrometheusConfig {
        enabled: true,
        secret: None,
    })
    .build()
    .await;
    let second = crate::service::bootstrap::TestAppStateBuilder::new(
        TestDatabase::new_sqlite_default("app-state-prometheus-second.sqlite").await,
    )
    .prometheus_config(PrometheusConfig {
        enabled: true,
        secret: None,
    })
    .build()
    .await;

    first
        .process_metrics()
        .record_scrape_result(ScrapeResult::Success);
    let first_body = first
        .prometheus_exporter()
        .expect("enabled AppState should own an exporter")
        .encode()
        .expect("first registry should encode");
    let second_body = second
        .prometheus_exporter()
        .expect("enabled AppState should own an exporter")
        .encode()
        .expect("second registry should encode");

    assert!(first_body.contains("cyder_api_prometheus_scrapes_total{result=\"success\"} 1"));
    assert!(!second_body.contains("cyder_api_prometheus_scrapes_total{result=\"success\"}"));
    assert!(!Arc::ptr_eq(
        first.process_metrics(),
        second.process_metrics()
    ));
}

#[tokio::test]
async fn component_only_artifact_degradation_updates_summary_and_prometheus_projection() {
    let app_state = crate::service::bootstrap::TestAppStateBuilder::new(
        TestDatabase::new_sqlite_default("app-state-artifact-projection.sqlite").await,
    )
    .prometheus_config(PrometheusConfig {
        enabled: true,
        secret: None,
    })
    .build()
    .await;
    let app_state = Arc::new(app_state);
    app_state
        .start_background_workers()
        .await
        .expect("background workers should enter their run bodies");

    let before = app_state.task_supervision_snapshot();
    let before_summary = before.summary.expect("startup snapshot should classify");
    assert_eq!(
        before.tasks[TaskId::RequestArtifactWriter.index()].state,
        TaskState::Running
    );

    app_state.artifact_writer().mark_storage_degraded();

    let projected = app_state.task_supervision_snapshot();
    let artifact = projected.tasks[TaskId::RequestArtifactWriter.index()];
    let projected_summary = projected
        .summary
        .expect("projected snapshot should classify");
    assert_eq!(artifact.state, TaskState::Degraded);
    assert!(artifact.last_failure_at.is_some());
    assert_eq!(projected_summary.running, before_summary.running - 1);
    assert_eq!(projected_summary.degraded, before_summary.degraded + 1);
    assert_eq!(projected_summary.classified(), projected_summary.total);

    let body = app_state
        .prometheus_exporter()
        .expect("Prometheus should be enabled")
        .encode()
        .expect("projected runtime snapshot should encode");
    assert!(body.contains(
        "cyder_api_supervised_task_state{task_id=\"request_artifact_writer\",policy=\"DEGRADABLE\",state=\"DEGRADED\"} 1"
    ));
    assert!(!body.contains(
        "cyder_api_supervised_task_state{task_id=\"request_artifact_writer\",policy=\"DEGRADABLE\",state=\"RUNNING\"} 1"
    ));
    assert!(body.contains("cyder_api_artifact_writer_last_error_timestamp_seconds "));

    app_state.shutdown_persistence().await;
}

#[tokio::test]
async fn new_for_test_injects_memory_runtime_backend_bundle() {
    let app_state = AppState::new_for_test(
        TestDatabase::new_sqlite_default("app-state-runtime-bundle.sqlite").await,
    )
    .await;

    assert_eq!(
        app_state.runtime_backend_status().effective_backend,
        RuntimeStateBackendType::Memory
    );
    assert_eq!(
        app_state
            .runtime_backend_status()
            .fallback_reason
            .as_deref(),
        Some("test_isolation")
    );
}

#[tokio::test]
async fn memory_and_redis_app_states_keep_cost_analysis_database_authoritative() {
    let Ok(redis_url) = std::env::var("CYDER_TEST_REDIS_URL") else {
        println!("skipping R7.5 AppState Redis authority test: CYDER_TEST_REDIS_URL is not set");
        return;
    };
    let manager = RedisConnectionManager::new(redis_url.as_str())
        .expect("CYDER_TEST_REDIS_URL should be valid");
    let redis_pool = Pool::builder()
        .max_size(4)
        .build(manager)
        .await
        .expect("R7.5 AppState Redis pool should connect");

    let memory_database =
        TestDatabase::new_sqlite_default("r75-app-state-memory-authority.sqlite").await;
    let redis_database =
        TestDatabase::new_sqlite_default("r75-app-state-redis-authority.sqlite").await;
    let memory = AppState::new_for_test(memory_database).await;

    let mut redis_config = CONFIG.clone();
    redis_config.runtime_state.backend = RuntimeStateBackendType::Redis;
    redis_config.runtime_state.fallback_to_memory = false;
    redis_config.redis = Some(RedisConfig {
        url: redis_url,
        key_prefix: format!("cyder:r75-app-state:{}:", Uuid::new_v4()),
        ..RedisConfig::default()
    });
    let redis_runtime_backend = RuntimeStateBackendBundle::from_config_with_pool(
        &redis_config,
        false,
        Some(redis_pool),
        redis_database.runtime(),
    )
    .await
    .expect("Redis runtime backend should initialize without fallback");
    let redis =
        AppState::new_for_test_with_runtime_backend(redis_database, redis_runtime_backend).await;

    assert_eq!(
        memory.runtime_backend_status().effective_backend,
        RuntimeStateBackendType::Memory,
    );
    assert_eq!(
        redis.runtime_backend_status().effective_backend,
        RuntimeStateBackendType::Redis,
    );
    for app_state in [&memory, &redis] {
        assert!(std::ptr::eq(
            app_state.database().as_ref(),
            app_state.api_key_governance().database(),
        ));
        let record =
            success_record_fixture("75f50000-0000-4000-8000-000000000019", 1_700_700_000_000);
        let envelope =
            EvidenceEnvelopeV11::try_new(record.request_id.clone(), record, Vec::new(), Vec::new())
                .unwrap();
        assert!(
            app_state
                .evidence_writer()
                .admit_envelope(envelope)
                .await
                .accepted()
        );
        app_state.evidence_writer().flush().await.unwrap();
    }

    let request = CostAnalysisQueryRequest {
        scope: CostAnalysisScopeRequest {
            range: CostAnalysisTimeRange::try_new(1_700_700_000_000, 1_700_700_001_000).unwrap(),
            timezone: Some("UTC".into()),
            filters: CostAnalysisFilter::default(),
        },
        interval: CostAnalysisInterval::Minute,
        top_n: 5,
    };
    let timezone = CostAnalysisTimezone::parse("UTC").unwrap();
    let memory_result = memory
        .cost_analysis()
        .query(request.clone(), timezone)
        .await
        .unwrap();
    let redis_result = redis
        .cost_analysis()
        .query(request, timezone)
        .await
        .unwrap();
    assert_eq!(memory_result.scan_count, 1);
    assert_eq!(redis_result.scan_count, 1);
    assert_eq!(
        memory_result.request_coverage,
        redis_result.request_coverage
    );
    assert_eq!(memory_result.rating_coverage, redis_result.rating_coverage);
    assert_eq!(
        memory_result.reported_coverage,
        redis_result.reported_coverage
    );
    assert_eq!(memory_result.by_currency, redis_result.by_currency);
    assert_eq!(memory_result.money, redis_result.money);
    assert_eq!(memory_result.usage_meters, redis_result.usage_meters);
    assert_eq!(memory_result.usage_details, redis_result.usage_details);
    assert_eq!(memory_result.trend, redis_result.trend);
    assert_eq!(memory_result.top, redis_result.top);
    assert_eq!(memory_result.gaps, redis_result.gaps);
    assert_eq!(
        memory_result.reported_comparison,
        redis_result.reported_comparison
    );

    memory.shutdown_persistence().await;
    redis.shutdown_persistence().await;
}

#[tokio::test]
async fn app_state_operator_status_exposes_memory_runtime_backend() {
    let app_state = AppState::new_for_test(
        TestDatabase::new_sqlite_default("app-state-operator-status.sqlite").await,
    )
    .await;

    let status = app_state.runtime_state_backend_operator_status().await;

    assert_eq!(status.runtime_effective_backend, "memory");
    assert_eq!(status.catalog_cache_backend, "memory");
    assert!(status.last_error.is_none());
}

#[tokio::test]
async fn app_state_exposes_static_request_settings() {
    let app_state = AppState::new_for_test(
        TestDatabase::new_sqlite_default("app-state-static-config.sqlite").await,
    )
    .await;

    assert_eq!(app_state.max_body_size(), CONFIG.max_body_size);
    assert_eq!(app_state.timezone(), CONFIG.timezone.as_deref());
    assert_eq!(
        app_state.cost_analysis_timezone().name(),
        CONFIG.timezone.as_deref().unwrap_or("UTC")
    );
}

#[tokio::test]
async fn manager_session_cleanup_tick_removes_expired_rows_and_survives_storage_failure() {
    let test_db_context =
        TestDatabase::new_sqlite_default("app-state-session-cleanup.sqlite").await;

    (async {
        let app_state = super::create_test_app_state(test_db_context.clone()).await;
        let database = test_db_context.runtime();
        let now = crate::utils::auth::get_current_timestamp();
        let expired = ManagerAuthInstance::create_instance(
            &database,
            "expired-cleanup".to_string(),
            crate::utils::auth::manager_jwt_key_id().to_string(),
            uuid::Uuid::new_v4().to_string(),
            now - 2,
            now - 1,
            now + 100,
        )
        .await
        .expect("expired fixture should create");

        assert_eq!(app_state.tick_manager_session_cleanup().await, Some(1));
        assert!(
            ManagerAuthInstance::get_instance(&database, expired.id)
                .await
                .expect("expired lookup should query")
                .is_none()
        );

        test_db_context
            .execute_sqlite_batch("DROP TABLE manager_auth_instance")
            .await
            .expect("session table should drop");

        assert_eq!(app_state.tick_manager_session_cleanup().await, None);
        assert!(
            app_state.max_body_size() > 0,
            "proxy state must remain usable"
        );
    })
    .await;
}

#[tokio::test]
async fn app_state_shutdown_joins_workers_drains_records_and_closes_database_last() {
    let database = TestDatabase::new_sqlite_default("app-state-persistence-shutdown.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let database_url = database.database_url().to_string();
    let app_state = super::create_test_app_state(database).await;
    let request_id = "76f60000-0000-4000-8000-000000000016";
    let record = success_record_fixture(request_id, 1_700_800_000_000);
    let envelope =
        EvidenceEnvelopeV11::try_new(record.request_id.clone(), record, Vec::new(), Vec::new())
            .unwrap();
    assert!(
        app_state
            .evidence_writer()
            .admit_envelope(envelope)
            .await
            .accepted()
    );
    app_state
        .start_background_workers()
        .await
        .expect("background workers should enter their run bodies");
    let expected_workers = 4 + usize::from(app_state.metrics().config().enabled);
    assert_eq!(app_state.worker_count(), expected_workers);

    app_state.shutdown_persistence().await;

    assert_eq!(app_state.worker_count(), 0);
    let evidence = app_state.evidence_writer().snapshot();
    assert_eq!(
        evidence.lifecycle,
        cyder_domain::request_evidence::EvidenceWriterLifecycle::Closed
    );
    assert_eq!(evidence.inserted, 1);
    assert!(evidence.last_drain_report.is_some());
    let supervision = app_state.task_supervision_snapshot();
    let persistence = supervision.tasks[TaskId::RequestEvidencePersistence.index()];
    let post_commit = supervision.tasks[TaskId::RequestEvidencePostCommit.index()];
    let artifact_writer = supervision.tasks[TaskId::RequestArtifactWriter.index()];
    let artifact_reconciler = supervision.tasks[TaskId::RequestArtifactReconciler.index()];
    let catalog_cleanup = supervision.tasks[TaskId::CatalogMemoryCacheCleanup.index()];
    assert_eq!(persistence.state, TaskState::Stopped);
    assert_eq!(post_commit.state, TaskState::Stopped);
    assert_eq!(artifact_writer.state, TaskState::Stopped);
    assert_eq!(artifact_reconciler.state, TaskState::Stopped);
    assert_eq!(catalog_cleanup.state, TaskState::Stopped);
    assert_eq!(persistence.last_success_at, evidence.last_success_at);
    assert_eq!(persistence.last_failure_at, evidence.last_error_at);
    let artifact = app_state.artifact_writer().runtime_snapshot();
    assert_eq!(artifact_writer.last_success_at, artifact.last_success_at);
    assert_eq!(artifact_writer.last_failure_at, artifact.last_error_at);
    let finalization = app_state.evidence_finalizer().snapshot();
    assert!(!finalization.accepting);
    assert_eq!(finalization.active, 0);
    assert_eq!(
        app_state.artifact_writer().runtime_snapshot().lifecycle,
        crate::service::artifact::ArtifactRuntimeLifecycle::Closed
    );
    assert!(app_state.database().snapshot().shutting_down);
    assert!(matches!(
        app_state.database().readiness_probe().await,
        Err(cyder_database::error::PersistenceError::ShuttingDown)
    ));

    let restarted_database = Arc::new(
        DatabaseRuntime::connect(
            &database_url,
            CONFIG.db_pool_size,
            CONFIG.database_io.clone(),
            Arc::clone(app_state.id_generator()),
        )
        .await
        .expect("AppState restart database should reconnect after ordered shutdown"),
    );
    let restarted = Arc::new(
        AppState::new(
            Arc::clone(&restarted_database),
            Arc::clone(restarted_database.id_generator()),
        )
        .await,
    );
    let persisted = RequestRecordRepository::get_by_request_id(&restarted_database, request_id)
        .await
        .expect("drained RequestRecord should survive AppState recreation");
    assert_eq!(persisted.request_id, request_id);
    assert_eq!(
        restarted.evidence_writer().snapshot().lifecycle,
        cyder_domain::request_evidence::EvidenceWriterLifecycle::Open
    );
    restarted
        .start_background_workers()
        .await
        .expect("restarted background workers should enter their run bodies");
    assert_eq!(
        restarted.worker_count(),
        4 + usize::from(restarted.metrics().config().enabled)
    );
    restarted.shutdown_persistence().await;
    assert_eq!(restarted.worker_count(), 0);
    assert!(restarted.database().snapshot().shutting_down);
}

#[tokio::test]
async fn cost_analysis_worker_remains_registered_when_metrics_are_disabled() {
    let app_state = crate::service::bootstrap::TestAppStateBuilder::new(
        TestDatabase::new_sqlite_default("app-state-metrics-disabled.sqlite").await,
    )
    .metrics_config(MetricsConfig {
        enabled: false,
        ..MetricsConfig::default()
    })
    .prometheus_config(PrometheusConfig {
        enabled: true,
        secret: None,
    })
    .build()
    .await;
    let app_state = Arc::new(app_state);
    app_state
        .start_background_workers()
        .await
        .expect("background workers should enter their run bodies");
    assert_eq!(app_state.worker_count(), 4);
    assert_eq!(
        app_state.task_supervision_snapshot().tasks[TaskId::MetricsReconciliation.index()].state,
        TaskState::Disabled
    );
    let body = app_state
        .prometheus_exporter()
        .expect("Prometheus should be enabled for the disabled-worker assertion")
        .encode()
        .expect("runtime exposition should encode");
    for absent in [
        "cyder_api_metrics_reconciliation_ticks_total{",
        "cyder_api_metrics_reconciliation_records_total{",
        "cyder_api_metrics_reconciliation_last_tick_timestamp_seconds ",
    ] {
        assert!(
            !body.contains(absent),
            "historical metrics disabled must omit {absent}"
        );
    }
    app_state.shutdown_persistence().await;
    assert_eq!(app_state.worker_count(), 0);
}

#[tokio::test]
async fn all_periodic_workers_enter_run_body_and_join_to_their_declared_terminal_state() {
    let app_state = crate::service::bootstrap::TestAppStateBuilder::new(
        TestDatabase::new_sqlite_default("app-state-all-periodic-workers.sqlite").await,
    )
    .metrics_config(MetricsConfig {
        enabled: true,
        ..MetricsConfig::default()
    })
    .enable_fx_worker()
    .enable_credit_replenishment_worker()
    .enable_credit_runtime_worker()
    .build()
    .await;
    let app_state = Arc::new(app_state);
    app_state
        .start_background_workers()
        .await
        .expect("background workers should enter their run bodies");

    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let snapshot = app_state.task_supervision_snapshot();
            if !snapshot
                .tasks
                .iter()
                .any(|task| task.state == TaskState::Starting)
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("all enabled fixed tasks should enter their run body");

    let running = app_state.task_supervision_snapshot();
    assert_eq!(
        running
            .summary
            .expect("startup snapshot should classify")
            .running,
        12
    );
    assert_eq!(app_state.worker_count(), 8);

    app_state.shutdown_persistence().await;

    let stopped = app_state.task_supervision_snapshot();
    assert_eq!(
        stopped
            .summary
            .expect("shutdown snapshot should classify")
            .stopped,
        12
    );
    assert_eq!(app_state.worker_count(), 0);
    assert!(!app_state.credit_replenishment().health().running);
    assert!(!app_state.credit_runtime().reconciliation_health().running);
}

#[tokio::test]
async fn app_state_registers_exactly_one_cancellable_fx_worker() {
    let app_state = crate::service::bootstrap::TestAppStateBuilder::new(
        TestDatabase::new_sqlite_default("app-state-fx-worker.sqlite").await,
    )
    .enable_fx_worker()
    .build()
    .await;
    cyder_database::fx_rate::FxRateRepository::configure_automatic_source(
        &app_state.database(),
        0,
        false,
        1,
    )
    .await
    .unwrap();
    let expected_workers = 5 + usize::from(app_state.metrics().config().enabled);
    let app_state = Arc::new(app_state);
    app_state
        .start_background_workers()
        .await
        .expect("background workers should enter their run bodies");
    assert_eq!(app_state.worker_count(), expected_workers);
    app_state.shutdown_persistence().await;
    assert_eq!(app_state.worker_count(), 0);
}

#[tokio::test]
async fn app_state_registers_exactly_one_cancellable_credit_replenishment_worker() {
    let app_state = crate::service::bootstrap::TestAppStateBuilder::new(
        TestDatabase::new_sqlite_default("app-state-credit-replenishment-worker.sqlite").await,
    )
    .enable_credit_replenishment_worker()
    .build()
    .await;
    let expected_workers = 5 + usize::from(app_state.metrics().config().enabled);
    let app_state = Arc::new(app_state);
    app_state
        .start_background_workers()
        .await
        .expect("background workers should enter their run bodies");
    assert_eq!(app_state.worker_count(), expected_workers);
    tokio::task::yield_now().await;
    assert!(app_state.credit_replenishment().health().running);
    app_state.shutdown_persistence().await;
    assert_eq!(app_state.worker_count(), 0);
    assert!(!app_state.credit_replenishment().health().running);
}

#[tokio::test]
async fn app_state_registers_exactly_one_cancellable_credit_runtime_worker() {
    let app_state = crate::service::bootstrap::TestAppStateBuilder::new(
        TestDatabase::new_sqlite_default("app-state-credit-runtime-worker.sqlite").await,
    )
    .enable_credit_runtime_worker()
    .build()
    .await;
    let expected_workers = 5 + usize::from(app_state.metrics().config().enabled);
    let app_state = Arc::new(app_state);
    app_state
        .start_background_workers()
        .await
        .expect("background workers should enter their run bodies");
    assert_eq!(app_state.worker_count(), expected_workers);
    tokio::task::yield_now().await;
    assert!(app_state.credit_runtime().reconciliation_health().running);
    app_state.shutdown_persistence().await;
    assert_eq!(app_state.worker_count(), 0);
    assert!(!app_state.credit_runtime().reconciliation_health().running);
}

#[tokio::test]
async fn app_state_shutdown_waits_for_owned_request_cleanup_before_writer_drain() {
    let app_state = super::create_test_app_state(
        TestDatabase::new_sqlite_default("app-state-request-cleanup-shutdown.sqlite").await,
    )
    .await;
    let started = Arc::new(Semaphore::new(0));
    let release = Arc::new(Semaphore::new(0));
    let completed = Arc::new(AtomicBool::new(false));
    app_state.infra().spawn_request_cleanup({
        let started = Arc::clone(&started);
        let release = Arc::clone(&release);
        let completed = Arc::clone(&completed);
        async move {
            started.add_permits(1);
            release
                .acquire()
                .await
                .expect("cleanup release should remain open")
                .forget();
            completed.store(true, Ordering::Release);
        }
    });
    started
        .acquire()
        .await
        .expect("cleanup should start")
        .forget();

    let shutdown_state = Arc::clone(&app_state);
    let mut shutdown = tokio::spawn(async move {
        shutdown_state.shutdown_persistence().await;
    });
    assert!(
        tokio::time::timeout(Duration::from_millis(20), &mut shutdown)
            .await
            .is_err(),
        "shutdown must wait for the owned terminal cleanup"
    );
    release.add_permits(1);
    shutdown.await.expect("shutdown should join");

    assert!(completed.load(Ordering::Acquire));
    assert!(app_state.database().snapshot().shutting_down);
}

#[tokio::test(start_paused = true)]
async fn global_deadline_invokes_every_owner_and_repeated_shutdown_reuses_the_report() {
    let app_state = Arc::new(
        crate::service::bootstrap::TestAppStateBuilder::new(
            TestDatabase::new_sqlite_default("app-state-global-shutdown-deadline.sqlite").await,
        )
        .shutdown_config(ShutdownConfig {
            request_grace_seconds: 5,
            force_cancel_grace_seconds: 3,
            total_timeout_seconds: 30,
        })
        .build()
        .await,
    );
    let request = app_state
        .register_proxy_request()
        .expect("request should register before shutdown");
    app_state
        .infra()
        .spawn_request_cleanup(async { std::future::pending::<()>().await });

    let shutdown_state = Arc::clone(&app_state);
    let shutdown = tokio::spawn(async move {
        shutdown_state
            .lifecycle
            .shutdown(shutdown_state.as_ref())
            .await
    });
    while app_state.lifecycle_snapshot().phase != ShutdownPhase::RequestGrace {
        tokio::task::yield_now().await;
    }
    tokio::time::advance(Duration::from_secs(30)).await;
    let first = shutdown.await.expect("global shutdown should return");

    assert!(!first.completed);
    assert_eq!(first.remaining_budget, Duration::ZERO);
    assert!(first.timed_out >= 1);
    assert!(first.aborted >= 1);
    assert!(first.unfinished >= 1);
    assert_eq!(app_state.lifecycle_snapshot().phase, ShutdownPhase::Exit);
    assert!(app_state.database().snapshot().shutting_down);
    assert!(!app_state.evidence_finalizer().snapshot().accepting);
    assert_eq!(
        request.cancellation().cause(),
        Some(crate::service::lifecycle::RequestCancellationCause::GatewayShutdown)
    );

    let repeated = app_state.lifecycle.shutdown(app_state.as_ref()).await;
    assert_eq!(repeated, first);
    request.complete();
}
