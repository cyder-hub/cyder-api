use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use axum::Router;
use chrono::Utc;
use thiserror::Error;
use tokio_util::sync::CancellationToken;

#[cfg(not(test))]
use crate::config::CONFIG_PATHS;
#[cfg(test)]
use crate::config::RequestArtifactConfig;
use crate::config::{CONFIG, RequestArtifactBackendConfig};
use crate::database::request_record::RequestRecordRepository;
use crate::database::runtime::DatabaseRuntime;
use crate::service::artifact::local::{
    LocalArtifactRoot, LocalArtifactRootError, LocalArtifactRootPolicy,
};
use crate::service::artifact::{
    ArtifactObjectBackend, ArtifactObjectBackendInitializationError, ArtifactReader,
    ArtifactReconciler, ArtifactReconcilerError, ArtifactS3Client, ArtifactS3ClientOptions,
    ArtifactS3ClientOptionsError, ArtifactS3ClientOptionsInput, ArtifactS3Secret,
    ArtifactS3StartupError, ArtifactWriter,
};
use crate::service::cache::CacheError;
use crate::service::cost_analysis::{
    CostAnalysisService, CostAnalysisTimezone, CostAnalysisTimezoneError,
};
use crate::service::credit_replenishment::CreditReplenishmentService;
use crate::service::fx_rate::FxRateService;
use crate::service::metrics::MetricsService;
#[cfg(test)]
use crate::service::request_evidence::TestRequestRecordPersistedSinkHub;
use crate::service::request_evidence::{
    EvidenceFinalizer, EvidenceWriter, RequestRecordPersistedSink, RequestRecordPersistedSinkFanout,
};
use crate::service::secret_encryption::SecretEncryptionService;

#[cfg(test)]
use crate::database::test_support::TestDatabase;

use super::admin::AdminServices;
use super::catalog::CatalogService;
use super::infra::AppInfra;
use super::runtime::{
    ApiKeyGovernanceService, CreditRuntimeService, ProviderKeySelector, RuntimeStateBackendBundle,
    RuntimeStateBackendError, RuntimeStateBackendHealth, RuntimeStateBackendOperatorStatus,
    RuntimeStateBackendStatus,
};

