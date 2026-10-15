use std::{future::Future, sync::Arc, time::Duration};

use axum::Router;
use chrono::Utc;
use cyder_domain::id::IdGenerator;
use cyder_transform::TransformContext;
use thiserror::Error;

use crate::service::account_balance::AccountBalanceService;
use crate::service::admin::AdminServices;
use crate::service::admin::user_group::UserGroupAdminService;
use crate::service::artifact::{
    ArtifactReader, ArtifactReconciler, ArtifactRuntimeLifecycle, ArtifactRuntimeSnapshot,
    ArtifactWriter,
};
use crate::service::auth::AuthService;
use crate::service::cache::CacheError;
use crate::service::catalog::CatalogService;
use crate::service::cost_analysis::CostAnalysisTimezone;
use crate::service::credit_replenishment::UserCreditReplenishmentService;
use crate::service::fx_rate::FxRateService;
use crate::service::image_admission::ImageGenerationAdmission;
use crate::service::infra::AppInfra;
use crate::service::lifecycle::{
    AppLifecycle, InvalidShutdownPhaseTransition, LifecycleSnapshot, LifecycleStartupError,
    ShutdownCause, ShutdownPhase, TaskFailureCategory, TaskId, TaskState, TaskSupervisionSnapshot,
};
#[cfg(test)]
use crate::service::lifecycle::{ProxyRequestGuard, ProxyRequestRegistrationError};
use crate::service::metrics::MetricsService;
use crate::service::metrics::process::{ProcessMetrics, PrometheusExporter};
use crate::service::model_diagnostics::ModelDiagnosticsRuntime;
use crate::service::provider_balance::ProviderBalanceService;
use crate::service::request_evidence::{EvidenceFinalizer, EvidenceWriter};
#[cfg(test)]
use crate::service::runtime::ApiKeyGovernanceService;
use crate::service::runtime::{
    CreditRuntimeService, ProviderKeySelector, RuntimeStateBackendHealth,
    RuntimeStateBackendOperatorStatus, RuntimeStateBackendStatus, UserGovernanceService,
};
use crate::service::secret_encryption::SecretEncryptionService;
use crate::service::self_account::SelfAccountService;
use crate::service::sensitive_content::SensitiveContentService;
use crate::service::user_keys::UserKeyCommandService;
use crate::service::user_model_access::UserModelAccessService;
use cyder_database::runtime::DatabaseRuntime;
use cyder_domain::request_evidence::EvidenceWriterSnapshot;

#[cfg(test)]
use crate::config::RequestArtifactConfig;
#[cfg(test)]
use crate::service::artifact::ArtifactObjectBackend;
#[cfg(test)]
use crate::service::request_evidence::TestRequestRecordPersistedSinkHub;
#[cfg(test)]
use cyder_database::test_support::TestDatabase;

#[derive(Clone)]
pub(super) struct PersistenceContext {
    pub(super) database: Arc<DatabaseRuntime>,
    pub(super) id_generator: Arc<IdGenerator>,
    pub(super) evidence_writer: Arc<EvidenceWriter>,
    pub(super) evidence_finalizer: Arc<EvidenceFinalizer>,
    pub(super) artifact_writer: Arc<ArtifactWriter>,
    pub(super) artifact_reader: Arc<ArtifactReader>,
    pub(super) artifact_reconciler: Arc<ArtifactReconciler>,
    pub(super) artifact_shutdown_timeout: Duration,
}

