use std::sync::Arc;

use thiserror::Error;

#[cfg(not(test))]
use crate::config::CONFIG_PATHS;
use crate::config::{CONFIG, FinalConfig, RequestArtifactBackendConfig};
use crate::service::admin::AdminServices;
use crate::service::app_state::{
    AppState, PersistenceContext, RequestSettings, RuntimeContext, ServiceContext,
};
use crate::service::artifact::local::{
    LocalArtifactRoot, LocalArtifactRootError, LocalArtifactRootPolicy,
};
use crate::service::artifact::{
    ArtifactObjectBackend, ArtifactObjectBackendInitializationError, ArtifactReader,
    ArtifactReconciler, ArtifactReconcilerError, ArtifactS3Client, ArtifactS3ClientOptions,
    ArtifactS3ClientOptionsError, ArtifactS3ClientOptionsInput, ArtifactS3Secret,
    ArtifactS3StartupError, ArtifactWriter,
};
use crate::service::catalog::CatalogService;
use crate::service::cost_analysis::{
    CostAnalysisService, CostAnalysisTimezone, CostAnalysisTimezoneError,
};
use crate::service::credit_replenishment::CreditReplenishmentService;
use crate::service::fx_rate::FxRateService;
use crate::service::infra::AppInfra;
use crate::service::lifecycle::{AppLifecycle, WorkerPolicy};
use crate::service::metrics::MetricsService;
use crate::service::request_evidence::{
    EvidenceFinalizer, EvidenceWriter, RequestRecordPersistedSink, RequestRecordPersistedSinkFanout,
};
use crate::service::runtime::{
    ProviderKeySelector, RuntimeStateBackendBundle, RuntimeStateBackendError,
};
use crate::service::secret_encryption::SecretEncryptionService;
use cyder_database::request_record::RequestRecordRepository;
use cyder_database::runtime::DatabaseRuntime;

#[cfg(test)]
use crate::service::app_state::TestContext;
#[cfg(test)]
use crate::service::request_evidence::TestRequestRecordPersistedSinkHub;
#[cfg(test)]
use cyder_database::test_support::TestDatabase;

#[derive(Debug, Error)]
pub(crate) enum AppStateInitializationError {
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

pub(crate) struct AppStateBuilder {
    database: Arc<DatabaseRuntime>,
    id_generator: Arc<cyder_domain::id::IdGenerator>,
    config: FinalConfig,
    force_memory_cache: bool,
    worker_policy: WorkerPolicy,
    #[cfg(test)]
    test_database: Option<TestDatabase>,
    #[cfg(test)]
    runtime_backend_override: Option<RuntimeStateBackendBundle>,
    #[cfg(test)]
    artifact_temp_dir: Arc<tempfile::TempDir>,
}

impl AppStateBuilder {
    pub(crate) fn new(
        database: Arc<DatabaseRuntime>,
        id_generator: Arc<cyder_domain::id::IdGenerator>,
    ) -> Self {
        assert!(Arc::ptr_eq(database.id_generator(), &id_generator));
        let config = CONFIG.clone();
        #[cfg(test)]
        let (config, artifact_temp_dir) = isolated_artifact_config(config);
        Self {
            database,
            id_generator,
            config,
            force_memory_cache: false,
            #[cfg(not(test))]
            worker_policy: WorkerPolicy {
                fx_rate: true,
                credit_replenishment: true,
                credit_runtime: true,
            },
            #[cfg(test)]
            worker_policy: WorkerPolicy::default(),
            #[cfg(test)]
            test_database: None,
            #[cfg(test)]
            runtime_backend_override: None,
            #[cfg(test)]
            artifact_temp_dir,
        }
    }

