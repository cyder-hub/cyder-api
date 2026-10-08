use super::*;
use crate::service::operation_audit::{OperationProgress, VerifiedOperationActor};
use cyder_database::operation_audit::DatabaseMutationAudit;
use cyder_domain::operation_audit::{AuditSummary, OperationKind, OperationLinks, OperationTarget};

#[derive(Clone)]
pub(super) enum ProviderCommandActor {
    Verified(VerifiedOperationActor),
    #[cfg(test)]
    HistoricalFixture,
}

#[derive(Clone)]
pub(super) enum PreparedProviderAudit {
    Required(DatabaseMutationAudit),
    #[cfg(test)]
    HistoricalFixture,
}

impl PreparedProviderAudit {
    pub(super) fn receipt(&self) -> ProviderAdminCommitReceipt {
        match self {
            Self::Required(audit) => {
                let (resource_kind, resource_id) = match audit.operation().target() {
                    OperationTarget::Provider { id } => ("provider", *id),
                    OperationTarget::ProviderCredential { id, .. } => ("provider_credential", *id),
                    _ => unreachable!("Provider commands construct only Provider targets"),
                };
                ProviderAdminCommitReceipt {
                    resource_kind,
                    resource_id,
                    revision: audit.operation().revision(),
                }
            }
            #[cfg(test)]
            Self::HistoricalFixture => ProviderAdminCommitReceipt {
                resource_kind: "fixture",
                resource_id: 0,
                revision: None,
            },
        }
    }

    pub(super) async fn record_sync(
        &self,
        runner: &AdminMutationRunner,
        report: &super::super::mutation::AdminMutationReport,
    ) -> Result<(), ProviderAdminError> {
        match self {
            Self::Required(audit) => {
                let progress =
                    OperationProgress::committed(audit.operation().clone(), audit.stage().clone())
                        .map_err(|_| ProviderAdminError::Invariant(None))?;
                if runner.record_runtime_sync(&progress, report).await.is_err() {
                    crate::warn_event!(
                        "operation_audit.runtime_stage_append_failed",
                        operation_id = audit.operation().id().get(),
                    );
                }
                // COMMITTED already exists in the business transaction. A
                // failed later append cannot undo it or fabricate sync failure.
                Ok(())
            }
            #[cfg(test)]
            Self::HistoricalFixture => Ok(()),
        }
    }
}

impl ProviderAdminService {
    pub(super) fn prepare_audit(
        &self,
        actor: &ProviderCommandActor,
        kind: OperationKind,
        target: OperationTarget,
        summary: AuditSummary,
        revision: Option<i64>,
    ) -> Result<PreparedProviderAudit, ProviderAdminError> {
        match actor {
            ProviderCommandActor::Verified(actor) => {
                let operation = self
                    .mutation_runner
                    .operation_audit()
                    .prepare(
                        actor,
                        kind,
                        target,
                        summary,
                        revision,
                        OperationLinks::default(),
                    )
                    .map_err(|_| ProviderAdminError::InvalidInput(None))?;
                Ok(PreparedProviderAudit::Required(
                    DatabaseMutationAudit::new(operation)
                        .map_err(|_| ProviderAdminError::Invariant(None))?,
                ))
            }
            #[cfg(test)]
            ProviderCommandActor::HistoricalFixture => Ok(PreparedProviderAudit::HistoricalFixture),
        }
    }

    pub(super) async fn finish_audited_effects(
        &self,
        audit: &PreparedProviderAudit,
        effects: Vec<AdminMutationEffect>,
    ) -> Result<(), ProviderAdminError> {
        let report = self.mutation_runner.execute(&effects).await;
        audit.record_sync(&self.mutation_runner, &report).await?;
        if report.has_catalog_failures() {
            Err(ProviderAdminError::RuntimeSync {
                receipt: audit.receipt(),
            })
        } else {
            Ok(())
        }
    }
}

macro_rules! provider_repository_write {
    ($audit:expr, $repo:ident, $fixture:ident, $audited:ident, ($($arg:expr),* $(,)?)) => {
        match &$audit {
            PreparedProviderAudit::Required(audit) => $repo::$audited($($arg,)* audit.clone()).await,
            #[cfg(test)]
            PreparedProviderAudit::HistoricalFixture => $repo::$fixture($($arg,)*).await,
        }
    };
}

pub(super) use provider_repository_write;