#[derive(Clone)]
pub(super) struct ServiceContext {
    pub(super) infra: Arc<AppInfra>,
    pub(super) catalog: Arc<CatalogService>,
    pub(super) fx_rate: Arc<FxRateService>,
    pub(super) credit_replenishment: Arc<UserCreditReplenishmentService>,
    pub(super) admin: Arc<AdminServices>,
    pub(super) auth: Arc<AuthService>,
    pub(super) metrics: Arc<MetricsService>,
    pub(super) performance_log: Arc<crate::service::performance_log::PerformanceLog>,
    pub(super) secret_encryption: Arc<SecretEncryptionService>,
    pub(super) operations_settings: Arc<crate::service::operations::OperationsSettingsService>,
    pub(super) operations_evaluation: Arc<crate::service::operations::OperationsEvaluationService>,
    pub(super) operations_events: Arc<crate::service::operations::OperationsEventsService>,
    pub(super) operations_webhook: Arc<crate::service::operations::WebhookTransport>,
    pub(super) operations_delivery: Arc<crate::service::operations::OperationsDeliveryService>,
    pub(super) operations_smtp: Arc<crate::service::operations::SmtpTransport>,
    pub(super) sensitive_content: Arc<SensitiveContentService>,
    pub(super) provider_balance: Arc<ProviderBalanceService>,
    pub(super) account_balance: Arc<AccountBalanceService>,
    pub(super) model_diagnostics: Arc<ModelDiagnosticsRuntime>,
    pub(super) user_model_access: Arc<UserModelAccessService>,
    pub(super) user_group_admin: Arc<UserGroupAdminService>,
}

#[derive(Clone)]
pub(super) struct RuntimeContext {
    pub(super) credit_runtime: Arc<CreditRuntimeService>,
    pub(super) provider_key_selector: Arc<ProviderKeySelector>,
    #[cfg(test)]
    pub(super) api_key_governance: Arc<ApiKeyGovernanceService>,
    pub(super) user_governance: Arc<UserGovernanceService>,
    pub(super) backend_status: Arc<RuntimeStateBackendStatus>,
    pub(super) backend_health: Arc<RuntimeStateBackendHealth>,
}

#[derive(Clone)]
pub(super) struct RequestSettings {
    pub(super) manager_auth_browser_origin: Option<String>,
    pub(super) max_body_size: usize,
    pub(super) timezone: Option<String>,
    pub(super) cost_analysis_timezone: CostAnalysisTimezone,
    pub(super) image_generation_admission: Arc<ImageGenerationAdmission>,
    pub(super) image_sse_response: crate::config::SseResponseConfig,
}

#[cfg(test)]
#[derive(Clone)]
pub(super) struct TestContext {
    pub(super) persisted_sink: Arc<TestRequestRecordPersistedSinkHub>,
    pub(super) request_artifact_config: RequestArtifactConfig,
    pub(super) artifact_backend: Arc<ArtifactObjectBackend>,
    pub(super) _database: Option<TestDatabase>,
    pub(super) _artifact_temp_dir: Arc<tempfile::TempDir>,
}

#[derive(Clone)]
pub struct AppState {
    persistence: PersistenceContext,
    transform: TransformContext,
    services: ServiceContext,
    runtime: RuntimeContext,
    process_metrics: Arc<ProcessMetrics>,
    prometheus_exporter: Option<Arc<PrometheusExporter>>,
    settings: RequestSettings,
    lifecycle: Arc<AppLifecycle>,
    #[cfg(test)]
    test: TestContext,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskStartupError {
    RegistrationInvariant,
    CriticalTask,
}

impl TaskStartupError {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RegistrationInvariant => "registration_invariant",
            Self::CriticalTask => "critical_task",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServeOutcome {
    ExternalShutdown,
    CriticalTaskShutdown,
}

impl ServeOutcome {
    pub const fn process_exit_code(self) -> u8 {
        match self {
            Self::ExternalShutdown => 0,
            Self::CriticalTaskShutdown => 1,
        }
    }
}

impl AppState {
    #[cfg(not(test))]
    pub async fn new(database: Arc<DatabaseRuntime>, id_generator: Arc<IdGenerator>) -> Self {
        crate::service::bootstrap::AppStateBuilder::new(database, id_generator)
            .build()
            .await
            .expect("failed to initialize app state")
    }

