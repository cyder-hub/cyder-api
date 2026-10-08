use crate::service::operation_audit::{OperationProgress, VerifiedOperationActor};
use cyder_database::operation_audit::DatabaseMutationAudit;
use cyder_domain::operation_audit::{
    AuditSummary, OperationKind, OperationLinks, OperationPhase, OperationResult, OperationTarget,
};

use super::mutation::AdminMutationRunner;

/// The fixture branch is absent from the product binary. A production command
/// always carries the actor frozen by the current route's authorization check.
#[derive(Clone)]
pub(crate) enum MutationCommandActor {
    Verified(VerifiedOperationActor),
    #[cfg(test)]
    HistoricalFixture,
}

#[derive(Clone)]
pub(crate) enum PreparedMutationAudit {
    Required(DatabaseMutationAudit),
    #[cfg(test)]
    HistoricalFixture,
}

impl MutationCommandActor {
    pub(crate) fn prepare(
        &self,
        runner: &AdminMutationRunner,
        kind: OperationKind,
        target: OperationTarget,
        summary: AuditSummary,
        revision: Option<i64>,
        links: OperationLinks,
    ) -> Result<PreparedMutationAudit, crate::service::operation_audit::OperationAuditServiceError>
    {
        self.prepare_with_service(
            runner.operation_audit(),
            kind,
            target,
            summary,
            revision,
            links,
        )
    }

    pub(crate) fn prepare_with_service(
        &self,
        service: &crate::service::operation_audit::OperationAuditService,
        kind: OperationKind,
        target: OperationTarget,
        summary: AuditSummary,
        revision: Option<i64>,
        links: OperationLinks,
    ) -> Result<PreparedMutationAudit, crate::service::operation_audit::OperationAuditServiceError>
    {
        match self {
            Self::Verified(actor) => {
                let operation = service.prepare(actor, kind, target, summary, revision, links)?;
                Ok(PreparedMutationAudit::Required(DatabaseMutationAudit::new(
                    operation,
                )?))
            }
            #[cfg(test)]
            Self::HistoricalFixture => Ok(PreparedMutationAudit::HistoricalFixture),
        }
    }
}

impl PreparedMutationAudit {
    /// The existing owner calls this after actual synchronization. An append
    /// failure leaves the durable COMMITTED fact; it cannot invent a rollback
    /// or change the command's known runtime result.
    pub(crate) async fn record_sync(&self, runner: &AdminMutationRunner, synchronized: bool) {
        self.record_sync_with_service(runner.operation_audit(), synchronized)
            .await;
    }
    pub(crate) async fn record_sync_with_service(
        &self,
        service: &crate::service::operation_audit::OperationAuditService,
        synchronized: bool,
    ) {
        match self {
            Self::Required(audit) => {
                let progress =
                    OperationProgress::committed(audit.operation().clone(), audit.stage().clone())
                        .expect("DatabaseMutationAudit seals a valid first COMMITTED stage");
                let (phase, result) = if synchronized {
                    (
                        OperationPhase::RuntimeSynchronized,
                        OperationResult::Completed,
                    )
                } else {
                    (
                        OperationPhase::CommittedSyncFailed,
                        OperationResult::RuntimeSyncFailed,
                    )
                };
                if service
                    .append_known(&progress, phase, result, None)
                    .await
                    .is_err()
                {
                    crate::warn_event!(
                        "operation_audit.runtime_stage_append_failed",
                        operation_id = audit.operation().id().get(),
                    );
                }
            }
            #[cfg(test)]
            Self::HistoricalFixture => {}
        }
    }
}

macro_rules! audited_repository_write {
    ($audit:expr, $repo:ident, $fixture:ident, $audited:ident, ($($arg:expr),* $(,)?)) => {
        match &$audit {
            $crate::service::admin::audit::PreparedMutationAudit::Required(audit) => {
                $repo::$audited($($arg,)* audit.clone()).await
            }
            #[cfg(test)]
            $crate::service::admin::audit::PreparedMutationAudit::HistoricalFixture => {
                $repo::$fixture($($arg,)*).await
            }
        }
    };
}

pub(crate) use audited_repository_write;

pub(crate) async fn record_failed_command<T, E, F>(
    runner: &AdminMutationRunner,
    actor: &VerifiedOperationActor,
    kind: OperationKind,
    requested_id: Option<i64>,
    future: F,
    classify: impl FnOnce(&E) -> Option<OperationResult>,
) -> Result<T, E>
where
    F: std::future::Future<Output = Result<T, E>>,
{
    let outcome = future.await;
    if let Err(error) = &outcome {
        if let Some(result) = classify(error) {
            runner
                .operation_audit()
                .record_command_failure(actor, kind, requested_id, OperationPhase::Failed, result)
                .await;
        }
    }
    outcome
}

pub(crate) fn persistence_failure(
    error: &cyder_database::error::PersistenceError,
) -> Option<OperationResult> {
    use cyder_database::error::PersistenceError;
    match error {
        PersistenceError::NotFound(_) => Some(OperationResult::NotFound),
        PersistenceError::ParamInvalid(_) => Some(OperationResult::InvalidInput),
        PersistenceError::DatabaseDup(_) => Some(OperationResult::Conflict),
        PersistenceError::ResultChannelClosed
        | PersistenceError::OperationDeadlineExceeded { .. }
        | PersistenceError::Execution { .. } => None,
        _ => Some(OperationResult::StorageUnavailable),
    }
}