#[derive(Debug, Error)]
enum AppStateInitializationError {
    #[error("runtime state backend initialization failed")]
    RuntimeState(#[from] RuntimeStateBackendError),
    #[error("Local Artifact Root initialization failed")]
    LocalArtifactRoot(#[from] LocalArtifactRootError),
    #[error("Local Artifact reconciler initialization failed")]
    ArtifactReconciler(#[from] ArtifactReconcilerError),
    #[error("Artifact S3 configuration is invalid")]
    ArtifactS3Config(#[from] ArtifactS3ClientOptionsError),
    #[error("Artifact S3 startup gate failed")]
    ArtifactS3Startup(#[from] ArtifactS3StartupError),
    #[error("Artifact backend initialization failed")]
    ArtifactBackend(#[from] ArtifactObjectBackendInitializationError),
    #[error("database contains request Artifact rows for a different backend")]
    ArtifactBackendMismatch,
    #[error("request Artifact backend consistency query failed")]
    ArtifactBackendConsistency,
    #[error("resolved data directory is unavailable")]
    DataDirectoryUnavailable,
    #[error("configured Cost Analysis timezone is invalid")]
    CostAnalysisTimezone(#[from] CostAnalysisTimezoneError),
}

pub(crate) struct PersistenceWorkers {
    cancellation: CancellationToken,
    handles: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    started: AtomicBool,
}

impl PersistenceWorkers {
    fn new() -> Self {
        Self {
            cancellation: CancellationToken::new(),
            handles: Mutex::new(Vec::new()),
            started: AtomicBool::new(false),
        }
    }

    fn start_once(&self) -> bool {
        self.started
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    fn cancellation(&self) -> CancellationToken {
        self.cancellation.clone()
    }

    fn push(&self, handle: tokio::task::JoinHandle<()>) {
        self.handles
            .lock()
            .expect("persistence worker handle mutex should not be poisoned")
            .push(handle);
    }

    async fn stop_and_join(&self, overdue_after: Duration) {
        self.cancellation.cancel();
        let handles = std::mem::take(
            &mut *self
                .handles
                .lock()
                .expect("persistence worker handle mutex should not be poisoned"),
        );
        if handles.is_empty() {
            return;
        }
        let task_count = handles.len();
        let join = async move {
            for handle in handles {
                if let Err(error) = handle.await {
                    crate::error_event!(
                        "persistence.worker_join_failed",
                        error = error.to_string(),
                    );
                }
            }
        };
        tokio::pin!(join);
        let overdue = tokio::time::sleep(overdue_after);
        tokio::pin!(overdue);
        tokio::select! {
            () = &mut join => {}
            () = &mut overdue => {
                crate::warn_event!(
                    "persistence.worker_drain_overdue",
                    worker_count = task_count,
                    operation_deadline_ms = overdue_after.as_millis(),
                );
                join.await;
            }
        }
    }

    #[cfg(test)]
    fn handle_count(&self) -> usize {
        self.handles
            .lock()
            .expect("persistence worker handle mutex should not be poisoned")
            .len()
    }
}

#[derive(Clone)]
pub struct AppState {
    pub database: Arc<DatabaseRuntime>,
    pub infra: Arc<AppInfra>,
    pub(crate) evidence_writer: Arc<EvidenceWriter>,
    pub(crate) evidence_finalizer: Arc<EvidenceFinalizer>,
    #[cfg(test)]
    pub(crate) test_persisted_sink: Arc<TestRequestRecordPersistedSinkHub>,
    pub catalog: Arc<CatalogService>,
    pub fx_rate: Arc<FxRateService>,
    pub credit_replenishment: Arc<CreditReplenishmentService>,
    pub credit_runtime: Arc<CreditRuntimeService>,
    pub admin: Arc<AdminServices>,
    pub provider_key_selector: Arc<ProviderKeySelector>,
    pub api_key_governance: Arc<ApiKeyGovernanceService>,
    pub metrics: Arc<MetricsService>,
    pub(crate) cost_analysis: Arc<CostAnalysisService>,
    pub runtime_backend_status: Arc<RuntimeStateBackendStatus>,
    pub runtime_backend_health: Arc<RuntimeStateBackendHealth>,
    pub secret_encryption: Arc<SecretEncryptionService>,
    pub manager_auth_browser_origin: Option<String>,
    pub base_path: String,
    pub max_body_size: usize,
    #[cfg(test)]
    pub(crate) request_artifact_config: RequestArtifactConfig,
    #[cfg(test)]
    pub(crate) artifact_backend: Arc<ArtifactObjectBackend>,
    pub(crate) artifact_shutdown_timeout: Duration,
    pub(crate) artifact_writer: Arc<ArtifactWriter>,
    pub(crate) artifact_reader: Arc<ArtifactReader>,
    pub(crate) artifact_reconciler: Arc<ArtifactReconciler>,
    pub timezone: Option<String>,
    pub cost_analysis_timezone: CostAnalysisTimezone,
    pub(crate) persistence_workers: Arc<PersistenceWorkers>,
    #[cfg(test)]
    pub(crate) fx_worker_enabled_for_test: bool,
    #[cfg(test)]
    pub(crate) credit_replenishment_worker_enabled_for_test: bool,
    #[cfg(test)]
    pub(crate) credit_runtime_worker_enabled_for_test: bool,
    #[cfg(test)]
    pub(crate) _test_database: Option<TestDatabase>,
    #[cfg(test)]
    pub(crate) _test_artifact_temp_dir: Arc<tempfile::TempDir>,
}

impl AppState {
    #[cfg(not(test))]
    pub async fn new(database: Arc<DatabaseRuntime>) -> Self {
        Self::try_new_with_database(database)
            .await
            .expect("failed to initialize app state")
    }

    #[cfg(test)]
    pub async fn new(database: Arc<DatabaseRuntime>) -> Self {
        Self::try_new_with_database(database, None, None)
            .await
            .expect("failed to initialize app state")
    }

    #[cfg(test)]
    pub(crate) async fn new_for_test(test_database: TestDatabase) -> Self {
        let database = test_database.runtime();
        Self::try_new_with_database(database, Some(test_database), None)
            .await
            .expect("failed to initialize test app state")
    }

    #[cfg(test)]
    pub(crate) async fn new_for_test_with_runtime_backend(
        test_database: TestDatabase,
        runtime_backend: RuntimeStateBackendBundle,
    ) -> Self {
        let database = test_database.runtime();
        Self::try_new_with_database(database, Some(test_database), Some(runtime_backend))
            .await
            .expect("failed to initialize test app state with runtime backend")
    }

    async fn try_new_with_database(
        database: Arc<DatabaseRuntime>,
        #[cfg(test)] test_database: Option<TestDatabase>,
        #[cfg(test)] runtime_backend_override: Option<RuntimeStateBackendBundle>,
    ) -> Result<Self, AppStateInitializationError> {
        #[cfg(test)]
        let force_memory_cache = test_database.is_some();
        #[cfg(not(test))]
        let force_memory_cache = false;
        let force_memory_runtime_state = force_memory_cache;
        let config = CONFIG.clone();
        #[cfg(test)]
        let mut config = {
            let mut config = config;
            if test_database.is_some() {
                config.manager_auth.browser_origin = Some("http://127.0.0.1:29528".to_string());
            }
            config
        };

        #[cfg(test)]
        let test_artifact_temp_dir = Arc::new(
            tempfile::tempdir().expect("test Local Artifact Root directory should create"),
        );
        #[cfg(test)]
        {
            config
                .request_artifact
                .local_backend_mut()
                .expect("test Artifact backend must be Local")
                .root = Some(test_artifact_temp_dir.path().join("artifacts"));
        }
        let cost_analysis_timezone =
            CostAnalysisTimezone::from_server_config(config.timezone.as_deref())?;
        let artifact_backend = match &config.request_artifact.backend {
            RequestArtifactBackendConfig::Local(local) => {
                let local_root_path = local
                    .root
                    .clone()
                    .ok_or(AppStateInitializationError::DataDirectoryUnavailable)?;
                #[cfg(test)]
                let local_root_policy = LocalArtifactRootPolicy::new(
                    local_root_path,
                    test_artifact_temp_dir.path().join("data"),
                    test_artifact_temp_dir.path().join("config"),
                    test_artifact_temp_dir.path().join("db"),
                    test_artifact_temp_dir.path().join("repo"),
                    Some(test_artifact_temp_dir.path().join("home")),
                );
                #[cfg(not(test))]
                let local_root_policy = LocalArtifactRootPolicy::for_current_process(
                    local_root_path,
                    CONFIG_PATHS
                        .persistence
                        .data_dir
                        .clone()
                        .ok_or(AppStateInitializationError::DataDirectoryUnavailable)?,
                    CONFIG_PATHS.persistence.config_dir.clone(),
                    CONFIG_PATHS.persistence.db_dir.clone(),
                );
                let local_artifact_root =
                    Arc::new(LocalArtifactRoot::bootstrap(&local_root_policy)?);
                Arc::new(ArtifactObjectBackend::local(local_artifact_root))
            }
            RequestArtifactBackendConfig::S3(s3) => {
                let options = ArtifactS3ClientOptions::try_new(ArtifactS3ClientOptionsInput {
                    endpoint_url: s3.endpoint_url.expose().to_string(),
                    region: s3.region.expose().to_string(),
                    bucket: s3.bucket.expose().to_string(),
                    key_prefix: s3
                        .key_prefix
                        .as_ref()
                        .map_or_else(String::new, |prefix| prefix.expose().to_string()),
                    access_key_id: ArtifactS3Secret::new(s3.access_key_id.expose()),
                    secret_access_key: ArtifactS3Secret::new(s3.secret_access_key.expose()),
                    connect_timeout_seconds: s3.connect_timeout_seconds,
                    operation_attempt_timeout_seconds: s3.operation_attempt_timeout_seconds,
                    operation_timeout_seconds: s3.operation_timeout_seconds,
                    stream_idle_timeout_seconds: s3.stream_idle_timeout_seconds,
                    completion_timeout_seconds: config.request_artifact.completion_timeout_seconds,
                })?;
                let client = Arc::new(ArtifactS3Client::new(options));
                let startup = client.startup_gate().await?;
                Arc::new(ArtifactObjectBackend::s3(
                    client,
                    usize::try_from(startup.namespace.unknown_objects).unwrap_or(usize::MAX),
                )?)
            }
        };
        if RequestRecordRepository::artifact_backend_mismatch_exists(
            &database,
            artifact_backend.storage_backend(),
        )
        .await
        .map_err(|_| AppStateInitializationError::ArtifactBackendConsistency)?
        {
            return Err(AppStateInitializationError::ArtifactBackendMismatch);
        }
        let artifact_writer = Arc::new(
            ArtifactWriter::start(
                Arc::clone(&artifact_backend),
                config.request_artifact.clone(),
            )
            .await,
        );
        let artifact_reader = Arc::new(ArtifactReader::new(
            Arc::clone(&database),
            Arc::clone(&artifact_writer),
            Arc::clone(&artifact_backend),
        ));
        let artifact_reconciler = Arc::new(ArtifactReconciler::new(
            Arc::clone(&database),
            Arc::clone(&artifact_writer),
            Arc::clone(&artifact_backend),
            &config.request_artifact,
        )?);

        #[cfg(test)]
        let runtime_backend = match runtime_backend_override {
            Some(runtime_backend) => runtime_backend,
            None => {
                RuntimeStateBackendBundle::from_config(
                    &config,
                    force_memory_runtime_state,
                    Arc::clone(&database),
                )
                .await?
            }
        };
        #[cfg(not(test))]
        let runtime_backend = RuntimeStateBackendBundle::from_config(
            &config,
            force_memory_runtime_state,
            Arc::clone(&database),
        )
        .await?;
        let metrics = Arc::new(MetricsService::new(
            Arc::clone(&database),
            config.metrics.clone(),
        ));
        let cost_analysis = Arc::new(CostAnalysisService::new(
            Arc::clone(&database),
            config.cost_analysis.clone(),
        ));
        let credit_runtime_sink: Arc<dyn RequestRecordPersistedSink> =
            runtime_backend.credit_runtime.clone();
        let governance_sink: Arc<dyn RequestRecordPersistedSink> =
            runtime_backend.api_key_governance.clone();
        let metrics_sink: Arc<dyn RequestRecordPersistedSink> = metrics.clone();
        let cost_analysis_sink: Arc<dyn RequestRecordPersistedSink> = cost_analysis.clone();
        let persisted_sink: Arc<dyn RequestRecordPersistedSink> =
            Arc::new(RequestRecordPersistedSinkFanout::new(vec![
                credit_runtime_sink,
                governance_sink,
                metrics_sink,
                cost_analysis_sink,
            ]));
        #[cfg(test)]
        let test_persisted_sink = Arc::new(TestRequestRecordPersistedSinkHub::new(persisted_sink));
        #[cfg(test)]
        let writer_sink: Arc<dyn RequestRecordPersistedSink> = test_persisted_sink.clone();
        #[cfg(not(test))]
        let writer_sink = persisted_sink;
        let evidence_writer = Arc::new(EvidenceWriter::with_config_and_sink(
            Arc::clone(&database),
            config.evidence_writer.clone(),
            writer_sink,
        ));
        let evidence_finalizer = Arc::new(EvidenceFinalizer::new(
            Arc::clone(&evidence_writer),
            evidence_finalization_capacity(&config),
        ));
        let infra = Arc::new(
            AppInfra::new_with_config(
                config.outbound_http.clone(),
                config.proxy_request.clone(),
                config.proxy.as_ref().map(|proxy| proxy.expose().to_owned()),
            )
            .await,
        );

        let catalog =
            Arc::new(CatalogService::new(Arc::clone(&database), force_memory_cache).await);
        let secret_encryption = Arc::new(SecretEncryptionService::from_config(
            &config.secret_encryption,
        ));
        let fx_rate = Arc::new(FxRateService::new(
            Arc::clone(&database),
            infra
                .auxiliary_client(false)
                .await
                .expect("the direct auxiliary HTTP client must always be configured"),
        ));
        let credit_replenishment = Arc::new(CreditReplenishmentService::new_with_credit_runtime(
            Arc::clone(&database),
            cost_analysis_timezone.timezone(),
            Arc::clone(&runtime_backend.credit_runtime),
        ));
        let admin = Arc::new(
            AdminServices::new_with_credit_runtime(
                Arc::clone(&catalog),
                Arc::clone(&secret_encryption),
                Arc::clone(&fx_rate),
                cost_analysis_timezone,
                Arc::clone(&runtime_backend.credit_runtime),
            )
            .await,
        );
        let provider_key_selector = ProviderKeySelector::new(
            Arc::clone(&catalog),
            Arc::clone(&runtime_backend.provider_key_cursor_store),
        )
        .await;

        Ok(Self {
            database,
            infra,
            evidence_writer,
            evidence_finalizer,
            #[cfg(test)]
            test_persisted_sink,
            catalog,
            fx_rate,
            credit_replenishment,
            credit_runtime: Arc::clone(&runtime_backend.credit_runtime),
            admin,
            provider_key_selector,
            api_key_governance: Arc::clone(&runtime_backend.api_key_governance),
            metrics,
            cost_analysis,
            runtime_backend_status: Arc::new(runtime_backend.status),
            runtime_backend_health: Arc::new(runtime_backend.health),
            secret_encryption,
            manager_auth_browser_origin: config.manager_auth.browser_origin.clone(),
            base_path: config.base_path.clone(),
            max_body_size: config.max_body_size,
            #[cfg(test)]
            request_artifact_config: config.request_artifact.clone(),
            #[cfg(test)]
            artifact_backend,
            artifact_shutdown_timeout: config.request_artifact.shutdown_drain_timeout(),
            artifact_writer,
            artifact_reader,
            artifact_reconciler,
            timezone: config.timezone.clone(),
            cost_analysis_timezone,
            persistence_workers: Arc::new(PersistenceWorkers::new()),
            #[cfg(test)]
            fx_worker_enabled_for_test: false,
            #[cfg(test)]
            credit_replenishment_worker_enabled_for_test: false,
            #[cfg(test)]
            credit_runtime_worker_enabled_for_test: false,
            #[cfg(test)]
            _test_database: test_database,
            #[cfg(test)]
            _test_artifact_temp_dir: test_artifact_temp_dir,
        })
    }

    pub async fn flush_request_records(&self) {
        self.evidence_finalizer.flush().await;
        let _ = self.evidence_writer.flush().await;
    }

    pub async fn shutdown_persistence(&self) {
        crate::info_event!(
            "persistence.shutdown_phase_started",
            phase = "periodic_workers",
        );
        self.persistence_workers
            .stop_and_join(self.database.operation_deadline())
            .await;
        crate::info_event!(
            "persistence.shutdown_phase_completed",
            phase = "periodic_workers",
        );

        crate::info_event!(
            "persistence.shutdown_phase_started",
            phase = "cost_analysis_rebuild",
        );
        self.cost_analysis.cancel_rebuild_tasks().await;
        crate::info_event!(
            "persistence.shutdown_phase_completed",
            phase = "cost_analysis_rebuild",
        );

        crate::info_event!(
            "persistence.shutdown_phase_started",
            phase = "request_cleanup",
        );
        self.infra
            .drain_request_cleanup_tasks(self.database.operation_deadline())
            .await;
        crate::info_event!(
            "persistence.shutdown_phase_completed",
            phase = "request_cleanup",
        );

        let artifact_shutdown_deadline =
            tokio::time::Instant::now() + self.artifact_shutdown_timeout;
        crate::info_event!(
            "persistence.shutdown_phase_started",
            phase = "request_artifact_reconciler",
        );
        self.artifact_reconciler
            .shutdown_until(artifact_shutdown_deadline)
            .await;
        crate::info_event!(
            "persistence.shutdown_phase_completed",
            phase = "request_artifact_reconciler",
        );

        crate::info_event!(
            "persistence.shutdown_phase_started",
            phase = "request_artifact_drain",
        );
        self.artifact_writer
            .close_and_drain_until(artifact_shutdown_deadline)
            .await;
        crate::info_event!(
            "persistence.shutdown_phase_completed",
            phase = "request_artifact_drain",
        );

        crate::info_event!(
            "persistence.shutdown_phase_started",
            phase = "request_evidence_finalization",
        );
        self.evidence_finalizer.close_and_drain().await;
        crate::info_event!(
            "persistence.shutdown_phase_completed",
            phase = "request_evidence_finalization",
        );

        crate::info_event!(
            "persistence.shutdown_phase_started",
            phase = "request_record_drain",
        );
        self.evidence_writer.close_and_drain().await;
        crate::info_event!(
            "persistence.shutdown_phase_completed",
            phase = "request_record_drain",
        );

        crate::info_event!(
            "persistence.shutdown_phase_started",
            phase = "database_runtime",
        );
        self.database.close_and_drain().await;
        crate::info_event!(
            "persistence.shutdown_phase_completed",
            phase = "database_runtime",
        );
    }

    pub async fn runtime_state_backend_operator_status(&self) -> RuntimeStateBackendOperatorStatus {
        let checked_at = Utc::now().timestamp_millis();
        let runtime_read_error = self.runtime_backend_health.check().await;
        if let Some(error) = runtime_read_error.as_deref() {
            crate::warn_event!(
                "runtime_state.health_check_failed",
                component = "runtime_state_backend",
                backend = self.runtime_backend_status.effective_backend.as_str(),
                error = error,
            );
        }
        let catalog_status = self.catalog.backend_status();

        self.runtime_backend_status.to_operator_status(
            catalog_status.configured_backend,
            catalog_status.effective_backend,
            catalog_status.fallback_reason,
            runtime_read_error,
            checked_at,
        )
    }

    pub fn start_background_workers(self: &Arc<Self>) {
        if !self.persistence_workers.start_once() {
            return;
        }
        self.artifact_reconciler.start();
        self.spawn_api_key_governance_reconciliation_worker();
        self.spawn_metrics_reconciliation_worker();
        self.spawn_cost_analysis_reconciliation_worker();
        self.spawn_manager_session_cleanup_worker();
        #[cfg(not(test))]
        self.spawn_fx_rate_worker();
        #[cfg(test)]
        if self.fx_worker_enabled_for_test {
            self.spawn_fx_rate_worker();
        }
        #[cfg(not(test))]
        self.spawn_credit_replenishment_worker();
        #[cfg(test)]
        if self.credit_replenishment_worker_enabled_for_test {
            self.spawn_credit_replenishment_worker();
        }
        #[cfg(not(test))]
        self.spawn_credit_runtime_reconciliation_worker();
        #[cfg(test)]
        if self.credit_runtime_worker_enabled_for_test {
            self.spawn_credit_runtime_reconciliation_worker();
        }
    }

    fn spawn_fx_rate_worker(self: &Arc<Self>) {
        let service = Arc::clone(&self.fx_rate);
        let timezone = self.cost_analysis_timezone;
        let cancellation = self.persistence_workers.cancellation();
        let handle = self.infra.spawn_background_task(async move {
            super::fx_rate::worker::run_fx_rate_worker(service, timezone, cancellation).await;
        });
        self.persistence_workers.push(handle);
    }

    fn spawn_credit_replenishment_worker(self: &Arc<Self>) {
        let service = Arc::clone(&self.credit_replenishment);
        let cancellation = self.persistence_workers.cancellation();
        let handle = self.infra.spawn_background_task(async move {
            super::credit_replenishment::run_credit_replenishment_worker(service, cancellation)
                .await;
        });
        self.persistence_workers.push(handle);
    }

    fn spawn_credit_runtime_reconciliation_worker(self: &Arc<Self>) {
        let service = Arc::clone(&self.credit_runtime);
        let cancellation = self.persistence_workers.cancellation();
        let handle = self.infra.spawn_background_task(async move {
            super::runtime::credit::run_credit_runtime_reconciliation_worker(service, cancellation)
                .await;
        });
        self.persistence_workers.push(handle);
    }

    fn spawn_api_key_governance_reconciliation_worker(self: &Arc<Self>) {
        let app_state = Arc::clone(self);
        let interval_seconds = app_state
            .metrics
            .config()
            .reconciliation_worker_interval_seconds
            .max(1);
        let cancellation = self.persistence_workers.cancellation();
        let handle = self.infra.spawn_background_task(async move {
            let mut interval =
                tokio::time::interval(std::time::Duration::from_secs(interval_seconds));
            loop {
                tokio::select! {
                    biased;
                    () = cancellation.cancelled() => break,
                    _ = interval.tick() => {}
                }
                match app_state
                    .api_key_governance
                    .reconcile_current_rollups()
                    .await
                {
                    Ok(reconciled) if reconciled > 0 => crate::debug_event!(
                        "api_key_governance.rollup_reconciliation_completed",
                        reconciled_api_keys = reconciled,
                    ),
                    Ok(_) => {}
                    Err(error) => crate::warn_event!(
                        "api_key_governance.rollup_reconciliation_failed",
                        error = error,
                    ),
                }
            }
        });
        self.persistence_workers.push(handle);
    }

    fn spawn_metrics_reconciliation_worker(self: &Arc<Self>) {
        if !self.metrics.config().enabled {
            return;
        }
        let app_state = Arc::clone(self);
        let interval_seconds = app_state
            .metrics
            .config()
            .reconciliation_worker_interval_seconds
            .max(1);
        let cancellation = self.persistence_workers.cancellation();
        let handle = self.infra.spawn_background_task(async move {
            let mut interval =
                tokio::time::interval(std::time::Duration::from_secs(interval_seconds));
            loop {
                tokio::select! {
                    biased;
                    () = cancellation.cancelled() => break,
                    _ = interval.tick() => {}
                }
                let result = app_state.metrics.tick_reconciliation_worker().await;
                if result.failed > 0 {
                    crate::warn_event!(
                        "metrics.reconciliation_worker_tick_degraded",
                        processed = result.processed,
                        skipped = result.skipped,
                        failed = result.failed
                    );
                } else if result.processed > 0 || result.skipped > 0 {
                    crate::debug_event!(
                        "metrics.reconciliation_worker_tick_completed",
                        processed = result.processed,
                        skipped = result.skipped
                    );
                }
            }
        });
        self.persistence_workers.push(handle);
    }

    fn spawn_cost_analysis_reconciliation_worker(self: &Arc<Self>) {
        let app_state = Arc::clone(self);
        let interval = app_state
            .cost_analysis
            .config()
            .reconciliation_worker_interval();
        let cancellation = self.persistence_workers.cancellation();
        let handle = self.infra.spawn_background_task(async move {
            let mut interval = tokio::time::interval(interval);
            let mut previous_tick_failed = false;
            loop {
                tokio::select! {
                    biased;
                    () = cancellation.cancelled() => break,
                    _ = interval.tick() => {}
                }
                match app_state.cost_analysis.tick_reconciliation_worker().await {
                    Ok(result) => {
                        let counts = result.counts;
                        if counts.failed > 0 {
                            crate::warn_event!(
                                "cost_analysis.reconciliation_worker_tick_degraded",
                                pending = counts.pending,
                                repaired = counts.repaired,
                                failed = counts.failed,
                            );
                            previous_tick_failed = true;
                        } else if counts.pending > 0 || counts.repaired > 0 || previous_tick_failed
                        {
                            crate::debug_event!(
                                "cost_analysis.reconciliation_worker_tick_completed",
                                pending = counts.pending,
                                repaired = counts.repaired,
                            );
                            previous_tick_failed = false;
                        }
                    }
                    Err(_) if !previous_tick_failed => {
                        crate::warn_event!(
                            "cost_analysis.reconciliation_worker_tick_failed",
                            error_category = "storage_or_integrity",
                        );
                        previous_tick_failed = true;
                    }
                    Err(_) => {}
                }
            }
        });
        self.persistence_workers.push(handle);
    }

    fn spawn_manager_session_cleanup_worker(self: &Arc<Self>) {
        let app_state = Arc::clone(self);
        let cancellation = self.persistence_workers.cancellation();
        let handle = self.infra.spawn_background_task(async move {
            let period = std::time::Duration::from_secs(60 * 60);
            let mut interval =
                tokio::time::interval_at(tokio::time::Instant::now() + period, period);
            loop {
                tokio::select! {
                    biased;
                    () = cancellation.cancelled() => break,
                    _ = interval.tick() => {}
                }
                app_state.tick_manager_session_cleanup().await;
            }
        });
        self.persistence_workers.push(handle);
    }

    async fn tick_manager_session_cleanup(&self) -> Option<usize> {
        match self.admin.auth.cleanup_expired_instances().await {
            Ok(removed) => {
                if removed > 0 {
                    crate::debug_event!(
                        "manager.auth.session_cleanup_completed",
                        removed_sessions = removed
                    );
                }
                Some(removed)
            }
            Err(_) => {
                crate::warn_event!("manager.auth.session_cleanup_failed", reason = "storage");
                None
            }
        }
    }
}

fn evidence_finalization_capacity(config: &crate::config::FinalConfig) -> usize {
    config
        .request_artifact
        .queue_capacity
        .saturating_add(config.request_artifact.worker_concurrency)
        .saturating_add(config.evidence_writer.queue_capacity)
        .saturating_add(config.evidence_writer.max_admission_waiters)
        .max(1)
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

pub async fn create_app_state(database: Arc<DatabaseRuntime>) -> Arc<AppState> {
    let app_state = create_configured_app_state(AppState::new(database).await).await;
    #[cfg(not(test))]
    app_state.start_background_workers();
    app_state
}

#[cfg(test)]
pub(crate) async fn create_test_app_state(test_database: TestDatabase) -> Arc<AppState> {
    create_configured_app_state(AppState::new_for_test(test_database).await).await
}

async fn create_configured_app_state(app_state: AppState) -> Arc<AppState> {
    let app_state = Arc::new(app_state);
    app_state.catalog.clear_cache().await;
    app_state.catalog.reload().await;
    app_state
}

pub type StateRouter = Router<Arc<AppState>>;

pub fn create_state_router() -> StateRouter {
    Router::<Arc<AppState>>::new()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Duration;

    use super::super::admin::AdminServices;
    use super::{AppState, PersistenceWorkers, evidence_finalization_capacity};
    use crate::config::{CONFIG, MetricsConfig, RedisConfig, RuntimeStateBackendType};
    use crate::database::manager_auth_instance::ManagerAuthInstance;
    use crate::database::request_record::{RequestRecordRepository, success_record_fixture};
    use crate::database::{TestDatabase, runtime::DatabaseRuntime};
    use crate::service::catalog::CatalogService;
    use crate::service::cost_analysis::{
        CostAnalysisFilter, CostAnalysisInterval, CostAnalysisQueryRequest,
        CostAnalysisScopeRequest, CostAnalysisService, CostAnalysisTimeRange, CostAnalysisTimezone,
    };
    use crate::service::credit_replenishment::CreditReplenishmentService;
    use crate::service::fx_rate::FxRateService;
    use crate::service::infra::AppInfra;
    use crate::service::metrics::MetricsService;
    use crate::service::request_evidence::{
        EvidenceEnvelopeV11, EvidenceFinalizer, EvidenceWriter, RequestRecordPersistedSink,
        RequestRecordPersistedSinkFanout, TestRequestRecordPersistedSinkHub,
    };
    use crate::service::runtime::{ProviderKeySelector, RuntimeStateBackendBundle};
    use crate::service::secret_encryption::SecretEncryptionService;
    use bb8::Pool;
    use bb8_redis::RedisConnectionManager;
    use std::sync::Arc;
    use tokio::sync::Semaphore;
    use uuid::Uuid;

    async fn test_app_state() -> AppState {
        let test_db_context = TestDatabase::new_sqlite_default("app-state-unit.sqlite").await;
        let database = test_db_context.runtime();
        let catalog = Arc::new(CatalogService::new(Arc::clone(&database), true).await);
        let mut config = CONFIG.clone();
        let test_artifact_temp_dir = Arc::new(tempfile::tempdir().unwrap());
        config.request_artifact.local_backend_mut().unwrap().root =
            Some(test_artifact_temp_dir.path().join("artifacts"));
        let local_artifact_root = Arc::new(
            crate::service::artifact::local::LocalArtifactRoot::bootstrap(
                &crate::service::artifact::local::LocalArtifactRootPolicy::new(
                    config
                        .request_artifact
                        .local_backend()
                        .and_then(|local| local.root.clone())
                        .unwrap(),
                    test_artifact_temp_dir.path().join("data"),
                    test_artifact_temp_dir.path().join("config"),
                    test_artifact_temp_dir.path().join("db"),
                    test_artifact_temp_dir.path().join("repo"),
                    None,
                ),
            )
            .unwrap(),
        );
        let artifact_backend = Arc::new(crate::service::artifact::ArtifactObjectBackend::local(
            local_artifact_root,
        ));
        let artifact_writer = Arc::new(
            crate::service::artifact::ArtifactWriter::start(
                Arc::clone(&artifact_backend),
                config.request_artifact.clone(),
            )
            .await,
        );
        let artifact_reader = Arc::new(crate::service::artifact::ArtifactReader::new(
            Arc::clone(&database),
            Arc::clone(&artifact_writer),
            Arc::clone(&artifact_backend),
        ));
        let artifact_reconciler = Arc::new(
            crate::service::artifact::ArtifactReconciler::new(
                Arc::clone(&database),
                Arc::clone(&artifact_writer),
                Arc::clone(&artifact_backend),
                &config.request_artifact,
            )
            .unwrap(),
        );
        let secret_encryption = Arc::new(SecretEncryptionService::from_config(
            &config.secret_encryption,
        ));
        let runtime_backend =
            RuntimeStateBackendBundle::from_config(&CONFIG, true, Arc::clone(&database))
                .await
                .expect("test runtime backend should initialize");
        let metrics = Arc::new(MetricsService::new(
            Arc::clone(&database),
            CONFIG.metrics.clone(),
        ));
        let cost_analysis = Arc::new(CostAnalysisService::new(
            Arc::clone(&database),
            CONFIG.cost_analysis.clone(),
        ));
        let credit_runtime_sink: Arc<dyn RequestRecordPersistedSink> =
            runtime_backend.credit_runtime.clone();
        let governance_sink: Arc<dyn RequestRecordPersistedSink> =
            runtime_backend.api_key_governance.clone();
        let metrics_sink: Arc<dyn RequestRecordPersistedSink> = metrics.clone();
        let cost_analysis_sink: Arc<dyn RequestRecordPersistedSink> = cost_analysis.clone();
        let persisted_sink: Arc<dyn RequestRecordPersistedSink> =
            Arc::new(RequestRecordPersistedSinkFanout::new(vec![
                credit_runtime_sink,
                governance_sink,
                metrics_sink,
                cost_analysis_sink,
            ]));
        let test_persisted_sink = Arc::new(TestRequestRecordPersistedSinkHub::new(persisted_sink));
        let writer_sink: Arc<dyn RequestRecordPersistedSink> = test_persisted_sink.clone();
        let evidence_writer = Arc::new(EvidenceWriter::with_config_and_sink(
            Arc::clone(&database),
            config.evidence_writer.clone(),
            writer_sink,
        ));
        let evidence_finalizer = Arc::new(EvidenceFinalizer::new(
            Arc::clone(&evidence_writer),
            evidence_finalization_capacity(&config),
        ));
        let infra = Arc::new(
            AppInfra::new_with_config(
                config.outbound_http.clone(),
                config.proxy_request.clone(),
                config.proxy.as_ref().map(|proxy| proxy.expose().to_owned()),
            )
            .await,
        );
        let fx_rate = Arc::new(FxRateService::new(
            Arc::clone(&database),
            infra
                .auxiliary_client(false)
                .await
                .expect("the direct auxiliary HTTP client must always be configured"),
        ));
        let test_timezone = CostAnalysisTimezone::from_server_config(config.timezone.as_deref())
            .expect("test config timezone must be valid");
        let credit_replenishment = Arc::new(CreditReplenishmentService::new_with_credit_runtime(
            Arc::clone(&database),
            test_timezone.timezone(),
            Arc::clone(&runtime_backend.credit_runtime),
        ));
        let admin = Arc::new(
            AdminServices::new_with_credit_runtime(
                Arc::clone(&catalog),
                Arc::clone(&secret_encryption),
                Arc::clone(&fx_rate),
                test_timezone,
                Arc::clone(&runtime_backend.credit_runtime),
            )
            .await,
        );
        let provider_key_selector = ProviderKeySelector::new(
            Arc::clone(&catalog),
            Arc::clone(&runtime_backend.provider_key_cursor_store),
        )
        .await;

        AppState {
            database,
            infra,
            evidence_writer,
            evidence_finalizer,
            test_persisted_sink,
            catalog,
            fx_rate,
            credit_replenishment,
            credit_runtime: Arc::clone(&runtime_backend.credit_runtime),
            admin,
            provider_key_selector,
            api_key_governance: Arc::clone(&runtime_backend.api_key_governance),
            metrics,
            cost_analysis,
            runtime_backend_status: Arc::new(runtime_backend.status),
            runtime_backend_health: Arc::new(runtime_backend.health),
            secret_encryption,
            manager_auth_browser_origin: config.manager_auth.browser_origin.clone(),
            base_path: config.base_path.clone(),
            max_body_size: config.max_body_size,
            request_artifact_config: config.request_artifact.clone(),
            artifact_backend,
            artifact_shutdown_timeout: config.request_artifact.shutdown_drain_timeout(),
            artifact_writer,
            artifact_reader,
            artifact_reconciler,
            timezone: config.timezone.clone(),
            cost_analysis_timezone: CostAnalysisTimezone::from_server_config(
                config.timezone.as_deref(),
            )
            .expect("test config timezone must be valid"),
            persistence_workers: Arc::new(super::PersistenceWorkers::new()),
            fx_worker_enabled_for_test: false,
            credit_replenishment_worker_enabled_for_test: false,
            credit_runtime_worker_enabled_for_test: false,
            _test_database: Some(test_db_context),
            _test_artifact_temp_dir: test_artifact_temp_dir,
        }
    }

    #[tokio::test]
    async fn app_state_exposes_target_module_handles() {
        let app_state = test_app_state().await;

        assert_eq!(Arc::strong_count(&app_state.infra), 1);
        assert_eq!(Arc::strong_count(&app_state.evidence_writer), 2);
        assert_eq!(Arc::strong_count(&app_state.evidence_finalizer), 1);
        assert!(
            app_state
                .request_artifact_config
                .local_backend()
                .and_then(|local| local.root.as_deref())
                .is_some_and(std::path::Path::is_absolute)
        );
        assert_eq!(app_state.artifact_backend.unknown_root_entries(), 0);
        assert!(matches!(
            app_state.artifact_writer.runtime_snapshot().lifecycle,
            crate::service::artifact::ArtifactRuntimeLifecycle::Open
                | crate::service::artifact::ArtifactRuntimeLifecycle::Degraded
        ));
        assert_eq!(Arc::strong_count(&app_state.artifact_reader), 1);
        assert_eq!(Arc::strong_count(&app_state.artifact_reconciler), 1);
        assert_eq!(
            app_state.evidence_writer.snapshot().lifecycle,
            crate::service::request_evidence::EvidenceWriterLifecycle::Open
        );
        assert_eq!(Arc::strong_count(&app_state.catalog), 3);
        assert_eq!(Arc::strong_count(&app_state.admin), 1);
        assert_eq!(Arc::strong_count(&app_state.provider_key_selector), 1);
        assert_eq!(Arc::strong_count(&app_state.api_key_governance), 2);
        assert_eq!(Arc::strong_count(&app_state.runtime_backend_status), 1);
        assert_eq!(Arc::strong_count(&app_state.runtime_backend_health), 1);
        assert!(Arc::ptr_eq(
            &app_state.secret_encryption,
            &app_state.admin.secret_encryption,
        ));
        assert!(Arc::ptr_eq(
            &app_state.database,
            &app_state.catalog.database(),
        ));
        assert!(std::ptr::eq(
            app_state.database.as_ref(),
            app_state.metrics.database(),
        ));
        assert!(std::ptr::eq(
            app_state.database.as_ref(),
            app_state.api_key_governance.database(),
        ));
        assert!(std::ptr::eq(
            app_state.database.as_ref(),
            app_state.admin.auth.database(),
        ));
    }

    #[tokio::test]
    async fn new_for_test_injects_memory_runtime_backend_bundle() {
        let app_state = AppState::new_for_test(
            TestDatabase::new_sqlite_default("app-state-runtime-bundle.sqlite").await,
        )
        .await;

        assert_eq!(
            app_state.runtime_backend_status.effective_backend,
            RuntimeStateBackendType::Memory
        );
        assert_eq!(
            app_state.runtime_backend_status.fallback_reason.as_deref(),
            Some("test_isolation")
        );
    }

    #[tokio::test]
    async fn memory_and_redis_app_states_keep_cost_analysis_database_authoritative() {
        let Ok(redis_url) = std::env::var("CYDER_TEST_REDIS_URL") else {
            println!(
                "skipping R7.5 AppState Redis authority test: CYDER_TEST_REDIS_URL is not set"
            );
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
            AppState::new_for_test_with_runtime_backend(redis_database, redis_runtime_backend)
                .await;

        assert_eq!(
            memory.runtime_backend_status.effective_backend,
            RuntimeStateBackendType::Memory,
        );
        assert_eq!(
            redis.runtime_backend_status.effective_backend,
            RuntimeStateBackendType::Redis,
        );
        for app_state in [&memory, &redis] {
            assert!(std::ptr::eq(
                app_state.database.as_ref(),
                app_state.api_key_governance.database(),
            ));
            let record =
                success_record_fixture("75f50000-0000-4000-8000-000000000019", 1_700_700_000_000);
            let envelope = EvidenceEnvelopeV11::try_new(
                record.request_id.clone(),
                record,
                Vec::new(),
                Vec::new(),
            )
            .unwrap();
            assert!(
                app_state
                    .evidence_writer
                    .admit_envelope(envelope)
                    .await
                    .accepted()
            );
            app_state.evidence_writer.flush().await.unwrap();
        }

        let request = CostAnalysisQueryRequest {
            scope: CostAnalysisScopeRequest {
                range: CostAnalysisTimeRange::try_new(1_700_700_000_000, 1_700_700_001_000)
                    .unwrap(),
                timezone: Some("UTC".into()),
                filters: CostAnalysisFilter::default(),
            },
            interval: CostAnalysisInterval::Minute,
            top_n: 5,
        };
        let timezone = CostAnalysisTimezone::parse("UTC").unwrap();
        let memory_result = memory
            .cost_analysis
            .query(request.clone(), timezone)
            .await
            .unwrap();
        let redis_result = redis.cost_analysis.query(request, timezone).await.unwrap();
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

        assert_eq!(app_state.max_body_size, CONFIG.max_body_size);
        assert_eq!(app_state.timezone, CONFIG.timezone);
        assert_eq!(
            app_state.cost_analysis_timezone.name(),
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
                app_state.max_body_size > 0,
                "proxy state must remain usable"
            );
        })
        .await;
    }

    #[tokio::test]
    async fn persistence_worker_stop_waits_for_started_tick_and_prevents_the_next_tick() {
        let workers = Arc::new(PersistenceWorkers::new());
        assert!(workers.start_once());
        let cancellation = workers.cancellation();
        let trigger = Arc::new(Semaphore::new(0));
        let started = Arc::new(Semaphore::new(0));
        let release = Arc::new(Semaphore::new(0));
        let ticks = Arc::new(AtomicUsize::new(0));
        let worker = {
            let trigger = Arc::clone(&trigger);
            let started = Arc::clone(&started);
            let release = Arc::clone(&release);
            let ticks = Arc::clone(&ticks);
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        biased;
                        () = cancellation.cancelled() => break,
                        permit = trigger.acquire() => {
                            permit.expect("trigger should remain open").forget();
                        }
                    }
                    ticks.fetch_add(1, Ordering::AcqRel);
                    started.add_permits(1);
                    release
                        .acquire()
                        .await
                        .expect("release should remain open")
                        .forget();
                }
            })
        };
        workers.push(worker);
        trigger.add_permits(1);
        started
            .acquire()
            .await
            .expect("first tick should start")
            .forget();

        let stop_workers = Arc::clone(&workers);
        let mut stop = tokio::spawn(async move {
            stop_workers.stop_and_join(Duration::from_secs(1)).await;
        });
        assert!(
            tokio::time::timeout(Duration::from_millis(20), &mut stop)
                .await
                .is_err(),
            "stop must wait for the already-started tick"
        );
        trigger.add_permits(1);
        release.add_permits(1);
        stop.await.expect("worker stop should join");

        assert_eq!(ticks.load(Ordering::Acquire), 1);
        assert_eq!(workers.handle_count(), 0);
    }

    #[tokio::test]
    async fn app_state_shutdown_joins_workers_drains_records_and_closes_database_last() {
        let database =
            TestDatabase::new_sqlite_default("app-state-persistence-shutdown.sqlite").await;
        let database_url = database.database_url().to_string();
        let app_state = super::create_test_app_state(database).await;
        let request_id = "76f60000-0000-4000-8000-000000000016";
        let record = success_record_fixture(request_id, 1_700_800_000_000);
        let envelope =
            EvidenceEnvelopeV11::try_new(record.request_id.clone(), record, Vec::new(), Vec::new())
                .unwrap();
        assert!(
            app_state
                .evidence_writer
                .admit_envelope(envelope)
                .await
                .accepted()
        );
        app_state.start_background_workers();
        let expected_workers = 3 + usize::from(app_state.metrics.config().enabled);
        assert_eq!(
            app_state.persistence_workers.handle_count(),
            expected_workers
        );

        app_state.shutdown_persistence().await;

        assert_eq!(app_state.persistence_workers.handle_count(), 0);
        let evidence = app_state.evidence_writer.snapshot();
        assert_eq!(
            evidence.lifecycle,
            crate::service::request_evidence::EvidenceWriterLifecycle::Closed
        );
        assert_eq!(evidence.inserted, 1);
        assert!(evidence.last_drain_report.is_some());
        let finalization = app_state.evidence_finalizer.snapshot();
        assert!(!finalization.accepting);
        assert_eq!(finalization.active, 0);
        assert_eq!(
            app_state.artifact_writer.runtime_snapshot().lifecycle,
            crate::service::artifact::ArtifactRuntimeLifecycle::Closed
        );
        assert!(app_state.database.snapshot().shutting_down);
        assert!(matches!(
            app_state.database.readiness_probe().await,
            Err(crate::database::error::PersistenceError::ShuttingDown)
        ));

        let restarted_database = Arc::new(
            DatabaseRuntime::connect(
                &database_url,
                CONFIG.db_pool_size,
                CONFIG.database_io.clone(),
            )
            .await
            .expect("AppState restart database should reconnect after ordered shutdown"),
        );
        let restarted = Arc::new(AppState::new(Arc::clone(&restarted_database)).await);
        let persisted = RequestRecordRepository::get_by_request_id(&restarted_database, request_id)
            .await
            .expect("drained RequestRecord should survive AppState recreation");
        assert_eq!(persisted.request_id, request_id);
        assert_eq!(
            restarted.evidence_writer.snapshot().lifecycle,
            crate::service::request_evidence::EvidenceWriterLifecycle::Open
        );
        restarted.start_background_workers();
        assert_eq!(
            restarted.persistence_workers.handle_count(),
            3 + usize::from(restarted.metrics.config().enabled)
        );
        restarted.shutdown_persistence().await;
        assert_eq!(restarted.persistence_workers.handle_count(), 0);
        assert!(restarted.database.snapshot().shutting_down);
    }

    #[tokio::test]
    async fn cost_analysis_worker_remains_registered_when_metrics_are_disabled() {
        let mut app_state = test_app_state().await;
        app_state.metrics = Arc::new(MetricsService::new(
            Arc::clone(&app_state.database),
            MetricsConfig {
                enabled: false,
                ..MetricsConfig::default()
            },
        ));
        let app_state = Arc::new(app_state);
        app_state.start_background_workers();
        assert_eq!(app_state.persistence_workers.handle_count(), 3);
        app_state.shutdown_persistence().await;
        assert_eq!(app_state.persistence_workers.handle_count(), 0);
    }

    #[tokio::test]
    async fn app_state_registers_exactly_one_cancellable_fx_worker() {
        let mut app_state = test_app_state().await;
        crate::database::fx_rate::FxRateRepository::configure_automatic_source(
            &app_state.database,
            0,
            false,
            crate::schema::enum_def::FxRateProvider::Ecb,
            1,
        )
        .await
        .unwrap();
        app_state.fx_worker_enabled_for_test = true;
        let expected_workers = 4 + usize::from(app_state.metrics.config().enabled);
        let app_state = Arc::new(app_state);
        app_state.start_background_workers();
        assert_eq!(
            app_state.persistence_workers.handle_count(),
            expected_workers
        );
        app_state.shutdown_persistence().await;
        assert_eq!(app_state.persistence_workers.handle_count(), 0);
    }

    #[tokio::test]
    async fn app_state_registers_exactly_one_cancellable_credit_replenishment_worker() {
        let mut app_state = test_app_state().await;
        app_state.credit_replenishment_worker_enabled_for_test = true;
        let expected_workers = 4 + usize::from(app_state.metrics.config().enabled);
        let app_state = Arc::new(app_state);
        app_state.start_background_workers();
        assert_eq!(
            app_state.persistence_workers.handle_count(),
            expected_workers
        );
        tokio::task::yield_now().await;
        assert!(app_state.credit_replenishment.health().running);
        app_state.shutdown_persistence().await;
        assert_eq!(app_state.persistence_workers.handle_count(), 0);
        assert!(!app_state.credit_replenishment.health().running);
    }

    #[tokio::test]
    async fn app_state_registers_exactly_one_cancellable_credit_runtime_worker() {
        let mut app_state = test_app_state().await;
        app_state.credit_runtime_worker_enabled_for_test = true;
        let expected_workers = 4 + usize::from(app_state.metrics.config().enabled);
        let app_state = Arc::new(app_state);
        app_state.start_background_workers();
        assert_eq!(
            app_state.persistence_workers.handle_count(),
            expected_workers
        );
        tokio::task::yield_now().await;
        assert!(app_state.credit_runtime.reconciliation_health().running);
        app_state.shutdown_persistence().await;
        assert_eq!(app_state.persistence_workers.handle_count(), 0);
        assert!(!app_state.credit_runtime.reconciliation_health().running);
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
        app_state.infra.spawn_request_cleanup({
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
        assert!(app_state.database.snapshot().shutting_down);
    }
}