    #[cfg(test)]
    pub async fn new(database: Arc<DatabaseRuntime>, id_generator: Arc<IdGenerator>) -> Self {
        assert!(Arc::ptr_eq(database.id_generator(), &id_generator));
        crate::service::bootstrap::TestAppStateBuilder::from_runtime(database)
            .build()
            .await
    }

    #[cfg(test)]
    pub(crate) async fn new_for_test(test_database: TestDatabase) -> Self {
        crate::service::bootstrap::TestAppStateBuilder::new(test_database)
            .build()
            .await
    }

    #[cfg(test)]
    pub(crate) async fn new_for_test_with_runtime_backend(
        test_database: TestDatabase,
        runtime_backend: crate::service::runtime::RuntimeStateBackendBundle,
    ) -> Self {
        crate::service::bootstrap::TestAppStateBuilder::new(test_database)
            .runtime_backend(runtime_backend)
            .build()
            .await
    }

    pub(super) fn from_bootstrap(
        persistence: PersistenceContext,
        transform: TransformContext,
        services: ServiceContext,
        runtime: RuntimeContext,
        process_metrics: Arc<ProcessMetrics>,
        prometheus_exporter: Option<Arc<PrometheusExporter>>,
        settings: RequestSettings,
        lifecycle: Arc<AppLifecycle>,
        #[cfg(test)] test: TestContext,
    ) -> Self {
        lifecycle
            .operations_control()
            .bind_metrics(Arc::clone(&process_metrics));
        Self {
            persistence,
            transform,
            services,
            runtime,
            process_metrics,
            prometheus_exporter,
            settings,
            lifecycle,
            #[cfg(test)]
            test,
        }
    }

    pub(crate) fn database(&self) -> &Arc<DatabaseRuntime> {
        &self.persistence.database
    }

    pub(crate) fn performance_log(&self) -> &Arc<crate::service::performance_log::PerformanceLog> {
        &self.services.performance_log
    }

    pub(crate) fn operation_audit(
        &self,
    ) -> &Arc<crate::service::operation_audit::OperationAuditService> {
        &self.services.admin.operation_audit
    }

    #[cfg(feature = "test-support")]
    pub fn take_operation_actors_for_test(
        &self,
    ) -> Vec<(
        cyder_domain::operation_audit::OperationActor,
        cyder_domain::user::UserOperation,
    )> {
        self.operation_audit().take_observed_actors()
    }

    #[cfg(feature = "test-support")]
    pub fn expire_operation_approval_for_test(&self, ticket: uuid::Uuid) {
        self.auth().expire_approval_for_test(ticket);
    }

    #[cfg(feature = "test-support")]
    pub fn fail_operation_catalog_sync_once_for_test(&self) {
        self.catalog().fail_models_catalog_sync_once_for_test();
    }

    /// Native integration fixtures trust a local CA while preserving certificate
    /// and hostname verification. Absent from the ordinary product build.
    #[cfg(feature = "test-support")]
    pub fn with_operations_test_ca(mut self, ca: &[u8]) -> Self {
        use crate::service::operations::{
            OperationsDeliveryService, SmtpTransport, WebhookTransport,
        };
        self.services.operations_webhook = Arc::new(WebhookTransport::with_test_ca(ca));
        self.services.operations_smtp = Arc::new(SmtpTransport::with_test_ca(ca));
        self.services.operations_delivery = Arc::new(
            OperationsDeliveryService::new(
                Arc::clone(&self.persistence.database),
                Arc::clone(&self.services.secret_encryption),
                Arc::clone(&self.services.operations_webhook),
                Arc::clone(&self.services.operations_smtp),
            )
            .with_control(self.lifecycle.operations_control()),
        );
        self
    }

    pub(crate) fn user_keys(&self) -> UserKeyCommandService {
        UserKeyCommandService::new(
            Arc::clone(&self.persistence.database),
            Arc::clone(&self.services.catalog),
            Arc::clone(self.operation_audit()),
        )
    }