/// The caller owns a bounded loop; only its started child belongs to the
/// catalog writer. Cancelling the loop must not start additional children.
pub(crate) struct BatchAudit {
    service: std::sync::Arc<crate::service::operation_audit::OperationAuditService>,
    progress: Option<OperationProgress>,
}

impl BatchAudit {
    pub(crate) async fn start(
        actor: &MutationCommandActor,
        runner: &AdminMutationRunner,
        kind: OperationKind,
        target: OperationTarget,
        item_count: usize,
    ) -> Result<Self, crate::service::operation_audit::OperationAuditServiceError> {
        let service = runner.operation_audit().clone();
        match actor {
            MutationCommandActor::Verified(actor) => {
                let operation = service.prepare(
                    actor,
                    kind,
                    target,
                    AuditSummary::Batch {
                        item_count: u32::try_from(item_count).map_err(|_| {
                            cyder_domain::operation_audit::OperationAuditError::InvalidState
                        })?,
                    },
                    None,
                    OperationLinks::default(),
                )?;
                super::await_cancellation_safe(async move {
                    let progress = service.begin(operation, OperationPhase::Started).await?;
                    Ok(Self {
                        service,
                        progress: Some(progress),
                    })
                })
                .await
                .map_err(|_| cyder_domain::operation_audit::OperationAuditError::InvalidState)?
            }
            #[cfg(test)]
            MutationCommandActor::HistoricalFixture => Ok(Self {
                service,
                progress: None,
            }),
        }
    }

    pub(crate) fn child_links(&self) -> OperationLinks {
        OperationLinks {
            parent_operation_id: self.progress.as_ref().map(|value| value.operation().id()),
            request_id: None,
        }
    }

    pub(crate) async fn finish(self, failure: Option<OperationResult>) {
        // Ownership includes the known terminal append even if its caller
        // disconnects after receiving every child result.
        let _ = super::await_cancellation_safe(async move {
            let mut guard = self;
            if let Some(progress) = guard.progress.take() {
                let (phase, result) = failure.map_or(
                    (OperationPhase::Succeeded, OperationResult::Completed),
                    |result| (OperationPhase::Failed, result),
                );
                if guard
                    .service
                    .append_known(&progress, phase, result, None)
                    .await
                    .is_err()
                {
                    crate::warn_event!(
                        "operation_audit.batch_stage_append_failed",
                        operation_id = progress.operation().id().get(),
                    );
                }
            }
        })
        .await;
    }
}

impl Drop for BatchAudit {
    fn drop(&mut self) {
        if let Some(progress) = self.progress.take() {
            let service = self.service.clone();
            if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                runtime.spawn(async move {
                    if service
                        .append_known(
                            &progress,
                            OperationPhase::Unknown,
                            OperationResult::Unknown,
                            None,
                        )
                        .await
                        .is_err()
                    {
                        crate::warn_event!(
                            "operation_audit.batch_stage_append_failed",
                            operation_id = progress.operation().id().get(),
                        );
                    }
                });
            }
        }
    }
}

pub(crate) fn catalog_failure(
    error: &cyder_database::catalog_v2::CatalogV2PersistenceError,
) -> Option<OperationResult> {
    use cyder_database::catalog_v2::CatalogV2PersistenceError;
    match error {
        CatalogV2PersistenceError::Persistence(error) => persistence_failure(error),
        CatalogV2PersistenceError::RevisionConflict => Some(OperationResult::Conflict),
        CatalogV2PersistenceError::Inconsistent => Some(OperationResult::StorageUnavailable),
        CatalogV2PersistenceError::InvalidBinding => Some(OperationResult::InvalidInput),
    }
}

pub(crate) fn public_name_failure(
    error: &cyder_database::logical_public_name::LogicalPublicNameRepositoryError,
) -> Option<OperationResult> {
    use cyder_database::logical_public_name::LogicalPublicNameRepositoryError;
    match error {
        LogicalPublicNameRepositoryError::Persistence(error) => persistence_failure(error),
        LogicalPublicNameRepositoryError::Database { .. } => {
            Some(OperationResult::StorageUnavailable)
        }
        LogicalPublicNameRepositoryError::StateConflict { .. }
        | LogicalPublicNameRepositoryError::ProjectedStateConflict { .. }
        | LogicalPublicNameRepositoryError::NameConflict { .. }
        | LogicalPublicNameRepositoryError::RegistryTransition { .. } => {
            Some(OperationResult::Conflict)
        }
        LogicalPublicNameRepositoryError::MutationRootNotFound { .. } => {
            Some(OperationResult::NotFound)
        }
        LogicalPublicNameRepositoryError::Impact(_)
        | LogicalPublicNameRepositoryError::Fingerprint(_)
        | LogicalPublicNameRepositoryError::UnsupportedContractVersion { .. } => {
            Some(OperationResult::InvalidInput)
        }
    }
}
