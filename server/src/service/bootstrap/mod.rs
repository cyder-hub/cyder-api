use std::{sync::Arc, time::Duration};

#[cfg(not(test))]
use std::path::Path;

use cyder_object_store::{
    LocalStoreOptions, LocalStoreOptionsInput, ObjectStore, ObjectStoreError, OptionsError,
};
use thiserror::Error;

#[cfg(not(test))]
use crate::config::CONFIG_PATHS;
use crate::config::{CONFIG, FinalConfig, RequestArtifactBackendConfig};
use crate::service::admin::AdminServices;
use crate::service::admin::user_group::UserGroupAdminService;
use crate::service::app_state::{
    AppState, PersistenceContext, RequestSettings, RuntimeContext, ServiceContext,
};
use crate::service::artifact::{
    ArtifactObjectBackend, ArtifactObjectStoreAdapterError, ArtifactReader, ArtifactReconciler,
    ArtifactReconcilerError, ArtifactWriter, artifact_namespace_marker,
};
use crate::service::auth::{AuthService, PublishUser};
use crate::service::catalog::CatalogService;
use crate::service::cost_analysis::{CostAnalysisTimezone, CostAnalysisTimezoneError};
use crate::service::credit_replenishment::UserCreditReplenishmentService;
use crate::service::fx_rate::FxRateService;
use crate::service::infra::AppInfra;
use crate::service::lifecycle::{AppLifecycle, TaskId, TaskSupervisorError, WorkerPolicy};
use crate::service::metrics::MetricsService;
use crate::service::metrics::process::{ProcessMetrics, PrometheusExporter};
use crate::service::request_evidence::{
    EvidenceFinalizer, EvidenceTaskReporters, EvidenceWriter, RequestRecordPersistedSink,
};
use crate::service::runtime::{
    ProviderKeySelector, RuntimeStateBackendBundle, RuntimeStateBackendError,
};
use crate::service::secret_encryption::SecretEncryptionService;
use crate::service::user_model_access::{UserModelAccessError, UserModelAccessService};
use cyder_database::request_artifact::v22::RequestArtifactRepositoryV22;
use cyder_database::runtime::DatabaseRuntime;
use cyder_transform::TransformContext;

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
    #[error("Artifact object-store configuration is invalid")]
    ObjectStoreOptions(#[from] OptionsError),
    #[error("Artifact object-store initialization failed")]
    ObjectStore(#[from] ObjectStoreError),
    #[error("Artifact object-store adapter initialization failed")]
    ArtifactObjectStoreAdapter(#[from] ArtifactObjectStoreAdapterError),
    #[error("Local Artifact reconciler initialization failed")]
    ArtifactReconciler(#[from] ArtifactReconcilerError),
    #[error("database contains request Artifact rows for a different backend")]
    ArtifactBackendMismatch,
    #[error("request Artifact backend consistency query failed")]
    ArtifactBackendConsistency,
    #[error("resolved data directory is unavailable")]
    DataDirectoryUnavailable,
    #[error("configured Cost Analysis timezone is invalid")]
    CostAnalysisTimezone(#[from] CostAnalysisTimezoneError),
    #[error("background task supervision registration is invalid")]
    TaskSupervision(#[from] TaskSupervisorError),
    #[error("USD backfill startup recovery failed")]
    UsdBackfillRecovery(#[source] cyder_database::error::PersistenceError),
    #[error("User model access snapshot initialization failed")]
    UserModelAccess(#[from] UserModelAccessError),
    #[error("operation audit startup settlement failed")]
    OperationAudit(#[from] crate::service::operation_audit::OperationAuditServiceError),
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
                operations: true,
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
        let operations_webhook = Arc::new(crate::service::operations::WebhookTransport::new());
        let force_memory_runtime_state = force_memory_cache;
        let lifecycle = Arc::new(AppLifecycle::new(worker_policy, config.shutdown.clone()));
        let evidence_task_reporters = EvidenceTaskReporters {
            persistence: lifecycle.register_task(TaskId::RequestEvidencePersistence, true)?,
            post_commit: lifecycle.register_task(TaskId::RequestEvidencePostCommit, true)?,
        };
        let artifact_writer_reporter =
            lifecycle.register_task(TaskId::RequestArtifactWriter, true)?;
        let artifact_reconciler_reporter =
            lifecycle.register_task(TaskId::RequestArtifactReconciler, true)?;
        let performance_reporter = lifecycle
            .register_task(TaskId::PerformanceLogWriter, config.performance_log.enabled)?;
        #[cfg(not(test))]
        let performance_root = CONFIG_PATHS
            .persistence
            .data_dir
            .as_ref()
            .ok_or(AppStateInitializationError::DataDirectoryUnavailable)?
            .join("logs/performance");
        #[cfg(test)]
        let performance_root = artifact_temp_dir.path().join("logs/performance");
        let performance_log = Arc::new(
            crate::service::performance_log::PerformanceLog::new(
                performance_root,
                config.performance_log.clone(),
                performance_reporter,
            )
            .await,
        );
        let transform_context = TransformContext::new(Arc::clone(&id_generator));
        let cost_analysis_timezone =
            CostAnalysisTimezone::from_server_config(config.timezone.as_deref())?;

        let artifact_backend = match &config.request_artifact.backend {
            RequestArtifactBackendConfig::Local(local) => {
                let local_root_path = local
                    .root
                    .clone()
                    .ok_or(AppStateInitializationError::DataDirectoryUnavailable)?;
                #[cfg(test)]
                let protected_roots = vec![
                    artifact_temp_dir.path().join("data"),
                    artifact_temp_dir.path().join("config"),
                    artifact_temp_dir.path().join("db"),
                    artifact_temp_dir.path().join("repo"),
                    artifact_temp_dir.path().join("home"),
                ];
                #[cfg(not(test))]
                let protected_roots = {
                    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
                    let repository_root =
                        manifest_dir.parent().unwrap_or(manifest_dir).to_path_buf();
                    let mut roots = vec![
                        CONFIG_PATHS
                            .persistence
                            .data_dir
                            .clone()
                            .ok_or(AppStateInitializationError::DataDirectoryUnavailable)?,
                        CONFIG_PATHS.persistence.config_dir.clone(),
                        CONFIG_PATHS.persistence.db_dir.clone(),
                        repository_root,
                    ];
                    if let Some(home) = std::env::var_os("HOME") {
                        roots.push(home.into());
                    }
                    roots
                };
                let options = LocalStoreOptions::try_new(LocalStoreOptionsInput {
                    root: local_root_path,
                    protected_roots,
                })?;
                let store = Arc::new(ObjectStore::construct_local(options).await?);
                let health = store.startup(&artifact_namespace_marker()?).await?;
                Arc::new(ArtifactObjectBackend::local(
                    store,
                    usize::try_from(health.unknown_objects).unwrap_or(usize::MAX),
                ))
            }
            RequestArtifactBackendConfig::S3(s3) => {
                let options = s3.object_store_options()?;
                let store = Arc::new(
                    ObjectStore::construct_s3(options, tokio::runtime::Handle::current()).await?,
                );
                let health = store.startup(&artifact_namespace_marker()?).await?;
                Arc::new(ArtifactObjectBackend::s3(
                    store,
                    Duration::from_secs(s3.operation_timeout_seconds),
                    usize::try_from(health.unknown_objects).unwrap_or(usize::MAX),
                ))
            }
        };
        if RequestArtifactRepositoryV22::backend_mismatch_exists(
            &database,
            artifact_backend.storage_backend(),
        )
        .await
        .map_err(|_| AppStateInitializationError::ArtifactBackendConsistency)?
        {
            return Err(AppStateInitializationError::ArtifactBackendMismatch);
        }
        let artifact_writer = Arc::new(
            ArtifactWriter::start_with_task_reporter(
                Arc::clone(&artifact_backend),
                config.request_artifact.clone(),
                artifact_writer_reporter,
            )
            .await,
        );
        let artifact_reader = Arc::new(ArtifactReader::new(
            Arc::clone(&database),
            Arc::clone(&artifact_writer),
            Arc::clone(&artifact_backend),
        ));
        let artifact_reconciler = Arc::new(ArtifactReconciler::new_with_task_reporter(
            Arc::clone(&database),
            Arc::clone(&artifact_writer),
            Arc::clone(&artifact_backend),
            &config.request_artifact,
            artifact_reconciler_reporter,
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

        let operation_audit = Arc::new(
            crate::service::operation_audit::OperationAuditService::new(Arc::clone(&database)),
        );
        // Historical unit fixtures intentionally retain pre-audit schemas.
        // Ordinary product startup (including production-router integration
        // tests) always settles the prior process before accepting work.
        #[cfg(not(test))]
        operation_audit.settle_previous_process().await?;
        let metrics = Arc::new(MetricsService::new_with_query_read(
            Arc::clone(&database),
            config.metrics.clone(),
            config.query_read.clone(),
        ));
        let process_metrics = Arc::new(ProcessMetrics::new(config.prometheus.enabled));
        let persisted_sink: Arc<dyn RequestRecordPersistedSink> =
            runtime_backend.credit_runtime.clone();
        #[cfg(test)]
        let test_persisted_sink = Arc::new(TestRequestRecordPersistedSinkHub::new(persisted_sink));
        #[cfg(test)]
        let writer_sink: Arc<dyn RequestRecordPersistedSink> = test_persisted_sink.clone();
        #[cfg(not(test))]
        let writer_sink = persisted_sink;
        let evidence_writer = Arc::new(EvidenceWriter::with_config_sink_and_task_reporters(
            Arc::clone(&database),
            config.evidence_writer.clone(),
            writer_sink,
            evidence_task_reporters,
            Arc::clone(&performance_log),
        ));
        let evidence_finalizer = Arc::new(EvidenceFinalizer::new_with_process_metrics(
            Arc::clone(&evidence_writer),
            evidence_finalization_capacity(&config),
            Arc::clone(&process_metrics),
        ));
        let prometheus_exporter = PrometheusExporter::from_process_metrics_and_runtime(
            &process_metrics,
            Arc::clone(&evidence_writer),
            Arc::clone(&artifact_writer),
            Arc::clone(&database),
            Arc::clone(&lifecycle),
            &config.prometheus,
        )
        .map(Arc::new);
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
        let (user_model_access, publish_user_model_access) =
            match UserModelAccessService::new(Arc::clone(&database)).await {
                Ok(service) => (Arc::new(service), true),
                #[cfg(test)]
                Err(error)
                    if error
                        .to_string()
                        .contains("no such table: user_model_access_policy")
                        || error
                            .to_string()
                            .contains("relation \"user_model_access_policy\" does not exist") =>
                {
                    (
                        Arc::new(UserModelAccessService::unavailable_for_legacy_fixture(
                            Arc::clone(&database),
                        )),
                        false,
                    )
                }
                Err(error) => return Err(error.into()),
            };
        lifecycle.register_task(
            TaskId::CatalogMemoryCacheCleanup,
            catalog.memory_cache_cleanup_enabled(),
        )?;
        let secret_encryption = Arc::new(SecretEncryptionService::from_config(
            &config.secret_encryption,
        ));
        let sensitive_content = Arc::new(
            crate::service::sensitive_content::SensitiveContentService::new(
                Arc::clone(&database),
                Arc::clone(&secret_encryption),
            ),
        );
        let provider_balance =
            Arc::new(crate::service::provider_balance::ProviderBalanceService::new());
        let account_balance = Arc::new(
            crate::service::account_balance::AccountBalanceService::new(Arc::clone(&database)),
        );
        let fx_rate = Arc::new(FxRateService::new(
            Arc::clone(&database),
            infra
                .auxiliary_client(false)
                .await
                .expect("the direct auxiliary HTTP client must always be configured"),
        ));
        let credit_replenishment = Arc::new(UserCreditReplenishmentService::new(
            Arc::clone(&database),
            cost_analysis_timezone.timezone(),
            runtime_backend.credit_runtime.clone(),
        ));
        let publish_governance = Arc::clone(&runtime_backend.user_governance);
        let publish_credit = Arc::clone(&runtime_backend.credit_runtime);
        let publish_database = Arc::clone(&database);
        let publish_user: PublishUser = Arc::new(move |user_id| {
            let governance = Arc::clone(&publish_governance);
            let credit = Arc::clone(&publish_credit);
            let database = Arc::clone(&publish_database);
            Box::pin(async move {
                governance
                    .reconcile_user(user_id)
                    .await
                    .map_err(|error| error.to_string())?;
                let snapshot = cyder_database::user::UserRepository::get(&database, user_id)
                    .await
                    .map_err(|error| error.to_string())?;
                credit
                    .publish_wallet(&snapshot.wallet)
                    .await
                    .map(|_| ())
                    .map_err(|error| error.to_string())
            })
        });
        let mut auth = AuthService::new_candidate(
            Arc::clone(&database),
            config.wallet.default_currency,
            publish_user,
            config.jwt_secret.expose().as_bytes(),
            Arc::clone(&secret_encryption),
        );
        auth = auth.with_operation_audit(Arc::clone(&operation_audit));
        if publish_user_model_access {
            auth = auth.with_user_model_access(Arc::clone(&user_model_access));
        }
        let auth = Arc::new(auth);
        let user_group_admin = Arc::new(UserGroupAdminService::new(
            Arc::clone(&database),
            Arc::clone(&user_model_access),
            Arc::clone(&operation_audit),
        ));
        let admin = Arc::new(
            AdminServices::new_with_runtimes(
                Arc::clone(&catalog),
                Arc::clone(&secret_encryption),
                Arc::clone(&fx_rate),
                cost_analysis_timezone,
                Arc::clone(&runtime_backend.credit_runtime),
                Arc::clone(&runtime_backend.user_governance),
                Arc::clone(&operation_audit),
                #[cfg(not(test))]
                Arc::clone(&auth),
            )
            .await,
        );
        let provider_key_selector = ProviderKeySelector::new(
            Arc::clone(&catalog),
            Arc::clone(&runtime_backend.provider_key_cursor_store),
        )
        .await;
        lifecycle.register_task(TaskId::FxRateRefresh, worker_policy.fx_rate)?;
        lifecycle.register_task(
            TaskId::CreditReplenishment,
            worker_policy.credit_replenishment,
        )?;
        lifecycle.register_task(
            TaskId::CreditRuntimeReconciliation,
            worker_policy.credit_runtime,
        )?;
        lifecycle.register_task(TaskId::ManagerSessionCleanup, true)?;
        lifecycle.register_task(TaskId::OpsEventEvaluation, worker_policy.operations)?;
        lifecycle.register_task(TaskId::OpsNotificationDelivery, worker_policy.operations)?;

        let operations_settings = Arc::new(
            crate::service::operations::OperationsSettingsService::new(
                Arc::clone(&database),
                Arc::clone(&secret_encryption),
                Arc::clone(&admin.operation_audit),
            )
            .with_control(lifecycle.operations_control()),
        );
        let operations_events = Arc::new(
            crate::service::operations::OperationsEventsService::new(
                Arc::clone(&database),
                Arc::clone(&admin.operation_audit),
            )
            .with_control(lifecycle.operations_control()),
        );
        let operations_smtp = Arc::new(crate::service::operations::SmtpTransport::new());
        let operations_delivery = Arc::new(
            crate::service::operations::OperationsDeliveryService::new(
                Arc::clone(&database),
                Arc::clone(&secret_encryption),
                Arc::clone(&operations_webhook),
                Arc::clone(&operations_smtp),
            )
            .with_control(lifecycle.operations_control()),
        );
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
            auth,
            metrics,
            performance_log,
            secret_encryption,
            operations_settings,
            operations_evaluation: Arc::new(
                crate::service::operations::OperationsEvaluationService::new(Arc::clone(
                    &persistence.database,
                )),
            ),
            operations_events,
            operations_webhook,
            operations_smtp,
            operations_delivery,
            sensitive_content,
            provider_balance,
            account_balance,
            model_diagnostics: Arc::new(
                crate::service::model_diagnostics::ModelDiagnosticsRuntime::new(Arc::clone(
                    &persistence.database,
                )),
            ),
            user_model_access,
            user_group_admin,
        };
        let runtime = RuntimeContext {
            credit_runtime: Arc::clone(&runtime_backend.credit_runtime),
            provider_key_selector,
            #[cfg(test)]
            api_key_governance: Arc::clone(&runtime_backend.api_key_governance),
            user_governance: Arc::clone(&runtime_backend.user_governance),
            backend_status: Arc::new(runtime_backend.status),
            backend_health: Arc::new(runtime_backend.health),
        };
        let settings = RequestSettings {
            manager_auth_browser_origin: config.manager_auth.browser_origin.clone(),
            max_body_size: config.max_body_size,
            timezone: config.timezone.clone(),
            cost_analysis_timezone,
            image_generation_admission: Arc::new(
                crate::service::image_admission::ImageGenerationAdmission::new(
                    config.proxy_request.image_generation.max_in_flight,
                ),
            ),
            image_sse_response: config
                .proxy_request
                .image_generation
                .apply_framing(&config.proxy_request.sse_response),
        };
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
            transform_context,
            services,
            runtime,
            process_metrics,
            prometheus_exporter,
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
        // AppState exercises the running application, whose repositories require
        // the complete current boundary. Historical database fixtures opt into
        // their own pinned readers and never construct this application builder.
        test_database
            .upgrade_to_current_boundary_for_test()
            .expect("application fixture should use the complete Current schema");
        test_database.refresh_statistics_schema_boundary();
        let database = test_database.runtime();
        let id_generator = Arc::clone(database.id_generator());
        let mut inner = AppStateBuilder::new(database, id_generator);
        inner.force_memory_cache = true;
        inner.config.manager_auth.browser_origin = Some("http://127.0.0.1:29528".to_string());
        inner.config.prometheus = crate::config::PrometheusConfig::default();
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

    #[cfg(test)]
    pub(crate) fn secret_encryption_config(
        mut self,
        config: crate::config::SecretEncryptionConfig,
    ) -> Self {
        self.inner.config.secret_encryption = config;
        self
    }

    pub(crate) fn metrics_config(mut self, config: crate::config::MetricsConfig) -> Self {
        self.inner.config.metrics = config;
        self
    }
    pub(crate) fn query_read_config(mut self, config: crate::config::QueryReadConfig) -> Self {
        self.inner.config.query_read = config;
        self
    }

    pub(crate) fn request_artifact_worker_concurrency(mut self, workers: usize) -> Self {
        self.inner.config.request_artifact.worker_concurrency = workers;
        self
    }

    pub(crate) fn prometheus_config(mut self, config: crate::config::PrometheusConfig) -> Self {
        self.inner.config.prometheus = config;
        self
    }

    pub(crate) fn performance_log_config(
        mut self,
        config: crate::config::PerformanceLogConfig,
    ) -> Self {
        self.inner.config.performance_log = config;
        self
    }

    pub(crate) fn shutdown_config(mut self, config: crate::config::ShutdownConfig) -> Self {
        self.inner.config.shutdown = config;
        self
    }

    pub(crate) fn enable_operations_workers(mut self) -> Self {
        self.inner.worker_policy.operations = true;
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
    // Unrelated tests do not collect performance files. Dedicated lifecycle
    // tests opt in, using this same test-local directory and real writer.
    config.performance_log.enabled = false;
    config
        .request_artifact
        .local_backend_mut()
        .expect("test Artifact backend must be Local")
        .root = Some(artifact_temp_dir.path().join("artifacts"));
    (config, artifact_temp_dir)
}