    pub(crate) fn self_account(&self) -> SelfAccountService {
        SelfAccountService::new(
            Arc::clone(&self.persistence.database),
            Arc::clone(&self.services.auth),
            Arc::clone(&self.services.secret_encryption),
            self.user_keys(),
            Arc::clone(&self.services.catalog),
            Arc::clone(&self.services.user_model_access),
            Arc::clone(&self.services.sensitive_content),
        )
    }

    pub(crate) fn id_generator(&self) -> &Arc<IdGenerator> {
        &self.persistence.id_generator
    }

    pub(crate) fn transform_context(&self) -> &TransformContext {
        &self.transform
    }

    pub(crate) fn infra(&self) -> &Arc<AppInfra> {
        &self.services.infra
    }

    pub(crate) fn evidence_writer(&self) -> &Arc<EvidenceWriter> {
        &self.persistence.evidence_writer
    }

    pub(crate) fn task_supervision_snapshot(&self) -> TaskSupervisionSnapshot {
        let evidence = self.evidence_writer().snapshot();
        let artifact = self.artifact_writer().runtime_snapshot();
        project_task_supervision_snapshot(
            self.lifecycle.task_supervision_snapshot(),
            &evidence,
            &artifact,
        )
    }

    pub(crate) fn lifecycle_snapshot(&self) -> LifecycleSnapshot {
        self.lifecycle.lifecycle_snapshot()
    }

    pub(crate) fn subscribe_lifecycle(&self) -> tokio::sync::watch::Receiver<LifecycleSnapshot> {
        self.lifecycle.subscribe_lifecycle()
    }

    pub(crate) fn proxy_lifecycle(&self) -> Arc<AppLifecycle> {
        Arc::clone(&self.lifecycle)
    }

    #[cfg(test)]
    pub(crate) fn register_proxy_request(
        &self,
    ) -> Result<ProxyRequestGuard, ProxyRequestRegistrationError> {
        self.lifecycle.register_proxy_request()
    }

    #[allow(dead_code)]
    pub(crate) fn advance_shutdown_phase(
        &self,
        phase: ShutdownPhase,
    ) -> Result<LifecycleSnapshot, InvalidShutdownPhaseTransition> {
        self.lifecycle.advance_shutdown_phase(phase)
    }

    pub(crate) fn advance_for_elapsed_shutdown_deadline(&self) -> LifecycleSnapshot {
        self.lifecycle.advance_for_elapsed_shutdown_deadline()
    }

    pub(crate) fn evidence_finalizer(&self) -> &Arc<EvidenceFinalizer> {
        &self.persistence.evidence_finalizer
    }

    pub(crate) fn catalog(&self) -> &Arc<CatalogService> {
        &self.services.catalog
    }

    pub(crate) fn user_model_access(&self) -> &Arc<UserModelAccessService> {
        &self.services.user_model_access
    }

    pub(crate) fn user_group_admin(&self) -> &Arc<UserGroupAdminService> {
        &self.services.user_group_admin
    }

    pub(crate) fn fx_rate(&self) -> &Arc<FxRateService> {
        &self.services.fx_rate
    }

    pub(crate) fn credit_replenishment(&self) -> &Arc<UserCreditReplenishmentService> {
        &self.services.credit_replenishment
    }

    pub(crate) fn credit_runtime(&self) -> &Arc<CreditRuntimeService> {
        &self.runtime.credit_runtime
    }

    pub(crate) fn admin(&self) -> &Arc<AdminServices> {
        &self.services.admin
    }

    pub(crate) fn auth(&self) -> &Arc<AuthService> {
        &self.services.auth
    }

    pub(crate) fn provider_key_selector(&self) -> &Arc<ProviderKeySelector> {
        &self.runtime.provider_key_selector
    }

    #[cfg(test)]
    pub(crate) fn api_key_governance(&self) -> &Arc<ApiKeyGovernanceService> {
        &self.runtime.api_key_governance
    }

