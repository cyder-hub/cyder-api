//! Session-derived management actors and explicit, append-only phase work.
//! Business repositories own COMMITTED in their real transaction. Callers keep
//! their existing owned jobs for cache/security publication and known results.

pub(crate) mod command;
pub(crate) mod execution;
mod read;
pub(crate) mod sensitive_access;

use std::sync::Arc;

#[cfg(test)]
use cyder_database::operation_audit::OperationAuditRecord;
use cyder_database::{
    operation_audit::{OperationAuditRepository, OperationAuditRepositoryError},
    runtime::DatabaseRuntime,
    user_auth::AuthRequestContext,
};
use cyder_domain::{
    operation_audit::{
        AuditSummary, AuditedOperation, OperationActor, OperationAuditError, OperationBoundary,
        OperationId, OperationKind, OperationLinks, OperationPhase, OperationReadScope,
        OperationResult, OperationStage, OperationTarget,
    },
    request_evidence::RequestRecordId,
    user::{UserIdentity, UserOperation},
};
use thiserror::Error;

/// No Deserialize and no public fields: HTTP input cannot supply an actor or
/// widen the operation accepted by the current session's authorization check.
#[derive(Clone, Debug)]
pub(crate) struct VerifiedOperationActor {
    actor: OperationActor,
    permission: UserOperation,
    command_started: Arc<std::sync::atomic::AtomicBool>,
}

impl VerifiedOperationActor {
    #[cfg(test)]
    pub(crate) fn from_test_context(
        context: &AuthRequestContext,
        permission: UserOperation,
    ) -> Result<Self, OperationAuditError> {
        Self::from_authorized_context(context, permission)
    }

    pub(in crate::service) fn from_authorized_context(
        context: &AuthRequestContext,
        permission: UserOperation,
    ) -> Result<Self, OperationAuditError> {
        if !context.role.allows(permission) {
            return Err(OperationAuditError::Forbidden);
        }
        let identity = UserIdentity::try_new(context.user_id, context.username.as_str())
            .map_err(|_| OperationAuditError::InvalidId)?;
        Self::from_verified_identity(identity, context.role, permission)
    }

    /// Internal identity admission for the password + single-use recovery-code
    /// path, which has no browser session yet. Its caller verifies both factors
    /// and the repository repeats current owner/epoch checks in the transaction.
    pub(in crate::service) fn from_verified_identity(
        identity: UserIdentity,
        role: cyder_domain::user::UserRole,
        permission: UserOperation,
    ) -> Result<Self, OperationAuditError> {
        if !role.allows(permission) {
            return Err(OperationAuditError::Forbidden);
        }
        Ok(Self {
            actor: OperationActor::from_verified_identity(identity, role)?,
            permission,
            command_started: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        })
    }

    pub(crate) fn mark_command_started(&self) {
        self.command_started
            .store(true, std::sync::atomic::Ordering::Release);
    }
    pub(crate) fn command_started(&self) -> bool {
        self.command_started
            .load(std::sync::atomic::Ordering::Acquire)
    }

    pub(crate) fn actor(&self) -> &OperationActor {
        &self.actor
    }

    pub(crate) const fn permission(&self) -> UserOperation {
        self.permission
    }
}