    pub(crate) async fn build(self) -> Result<AppState, AppStateInitializationError> {
        let Self {
            database,
            id_generator,
            config,
            force_memory_cache,
            worker_policy,
            #[cfg(test)]
            test_database,
            #[cfg(test)]
            runtime_backend_override,
            #[cfg(test)]
            artifact_temp_dir,
        } = self;
        let force_memory_runtime_state = force_memory_cache;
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
                    artifact_temp_dir.path().join("data"),
                    artifact_temp_dir.path().join("config"),
                    artifact_temp_dir.path().join("db"),
                    artifact_temp_dir.path().join("repo"),
                    Some(artifact_temp_dir.path().join("home")),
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

        let persistence = PersistenceContext {
            database,
            id_generator,
            evidence_writer,
            evidence_finalizer,
            artifact_writer,
            artifact_reader,
            artifact_reconciler,
            artifact_shutdown_timeout: config.request_artifact.shutdown_drain_timeout(),
        };
        let services = ServiceContext {
            infra,
            catalog,
            fx_rate,
            credit_replenishment,
            admin,
            metrics,
            cost_analysis,
            secret_encryption,
        };
        let runtime = RuntimeContext {
            credit_runtime: Arc::clone(&runtime_backend.credit_runtime),
            provider_key_selector,
            api_key_governance: Arc::clone(&runtime_backend.api_key_governance),
            backend_status: Arc::new(runtime_backend.status),
            backend_health: Arc::new(runtime_backend.health),
        };
        let settings = RequestSettings {
            manager_auth_browser_origin: config.manager_auth.browser_origin.clone(),
            base_path: config.base_path.clone(),
            max_body_size: config.max_body_size,
            timezone: config.timezone.clone(),
            cost_analysis_timezone,
        };
        let lifecycle = Arc::new(AppLifecycle::new(worker_policy));
        #[cfg(test)]
        let test = TestContext {
            persisted_sink: test_persisted_sink,
            request_artifact_config: config.request_artifact.clone(),
            artifact_backend,
            _database: test_database,
            _artifact_temp_dir: artifact_temp_dir,
        };

        Ok(AppState::from_bootstrap(
            persistence,
            services,
            runtime,
            settings,
            lifecycle,
            #[cfg(test)]
            test,
        ))
    }
}

#[cfg(test)]
pub(crate) struct TestAppStateBuilder {
    inner: AppStateBuilder,
}

#[cfg(test)]
impl TestAppStateBuilder {
    pub(crate) fn new(test_database: TestDatabase) -> Self {
        let database = test_database.runtime();
        let id_generator = Arc::clone(database.id_generator());
        let mut inner = AppStateBuilder::new(database, id_generator);
        inner.force_memory_cache = true;
        inner.config.manager_auth.browser_origin = Some("http://127.0.0.1:29528".to_string());
        inner.test_database = Some(test_database);
        Self { inner }
    }

    pub(crate) fn from_runtime(database: Arc<DatabaseRuntime>) -> Self {
        let id_generator = Arc::clone(database.id_generator());
        Self {
            inner: AppStateBuilder::new(database, id_generator),
        }
    }

    pub(crate) fn runtime_backend(mut self, runtime_backend: RuntimeStateBackendBundle) -> Self {
        self.inner.runtime_backend_override = Some(runtime_backend);
        self
    }

    pub(crate) fn metrics_config(mut self, config: crate::config::MetricsConfig) -> Self {
        self.inner.config.metrics = config;
        self
    }

    pub(crate) fn enable_fx_worker(mut self) -> Self {
        self.inner.worker_policy.fx_rate = true;
        self
    }

    pub(crate) fn enable_credit_replenishment_worker(mut self) -> Self {
        self.inner.worker_policy.credit_replenishment = true;
        self
    }

    pub(crate) fn enable_credit_runtime_worker(mut self) -> Self {
        self.inner.worker_policy.credit_runtime = true;
        self
    }

    pub(crate) async fn build(self) -> AppState {
        self.inner
            .build()
            .await
            .expect("failed to initialize test app state")
    }
}

fn evidence_finalization_capacity(config: &FinalConfig) -> usize {
    config
        .request_artifact
        .queue_capacity
        .saturating_add(config.request_artifact.worker_concurrency)
        .saturating_add(config.evidence_writer.queue_capacity)
        .saturating_add(config.evidence_writer.max_admission_waiters)
        .max(1)
}

#[cfg(test)]
fn isolated_artifact_config(mut config: FinalConfig) -> (FinalConfig, Arc<tempfile::TempDir>) {
    let artifact_temp_dir =
        Arc::new(tempfile::tempdir().expect("test Local Artifact Root directory should create"));
    config
        .request_artifact
        .local_backend_mut()
        .expect("test Artifact backend must be Local")
        .root = Some(artifact_temp_dir.path().join("artifacts"));
    (config, artifact_temp_dir)
}