    pub(crate) fn user_governance(&self) -> &Arc<UserGovernanceService> {
        &self.runtime.user_governance
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn statistics_metrics_for_test(&self) -> &Arc<MetricsService> {
        &self.services.metrics
    }
    #[cfg(any(test, feature = "test-support"))]
    pub fn disable_unstarted_workers_for_test(&self) {
        self.lifecycle.disable_unstarted_workers_for_test();
    }

    pub(crate) fn metrics(&self) -> &Arc<MetricsService> {
        &self.services.metrics
    }

    pub(crate) fn process_metrics(&self) -> &Arc<ProcessMetrics> {
        &self.process_metrics
    }

    pub(crate) fn prometheus_exporter(&self) -> Option<&Arc<PrometheusExporter>> {
        self.prometheus_exporter.as_ref()
    }

    #[cfg(test)]
    pub(crate) fn replace_prometheus_exporter_for_test(
        &mut self,
        exporter: Arc<PrometheusExporter>,
    ) {
        self.prometheus_exporter = Some(exporter);
    }

    pub(crate) fn secret_encryption(&self) -> &Arc<SecretEncryptionService> {
        &self.services.secret_encryption
    }
    pub(crate) fn operations_settings(
        &self,
    ) -> &Arc<crate::service::operations::OperationsSettingsService> {
        &self.services.operations_settings
    }
    pub(crate) fn operations_evaluation(
        &self,
    ) -> &Arc<crate::service::operations::OperationsEvaluationService> {
        &self.services.operations_evaluation
    }
    pub(crate) fn operations_events(
        &self,
    ) -> &Arc<crate::service::operations::OperationsEventsService> {
        &self.services.operations_events
    }
    pub(crate) fn operations_webhook(&self) -> &Arc<crate::service::operations::WebhookTransport> {
        &self.services.operations_webhook
    }
    pub(crate) fn operations_delivery(
        &self,
    ) -> &Arc<crate::service::operations::OperationsDeliveryService> {
        &self.services.operations_delivery
    }
    pub(crate) fn operations_smtp(&self) -> &Arc<crate::service::operations::SmtpTransport> {
        &self.services.operations_smtp
    }
    pub(crate) fn sensitive_content(&self) -> &Arc<SensitiveContentService> {
        &self.services.sensitive_content
    }

    pub(crate) fn provider_balance(&self) -> &Arc<ProviderBalanceService> {
        &self.services.provider_balance
    }

    pub(crate) fn account_balance(&self) -> &Arc<AccountBalanceService> {
        &self.services.account_balance
    }

    pub(crate) fn model_diagnostics(&self) -> &Arc<ModelDiagnosticsRuntime> {
        &self.services.model_diagnostics
    }

    pub(crate) fn runtime_backend_status(&self) -> &Arc<RuntimeStateBackendStatus> {
        &self.runtime.backend_status
    }

    pub(crate) fn runtime_backend_health(&self) -> &Arc<RuntimeStateBackendHealth> {
        &self.runtime.backend_health
    }

    pub(crate) fn manager_auth_browser_origin(&self) -> Option<&str> {
        self.settings.manager_auth_browser_origin.as_deref()
    }

    #[cfg(test)]
    pub(crate) fn base_path(&self) -> &str {
        "/ai"
    }

    pub(crate) const fn max_body_size(&self) -> usize {
        self.settings.max_body_size
    }

    pub(crate) fn image_generation_admission(&self) -> &Arc<ImageGenerationAdmission> {
        &self.settings.image_generation_admission
    }

    pub(crate) fn image_sse_response(&self) -> &crate::config::SseResponseConfig {
        &self.settings.image_sse_response
    }

    pub(crate) fn artifact_writer(&self) -> &Arc<ArtifactWriter> {
        &self.persistence.artifact_writer
    }

    pub(crate) fn artifact_reader(&self) -> &Arc<ArtifactReader> {
        &self.persistence.artifact_reader
    }

    pub(crate) fn artifact_reconciler(&self) -> &Arc<ArtifactReconciler> {
        &self.persistence.artifact_reconciler
    }

    pub(crate) const fn artifact_shutdown_timeout(&self) -> Duration {
        self.persistence.artifact_shutdown_timeout
    }

    pub(crate) fn timezone(&self) -> Option<&str> {
        self.settings.timezone.as_deref()
    }

    pub(crate) const fn cost_analysis_timezone(&self) -> CostAnalysisTimezone {
        self.settings.cost_analysis_timezone
    }

    #[cfg(test)]
    pub(crate) fn test_persisted_sink(&self) -> &Arc<TestRequestRecordPersistedSinkHub> {
        &self.test.persisted_sink
    }

    #[cfg(test)]
    pub(crate) fn request_artifact_config(&self) -> &RequestArtifactConfig {
        &self.test.request_artifact_config
    }

    #[cfg(test)]
    pub(crate) fn artifact_backend(&self) -> &Arc<ArtifactObjectBackend> {
        &self.test.artifact_backend
    }

    #[cfg(test)]
    pub(crate) fn worker_count(&self) -> usize {
        self.lifecycle.worker_count()
    }

    #[cfg(test)]
    pub(crate) fn with_metrics_config_for_test(
        mut self,
        config: crate::config::MetricsConfig,
    ) -> Self {
        self.services.metrics = Arc::new(MetricsService::new_with_query_read(
            Arc::clone(&self.persistence.database),
            config,
            crate::config::QueryReadConfig::default(),
        ));
        self
    }

    #[cfg(test)]
    pub(crate) fn with_runtime_backend_operator_for_test(
        mut self,
        status: RuntimeStateBackendStatus,
        health: RuntimeStateBackendHealth,
    ) -> Self {
        self.runtime.backend_status = Arc::new(status);
        self.runtime.backend_health = Arc::new(health);
        self.lifecycle = Arc::new(AppLifecycle::new(
            Default::default(),
            crate::config::ShutdownConfig::default(),
        ));
        self
    }

    #[cfg(test)]
    pub(crate) fn admin_mut_for_test(&mut self) -> &mut Arc<AdminServices> {
        &mut self.services.admin
    }

    #[cfg(test)]
    pub(crate) fn secret_encryption_mut_for_test(&mut self) -> &mut Arc<SecretEncryptionService> {
        &mut self.services.secret_encryption
    }

    #[cfg(test)]
    pub(crate) fn infra_mut_for_test(&mut self) -> &mut Arc<AppInfra> {
        &mut self.services.infra
    }

    #[cfg(test)]
    pub(crate) fn evidence_writer_mut_for_test(&mut self) -> &mut Arc<EvidenceWriter> {
        &mut self.persistence.evidence_writer
    }

    #[cfg(test)]
    pub(crate) fn evidence_finalizer_mut_for_test(&mut self) -> &mut Arc<EvidenceFinalizer> {
        &mut self.persistence.evidence_finalizer
    }

    #[cfg(test)]
    pub(crate) fn api_key_governance_mut_for_test(&mut self) -> &mut Arc<ApiKeyGovernanceService> {
        &mut self.runtime.api_key_governance
    }

    pub async fn flush_request_records(&self) {
        self.evidence_finalizer().flush().await;
        let _ = self.evidence_writer().flush().await;
    }

    pub async fn shutdown_persistence(&self) -> Duration {
        self.lifecycle.shutdown(self).await.remaining_budget
    }

    pub async fn runtime_state_backend_operator_status(&self) -> RuntimeStateBackendOperatorStatus {
        let checked_at = Utc::now().timestamp_millis();
        let runtime_read_error = self.runtime_backend_health().check().await;
        if let Some(_error) = runtime_read_error.as_deref() {
            crate::warn_event!(
                "runtime_state.health_check_failed",
                component = "runtime_state_backend",
                backend = self.runtime_backend_status().effective_backend.as_str(),
            );
        }
        let catalog_status = self.catalog().backend_status();

        self.runtime_backend_status().to_operator_status(
            catalog_status.configured_backend,
            catalog_status.effective_backend,
            catalog_status.fallback_reason,
            runtime_read_error,
            checked_at,
        )
    }

    pub async fn start_background_workers(self: &Arc<Self>) -> Result<(), TaskStartupError> {
        match self.lifecycle.start(self).await {
            Ok(()) => Ok(()),
            Err(error) => {
                self.lifecycle.begin_startup_failure(error);
                Err(match error {
                    LifecycleStartupError::RegistrationInvariant => {
                        TaskStartupError::RegistrationInvariant
                    }
                    LifecycleStartupError::CriticalTask(_) => TaskStartupError::CriticalTask,
                })
            }
        }
    }

    pub async fn select_shutdown_outcome<F>(&self, external_signal: F) -> ServeOutcome
    where
        F: Future<Output = ()>,
    {
        serve_outcome(self.lifecycle.select_shutdown_cause(external_signal).await)
    }

    pub fn notify_external_shutdown(&self) -> ServeOutcome {
        let cause = self.lifecycle.begin_shutdown(ShutdownCause::ExternalSignal);
        if self.lifecycle.lifecycle_snapshot().phase == ShutdownPhase::Draining {
            self.lifecycle
                .advance_shutdown_phase(ShutdownPhase::RequestGrace)
                .expect("external shutdown must advance DRAINING to REQUEST_GRACE");
        }
        serve_outcome(cause)
    }

    #[cfg(test)]
    pub(crate) async fn tick_manager_session_cleanup(&self) -> Option<usize> {
        self.lifecycle.tick_manager_session_cleanup(self).await
    }
}

fn serve_outcome(cause: ShutdownCause) -> ServeOutcome {
    match cause {
        ShutdownCause::ExternalSignal => ServeOutcome::ExternalShutdown,
        ShutdownCause::CriticalTask(_) => ServeOutcome::CriticalTaskShutdown,
    }
}

pub(crate) fn project_task_supervision_snapshot(
    mut supervision: TaskSupervisionSnapshot,
    evidence: &EvidenceWriterSnapshot,
    artifact: &ArtifactRuntimeSnapshot,
) -> TaskSupervisionSnapshot {
    let task = supervision.task_mut(TaskId::RequestEvidencePersistence);
    task.last_success_at = evidence.last_success_at;
    task.last_failure_at = latest_timestamp(task.last_failure_at, evidence.last_error_at);

    let task = supervision.task_mut(TaskId::RequestArtifactWriter);
    task.last_success_at = artifact.last_success_at;
    task.last_failure_at = latest_timestamp(task.last_failure_at, artifact.last_error_at);
    task.state = artifact_supervision_state(artifact.lifecycle, task.state, task.failure_category);

    supervision.recompute_summary();
    supervision
}

fn latest_timestamp(first: Option<i64>, second: Option<i64>) -> Option<i64> {
    match (first, second) {
        (Some(first), Some(second)) => Some(first.max(second)),
        (first, second) => first.or(second),
    }
}

fn artifact_supervision_state(
    lifecycle: ArtifactRuntimeLifecycle,
    current: TaskState,
    failure_category: Option<TaskFailureCategory>,
) -> TaskState {
    let abnormal_terminal = matches!(
        failure_category,
        Some(
            TaskFailureCategory::UnexpectedReturn
                | TaskFailureCategory::Panic
                | TaskFailureCategory::JoinFailed
        )
    );
    match lifecycle {
        ArtifactRuntimeLifecycle::Starting | ArtifactRuntimeLifecycle::Open => current,
        ArtifactRuntimeLifecycle::Degraded if current == TaskState::Running => TaskState::Degraded,
        ArtifactRuntimeLifecycle::Degraded => current,
        ArtifactRuntimeLifecycle::Draining if !abnormal_terminal => TaskState::Stopping,
        ArtifactRuntimeLifecycle::Draining => current,
        ArtifactRuntimeLifecycle::Closed if !abnormal_terminal => TaskState::Stopped,
        ArtifactRuntimeLifecycle::Closed => current,
    }
}

#[derive(Debug, Error)]
pub enum AppStoreError {
    #[error("Resource not found: {0}")]
    NotFound(String),