#[derive(Debug, Error)]
pub(crate) enum OperationAuditServiceError {
    #[error(transparent)]
    Domain(#[from] OperationAuditError),
    #[error(transparent)]
    Repository(#[from] OperationAuditRepositoryError),
}

/// Explicit progress, with no editing/replacement API. The persisted previous
/// stage is checked again by the repository before each subsequent append.
#[derive(Clone, Debug)]
pub(crate) struct OperationProgress {
    operation: AuditedOperation,
    stage: OperationStage,
}

impl OperationProgress {
    pub(crate) fn committed(
        operation: AuditedOperation,
        stage: OperationStage,
    ) -> Result<Self, OperationAuditError> {
        if operation.kind().boundary() != OperationBoundary::DatabaseMutation
            || stage.phase() != OperationPhase::Committed
            || stage.sequence() != 0
            || OperationStage::first(
                &operation,
                stage.phase(),
                stage.result(),
                stage.occurred_at(),
                stage.request_id().cloned(),
            )? != stage
        {
            return Err(OperationAuditError::InvalidTransition);
        }
        Ok(Self { operation, stage })
    }

    pub(crate) fn operation(&self) -> &AuditedOperation {
        &self.operation
    }
    pub(crate) fn stage(&self) -> &OperationStage {
        &self.stage
    }
}

pub(crate) struct OperationAuditService {
    database: Arc<DatabaseRuntime>,
    #[cfg(feature = "test-support")]
    observed_actors: std::sync::Mutex<std::collections::VecDeque<(OperationActor, UserOperation)>>,
}

impl OperationAuditService {
    pub(crate) fn new(database: Arc<DatabaseRuntime>) -> Self {
        Self {
            database,
            #[cfg(feature = "test-support")]
            observed_actors: std::sync::Mutex::new(std::collections::VecDeque::new()),
        }
    }

    pub(crate) async fn settle_previous_process(&self) -> Result<(), OperationAuditServiceError> {
        let now = chrono::Utc::now().timestamp_millis();
        while OperationAuditRepository::settle_interrupted_executions(&self.database, now).await?
            == 100
        {}
        Ok(())
    }

    pub(crate) fn prepare(
        &self,
        actor: &VerifiedOperationActor,
        kind: OperationKind,
        target: OperationTarget,
        summary: AuditSummary,
        revision: Option<i64>,
        links: OperationLinks,
    ) -> Result<AuditedOperation, OperationAuditServiceError> {
        if actor.permission() != kind.permission() {
            return Err(OperationAuditError::Forbidden.into());
        }
        Ok(AuditedOperation::new(
            OperationId::new(self.database.id_generator().generate_id())?,
            actor.actor().clone(),
            kind,
            target,
            summary,
            chrono::Utc::now().timestamp_millis(),
            revision,
            links,
        )?)
    }

    /// An authenticated identity can prove a rejected request without acquiring
    /// an execution Actor or resolving the requested resource.
    pub(in crate::service) async fn record_denied_attempt(
        &self,
        actor: OperationActor,
        kind: OperationKind,
        requested_id: Option<i64>,
        result: OperationResult,
    ) {
        let persisted = async {
            let operation = AuditedOperation::denied_attempt(
                OperationId::new(self.database.id_generator().generate_id())?,
                actor,
                kind,
                OperationTarget::Unresolved {
                    target_kind: kind.target_kind(),
                    requested_id: requested_id.and_then(|id| OperationId::new(id).ok()),
                },
                AuditSummary::Attempt {},
                chrono::Utc::now().timestamp_millis(),
                None,
                OperationLinks::default(),
            )?;
            let stage = OperationStage::first(
                &operation,
                OperationPhase::Denied,
                result,
                operation.occurred_at(),
                None,
            )?;
            OperationAuditRepository::record_stage(&self.database, operation, stage).await?;
            Ok::<_, OperationAuditServiceError>(())
        }
        .await;
        if persisted.is_err() {
            crate::warn_event!("operation_audit.failed_attempt_append_failed");
        }
    }

    /// Failure evidence does not establish resource existence or ownership and
    /// cannot become COMMITTED. The caller supplies only a closed result code.
    pub(crate) async fn record_command_failure(
        &self,
        actor: &VerifiedOperationActor,
        kind: OperationKind,
        requested_id: Option<i64>,
        phase: OperationPhase,
        result: OperationResult,
    ) {
        if phase == OperationPhase::Denied {
            self.record_denied_attempt(actor.actor().clone(), kind, requested_id, result)
                .await;
            return;
        }
        let persisted = async {
            let operation = self.prepare(
                actor,
                kind,
                OperationTarget::Unresolved {
                    target_kind: kind.target_kind(),
                    requested_id: requested_id.and_then(|id| OperationId::new(id).ok()),
                },
                AuditSummary::Attempt {},
                None,
                OperationLinks::default(),
            )?;
            let stage =
                OperationStage::first(&operation, phase, result, operation.occurred_at(), None)?;
            OperationAuditRepository::record_stage(&self.database, operation, stage).await?;
            Ok::<_, OperationAuditServiceError>(())
        }
        .await;
        if persisted.is_err() {
            crate::warn_event!("operation_audit.failed_attempt_append_failed");
        }
    }

    pub(crate) async fn begin(
        &self,
        operation: AuditedOperation,
        phase: OperationPhase,
    ) -> Result<OperationProgress, OperationAuditServiceError> {
        let result = match phase {
            OperationPhase::Started | OperationPhase::ReadStarted => OperationResult::Accepted,
            OperationPhase::AccessAuthorized => OperationResult::Authorized,
            _ => return Err(OperationAuditError::InvalidTransition.into()),
        };
        let stage = OperationStage::first(
            &operation,
            phase,
            result,
            chrono::Utc::now().timestamp_millis(),
            None,
        )?;
        OperationAuditRepository::record_stage(&self.database, operation.clone(), stage.clone())
            .await?;
        Ok(OperationProgress { operation, stage })
    }

    pub(crate) async fn append_known(
        &self,
        previous: &OperationProgress,
        phase: OperationPhase,
        result: OperationResult,
        request_id: Option<RequestRecordId>,
    ) -> Result<OperationProgress, OperationAuditServiceError> {
        let stage = previous.stage.follow(
            phase,
            result,
            chrono::Utc::now().timestamp_millis(),
            request_id,
        )?;
        OperationAuditRepository::record_stage(
            &self.database,
            previous.operation.clone(),
            stage.clone(),
        )
        .await?;
        Ok(OperationProgress {
            operation: previous.operation.clone(),
            stage,
        })
    }

    #[cfg(test)]
    pub(crate) async fn get(
        &self,
        actor: &VerifiedOperationActor,
        id: OperationId,
    ) -> Result<Option<OperationAuditRecord>, OperationAuditServiceError> {
        Ok(OperationAuditRepository::get(
            &self.database,
            id,
            OperationReadScope::from_verified_actor(actor.actor().clone()),
        )
        .await?)
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn observe_verified_actor(&self, actor: &VerifiedOperationActor) {
        let mut observed = self.observed_actors.lock().unwrap();
        if observed.len() == 8 {
            observed.pop_front();
        }
        observed.push_back((actor.actor().clone(), actor.permission()));
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn take_observed_actors(&self) -> Vec<(OperationActor, UserOperation)> {
        self.observed_actors.lock().unwrap().drain(..).collect()
    }
}

#[cfg(test)]
mod tests;
