use std::sync::Arc;
#[cfg(test)]
use std::sync::Mutex;
#[cfg(test)]
use tokio::sync::Notify;

use crate::logging::event_message_with_fields;
use crate::service::app_state::AppStoreError;
use crate::service::catalog::CatalogService;
use crate::service::catalog::{CatalogSyncError, ModelsCatalogCommittedResource};
use cyder_database::runtime::DatabaseRuntime;
use cyder_tools::log::warn;
use thiserror::Error;

use super::event::{AdminMutationEvent, AdminMutationEventLogger};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdminCatalogInvalidation {
    ModelsCatalog,
    ProviderApiKeys { provider_id: i64 },
    ApiKeyId { id: i64 },
    ApiKeyHash { api_key_hash: String },
    PricingAdjustmentTimeline { model_id: i64 },
    RateCardTimeline { rate_card_id: i64 },
    PublishedRateCardVersion { version_id: i64 },
}

impl AdminCatalogInvalidation {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::ModelsCatalog => "models_catalog",
            Self::ProviderApiKeys { .. } => "provider_api_keys",
            Self::ApiKeyId { .. } => "api_key_id",
            Self::ApiKeyHash { .. } => "api_key_hash",
            Self::PricingAdjustmentTimeline { .. } => "pricing_adjustment_timeline",
            Self::RateCardTimeline { .. } => "rate_card_timeline",
            Self::PublishedRateCardVersion { .. } => "published_rate_card_version",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AdminModelsCatalogWriter {
    Provider { provider_id: i64 },
    ModelCreate { provider_id: i64 },
    Model { model_id: i64 },
    RequestPatchProvider { provider_id: i64 },
    RequestPatchModel { model_id: i64 },
    ModelRateCardGovernance { model_id: i64 },
    LogicalModelCreate,
    LogicalModel { logical_model_id: i64 },
}

impl AdminModelsCatalogWriter {
    pub const fn kind(self) -> &'static str {
        match self {
            Self::Provider { .. } => "provider",
            Self::ModelCreate { .. } | Self::Model { .. } => "model",
            Self::RequestPatchProvider { .. } => "request_patch_provider",
            Self::RequestPatchModel { .. } => "request_patch_model",
            Self::ModelRateCardGovernance { .. } => "model_rate_card_governance",
            Self::LogicalModelCreate | Self::LogicalModel { .. } => "logical_model",
        }
    }
}