    #[error("Resource already exists: {0}")]
    AlreadyExists(String),

    #[error("Database error: {0}")]
    DatabaseError(String),

    #[error("Cache error: {0}")]
    CacheError(String),

    #[error("Lock error: {0}")]
    LockError(String),
}

impl From<CacheError> for AppStoreError {
    fn from(e: CacheError) -> Self {
        match e {
            CacheError::NotFound(msg) => AppStoreError::NotFound(msg),
            CacheError::AlreadyExists(msg) => AppStoreError::AlreadyExists(msg),
            _ => AppStoreError::CacheError(e.to_string()),
        }
    }
}

pub async fn create_app_state(
    database: Arc<DatabaseRuntime>,
    id_generator: Arc<IdGenerator>,
) -> Arc<AppState> {
    let app_state = create_configured_app_state(AppState::new(database, id_generator).await).await;
    debug_assert!(Arc::ptr_eq(
        app_state.id_generator(),
        app_state.database().id_generator(),
    ));
    debug_assert!(
        app_state
            .transform_context()
            .shares_id_generator(app_state.id_generator())
    );
    app_state
}

#[cfg(test)]
pub(crate) async fn create_test_app_state(test_database: TestDatabase) -> Arc<AppState> {
    create_configured_app_state(AppState::new_for_test(test_database).await).await
}

/// Frozen pre-User Manager authentication runs against its own Source data;
/// all other application services still use the complete Current schema.
#[cfg(test)]
pub(crate) async fn create_test_app_state_for_historical_manager_auth(
    source: TestDatabase,
) -> Arc<AppState> {
    let current = TestDatabase::new_sqlite_default("historical-auth-current-services.sqlite").await;
    let mut state = AppState::new_for_test(current).await;
    let auth = Arc::new(
        crate::service::admin::auth::ManagerAuthService::new(
            source.runtime(),
            Arc::clone(state.secret_encryption()),
        )
        .await,
    );
    Arc::get_mut(state.admin_mut_for_test())
        .unwrap()
        .replace_historical_auth_for_test(source, auth);
    create_configured_app_state(state).await
}

#[cfg(test)]
pub(crate) async fn create_test_app_state_with_artifact_workers(
    test_database: TestDatabase,
    worker_concurrency: usize,
) -> Arc<AppState> {
    let app_state = crate::service::bootstrap::TestAppStateBuilder::new(test_database)
        .request_artifact_worker_concurrency(worker_concurrency)
        .build()
        .await;
    create_configured_app_state(app_state).await
}

#[cfg(test)]
pub(crate) async fn create_test_app_state_with_secret_encryption_key(
    test_database: TestDatabase,
    encryption_key: &str,
) -> Arc<AppState> {
    let secret_encryption = serde_yaml::from_str(&format!(
        "downstream_mode: recoverable\nencryption_key: '{encryption_key}'\n"
    ))
    .expect("test secret encryption config should parse");
    let app_state = crate::service::bootstrap::TestAppStateBuilder::new(test_database)
        .secret_encryption_config(secret_encryption)
        .build()
        .await;
    create_configured_app_state(app_state).await
}

async fn create_configured_app_state(app_state: AppState) -> Arc<AppState> {
    let app_state = Arc::new(app_state);
    app_state.catalog().clear_cache().await;
    app_state.catalog().reload().await;
    app_state
}

pub type StateRouter = Router<Arc<AppState>>;

pub fn create_state_router() -> StateRouter {
    Router::<Arc<AppState>>::new()
}

#[cfg(test)]
mod tests;