#[derive(Debug, Error)]
pub(crate) enum AdminCatalogWriteError<E> {
    #[error(transparent)]
    Operation(E),
    #[error("committed Models Catalog writer failed to synchronize runtime")]
    RuntimeSync {
        committed_resource: ModelsCatalogCommittedResource,
        #[source]
        source: CatalogSyncError,
    },
    #[error("Models Catalog writer task failed: {0}")]
    Internal(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdminMutationEffect {
    CatalogInvalidation(AdminCatalogInvalidation),
    Event(AdminMutationEvent),
}

impl AdminMutationEffect {
    pub fn catalog_invalidation(invalidation: AdminCatalogInvalidation) -> Self {
        Self::CatalogInvalidation(invalidation)
    }

    pub fn event(event: AdminMutationEvent) -> Self {
        Self::Event(event)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdminCatalogInvalidationFailure {
    pub invalidation: AdminCatalogInvalidation,
    pub error_message: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct AdminMutationReport {
    pub catalog_invalidation_failures: Vec<AdminCatalogInvalidationFailure>,
}

impl AdminMutationReport {
    pub fn has_catalog_failures(&self) -> bool {
        !self.catalog_invalidation_failures.is_empty()
    }
}

pub(crate) struct AdminMutationRunner {
    catalog: Arc<CatalogService>,
    operation_records: Arc<crate::service::operation_audit::OperationAuditService>,
    event_logger: AdminMutationEventLogger,
    #[cfg(test)]
    emitted_mutation_events: Mutex<Vec<AdminMutationEvent>>,
    #[cfg(test)]
    before_effects_gate: Mutex<Option<AdminMutationTestGate>>,
    #[cfg(test)]
    after_models_fence_gate: Mutex<Option<AdminMutationTestGate>>,
}

#[cfg(test)]
#[derive(Clone)]
pub(crate) struct AdminMutationTestGate {
    reached: Arc<Notify>,
    resume: Arc<Notify>,
    completed: Arc<Notify>,
}

#[cfg(test)]
impl AdminMutationTestGate {
    pub(crate) async fn wait_until_reached(&self) {
        self.reached.notified().await;
    }

    pub(crate) fn resume(&self) {
        self.resume.notify_one();
    }

    pub(crate) async fn wait_until_completed(&self) {
        self.completed.notified().await;
    }
}

impl AdminMutationRunner {
    #[cfg(test)]
    pub(crate) fn new(catalog: Arc<CatalogService>) -> Self {
        let records = Arc::new(crate::service::operation_audit::OperationAuditService::new(
            catalog.database(),
        ));
        Self::new_with_operation_records(catalog, records)
    }

    pub(crate) fn new_with_operation_records(
        catalog: Arc<CatalogService>,
        operation_records: Arc<crate::service::operation_audit::OperationAuditService>,
    ) -> Self {
        Self {
            catalog,
            operation_records,
            event_logger: AdminMutationEventLogger,
            #[cfg(test)]
            emitted_mutation_events: Mutex::new(Vec::new()),
            #[cfg(test)]
            before_effects_gate: Mutex::new(None),
            #[cfg(test)]
            after_models_fence_gate: Mutex::new(None),
        }
    }

    pub(crate) fn database(&self) -> Arc<DatabaseRuntime> {
        self.catalog.database()
    }

    pub(crate) fn operation_records(
        &self,
    ) -> Arc<crate::service::operation_audit::OperationAuditService> {
        Arc::clone(&self.operation_records)
    }

    pub(crate) fn catalog(&self) -> Arc<CatalogService> {
        Arc::clone(&self.catalog)
    }

    pub(crate) async fn run_models_catalog_write<T, E, F, C, R>(
        self: &Arc<Self>,
        writer: AdminModelsCatalogWriter,
        operation: F,
        changed: C,
        committed_resource: R,
    ) -> Result<T, AdminCatalogWriteError<E>>
    where
        T: Send + 'static,
        E: Send + 'static,
        F: std::future::Future<Output = Result<T, E>> + Send + 'static,
        C: FnOnce(&T) -> bool + Send + 'static,
        R: FnOnce(&T) -> ModelsCatalogCommittedResource + Send + 'static,
    {
        let catalog = Arc::clone(&self.catalog);
        #[cfg(test)]
        let runner = Arc::clone(self);
        tokio::spawn(async move {
            // Profile publication and dispatch share the pricing fence. Keep
            // it through cache synchronization, including failed-write recovery.
            let _pricing_fence = if matches!(
                writer,
                AdminModelsCatalogWriter::ModelCreate { .. }
                    | AdminModelsCatalogWriter::Model { .. }
                    | AdminModelsCatalogWriter::ModelRateCardGovernance { .. }
            ) {
                Some(catalog.begin_accounting_write().await)
            } else {
                None
            };
            let fence = catalog.begin_models_catalog_mutation().await;
            #[cfg(test)]
            runner.wait_after_models_fence_for_test().await;
            let value = match operation.await {
                Ok(value) => value,
                Err(error) => {
                    if let Err(recovery_error) = catalog
                        .finish_models_catalog_mutation_uncommitted(fence)
                        .await
                    {
                        crate::warn_event!(
                            "cache.models_catalog_writer_recovery_failed",
                            mutation_kind = writer.kind(),
                            failure_stage = recovery_error.stage.as_str(),
                        );
                    }
                    return Err(AdminCatalogWriteError::Operation(error));
                }
            };
            if !changed(&value) {
                catalog.finish_models_catalog_mutation_noop(fence).await;
                return Ok(value);
            }
            let committed_resource = committed_resource(&value);
            if let Err(source) = catalog
                .finish_models_catalog_mutation_committed(fence, committed_resource.clone())
                .await
            {
                return Err(AdminCatalogWriteError::RuntimeSync {
                    committed_resource,
                    source,
                });
            }
            Ok(value)
        })
        .await
        .map_err(|error| AdminCatalogWriteError::Internal(error.to_string()))?
    }

    pub(crate) async fn execute(&self, effects: &[AdminMutationEffect]) -> AdminMutationReport {
        #[cfg(test)]
        let test_gate = self.wait_before_effects_for_test().await;
        let mut report = AdminMutationReport::default();

        // Post-commit effects always run in the same order:
        // 1. cache invalidation
        // 2. ordinary management mutation events
        for effect in effects {
            match effect {
                AdminMutationEffect::CatalogInvalidation(invalidation) => {
                    if let Err(err) = self.apply_catalog_invalidation(invalidation).await {
                        self.record_invalidation_failure(&mut report, invalidation, err);
                    }
                }
                AdminMutationEffect::Event(_) => {}
            }
        }

        for effect in effects {
            if let AdminMutationEffect::Event(event) = effect {
                self.event_logger.emit(event);
                #[cfg(test)]
                self.record_mutation_event_for_test(event.clone());
            }
        }

        #[cfg(test)]
        if let Some(gate) = test_gate {
            gate.completed.notify_one();
        }

        report
    }

    #[cfg(test)]
    pub(crate) fn pause_before_effects_for_test(&self) -> AdminMutationTestGate {
        let gate = AdminMutationTestGate {
            reached: Arc::new(Notify::new()),
            resume: Arc::new(Notify::new()),
            completed: Arc::new(Notify::new()),
        };
        *self
            .before_effects_gate
            .lock()
            .expect("admin mutation test gate should lock") = Some(gate.clone());
        gate
    }

    #[cfg(test)]
    pub(crate) fn pause_after_models_fence_for_test(&self) -> AdminMutationTestGate {
        let gate = AdminMutationTestGate {
            reached: Arc::new(Notify::new()),
            resume: Arc::new(Notify::new()),
            completed: Arc::new(Notify::new()),
        };
        *self
            .after_models_fence_gate
            .lock()
            .expect("admin mutation test gate should lock") = Some(gate.clone());
        gate
    }

    #[cfg(test)]
    async fn wait_after_models_fence_for_test(&self) {
        let gate = self
            .after_models_fence_gate
            .lock()
            .expect("admin mutation test gate should lock")
            .take();
        if let Some(gate) = gate {
            gate.reached.notify_one();
            gate.resume.notified().await;
            gate.completed.notify_one();
        }
    }

    #[cfg(test)]
    async fn wait_before_effects_for_test(&self) -> Option<AdminMutationTestGate> {
        let gate = self
            .before_effects_gate
            .lock()
            .expect("admin mutation test gate should lock")
            .take();
        if let Some(gate) = &gate {
            gate.reached.notify_one();
            gate.resume.notified().await;
        }
        gate
    }

    #[cfg(test)]
    fn record_mutation_event_for_test(&self, event: AdminMutationEvent) {
        self.emitted_mutation_events
            .lock()
            .expect("admin mutation event test sink should lock")
            .push(event);
    }

    #[cfg(test)]
    pub(crate) fn drain_mutation_events(&self) -> Vec<AdminMutationEvent> {
        let mut events = self
            .emitted_mutation_events
            .lock()
            .expect("admin mutation event test sink should lock");
        std::mem::take(&mut *events)
    }

    async fn apply_catalog_invalidation(
        &self,
        invalidation: &AdminCatalogInvalidation,
    ) -> Result<(), AppStoreError> {
        match invalidation {
            AdminCatalogInvalidation::ModelsCatalog => {
                self.catalog.invalidate_models_catalog().await
            }
            AdminCatalogInvalidation::ProviderApiKeys { provider_id } => {
                self.catalog
                    .invalidate_provider_api_keys(*provider_id)
                    .await
            }
            AdminCatalogInvalidation::ApiKeyId { id } => {
                self.catalog.invalidate_api_key_id(*id).await
            }
            AdminCatalogInvalidation::ApiKeyHash { api_key_hash } => {
                self.catalog.invalidate_api_key_hash(api_key_hash).await
            }
            AdminCatalogInvalidation::PricingAdjustmentTimeline { model_id } => {
                self.catalog
                    .invalidate_pricing_adjustment_timeline(*model_id)
                    .await
            }
            AdminCatalogInvalidation::RateCardTimeline { rate_card_id } => {
                self.catalog
                    .invalidate_rate_card_timeline(*rate_card_id)
                    .await
            }
            AdminCatalogInvalidation::PublishedRateCardVersion { version_id } => {
                self.catalog
                    .invalidate_published_rate_card_version(*version_id)
                    .await
            }
        }
    }

    fn record_invalidation_failure(
        &self,
        report: &mut AdminMutationReport,
        invalidation: &AdminCatalogInvalidation,
        err: AppStoreError,
    ) {
        let error_message = err.to_string();
        warn!(
            "{}",
            event_message_with_fields(
                "manager.admin_catalog_invalidation_failed",
                &[("invalidation_kind", Some(invalidation.kind().to_string())),],
            )
        );
        report
            .catalog_invalidation_failures
            .push(AdminCatalogInvalidationFailure {
                invalidation: invalidation.clone(),
                error_message,
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_database::TestDatabase;
    use tokio::time::{Duration, timeout};

    #[test]
    fn models_catalog_invalidation_classification_is_exhaustive() {
        let writers = [
            AdminModelsCatalogWriter::Provider { provider_id: 1 },
            AdminModelsCatalogWriter::ModelCreate { provider_id: 1 },
            AdminModelsCatalogWriter::Model { model_id: 1 },
            AdminModelsCatalogWriter::RequestPatchProvider { provider_id: 1 },
            AdminModelsCatalogWriter::RequestPatchModel { model_id: 1 },
            AdminModelsCatalogWriter::ModelRateCardGovernance { model_id: 1 },
            AdminModelsCatalogWriter::LogicalModelCreate,
            AdminModelsCatalogWriter::LogicalModel {
                logical_model_id: 1,
            },
        ];
        assert_eq!(
            writers.map(AdminModelsCatalogWriter::kind),
            [
                "provider",
                "model",
                "model",
                "request_patch_provider",
                "request_patch_model",
                "model_rate_card_governance",
                "logical_model",
                "logical_model",
            ]
        );
    }

    #[tokio::test]
    async fn catalog_writer_fences_before_work_and_publishes_a_stable_current_snapshot() {
        let database = TestDatabase::new_sqlite_default("admin-writer-fence.sqlite").await;
        let catalog = CatalogService::new(database.runtime(), true).await;
        let catalog = Arc::new(catalog);
        catalog.get_models_catalog().await.unwrap();
        let before = catalog.get_models_catalog().await.unwrap();
        let runner = Arc::new(AdminMutationRunner::new(Arc::clone(&catalog)));
        let started = Arc::new(Notify::new());
        let resume = Arc::new(Notify::new());
        let task = {
            let runner = Arc::clone(&runner);
            let started = Arc::clone(&started);
            let resume = Arc::clone(&resume);
            tokio::spawn(async move {
                runner
                    .run_models_catalog_write(
                        AdminModelsCatalogWriter::Provider { provider_id: 91 },
                        async move {
                            started.notify_one();
                            resume.notified().await;
                            Ok::<_, &'static str>(91_i64)
                        },
                        |_| true,
                        |id| ModelsCatalogCommittedResource::new("provider", *id, None),
                    )
                    .await
            })
        };
        started.notified().await;
        assert_eq!(
            catalog.models_catalog_trust_state_for_test().await,
            "mutating"
        );
        assert!(catalog.get_models_catalog().await.is_err());
        assert!(catalog.get_logical_models().await.is_err());
        assert!(catalog.get_provider_by_id(91).await.is_err());
        assert!(catalog.get_model_by_id(91).await.is_err());
        resume.notify_one();
        assert_eq!(task.await.unwrap().unwrap(), 91);
        let published = catalog.get_models_catalog().await.unwrap();
        assert!(!Arc::ptr_eq(&before, &published));

        assert!(Arc::ptr_eq(
            &published,
            &catalog.get_models_catalog().await.unwrap()
        ));
        assert_eq!(
            catalog.models_catalog_trust_state_for_test().await,
            "trusted"
        );
    }

    #[tokio::test]
    async fn catalog_writer_noop_rollback_and_caller_cancellation_recover_deterministically() {
        let database = TestDatabase::new_sqlite_default("admin-writer-recovery.sqlite").await;
        let catalog = CatalogService::new(database.runtime(), true).await;
        let catalog = Arc::new(catalog);
        catalog.get_models_catalog().await.unwrap();
        let runner = Arc::new(AdminMutationRunner::new(Arc::clone(&catalog)));

        let before_noop = catalog.get_models_catalog().await.unwrap();
        let noop = runner
            .run_models_catalog_write(
                AdminModelsCatalogWriter::Model { model_id: 92 },
                async { Ok::<_, &'static str>(92_i64) },
                |_| false,
                |id| ModelsCatalogCommittedResource::new("model", *id, None),
            )
            .await
            .unwrap();
        assert_eq!(noop, 92);
        assert!(Arc::ptr_eq(
            &before_noop,
            &catalog.get_models_catalog().await.unwrap()
        ));

        let before_rollback = catalog.get_models_catalog().await.unwrap();
        let rollback = runner
            .run_models_catalog_write(
                AdminModelsCatalogWriter::RequestPatchModel { model_id: 92 },
                async { Err::<i64, _>("rolled_back") },
                |_| true,
                |id| ModelsCatalogCommittedResource::new("request_patch_variant", *id, None),
            )
            .await;
        assert!(matches!(
            rollback,
            Err(AdminCatalogWriteError::Operation("rolled_back"))
        ));
        assert!(!Arc::ptr_eq(
            &before_rollback,
            &catalog.get_models_catalog().await.unwrap()
        ));
        assert_eq!(
            catalog.models_catalog_trust_state_for_test().await,
            "trusted"
        );

        let started = Arc::new(Notify::new());
        let resume = Arc::new(Notify::new());
        let caller = {
            let runner = Arc::clone(&runner);
            let started = Arc::clone(&started);
            let resume = Arc::clone(&resume);
            tokio::spawn(async move {
                runner
                    .run_models_catalog_write(
                        AdminModelsCatalogWriter::RequestPatchProvider { provider_id: 93 },
                        async move {
                            started.notify_one();
                            resume.notified().await;
                            Ok::<_, &'static str>(93_i64)
                        },
                        |_| true,
                        |id| {
                            ModelsCatalogCommittedResource::new("request_patch_variant", *id, None)
                        },
                    )
                    .await
            })
        };
        started.notified().await;
        caller.abort();
        resume.notify_one();
        timeout(Duration::from_secs(2), async {
            loop {
                if catalog.models_catalog_trust_state_for_test().await == "trusted" {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("detached catalog writer must finish after caller cancellation");
        catalog.get_models_catalog().await.unwrap();

        let started = Arc::new(Notify::new());
        let resume = Arc::new(Notify::new());
        let writer = {
            let runner = Arc::clone(&runner);
            let started = Arc::clone(&started);
            let resume = Arc::clone(&resume);
            tokio::spawn(async move {
                runner
                    .run_models_catalog_write(
                        AdminModelsCatalogWriter::Provider { provider_id: 94 },
                        async move {
                            started.notify_one();
                            resume.notified().await;
                            Ok::<_, &'static str>(94_i64)
                        },
                        |_| true,
                        |id| ModelsCatalogCommittedResource::new("provider", *id, None),
                    )
                    .await
            })
        };
        started.notified().await;
        let reload = {
            let catalog = Arc::clone(&catalog);
            tokio::spawn(async move { catalog.reload().await })
        };
        let clear = {
            let catalog = Arc::clone(&catalog);
            tokio::spawn(async move { catalog.clear_cache().await })
        };
        tokio::task::yield_now().await;
        assert!(!reload.is_finished());
        assert!(!clear.is_finished());
        resume.notify_one();
        timeout(Duration::from_secs(2), async {
            writer.await.unwrap().unwrap();
            reload.await.unwrap();
            clear.await.unwrap();
        })
        .await
        .expect("writer, reload and clear must share one lock without deadlock");
        catalog.get_models_catalog().await.unwrap();
    }
}
