//! Explicit admission for existing command owners. No external action is
//! retried or recovered by this layer, and loss of a result stays unknown.

use super::{
    OperationAuditService, OperationAuditServiceError, OperationProgress, VerifiedOperationActor,
};
use cyder_domain::{
    operation_audit::{
        AuditSummary, OperationKind, OperationLinks, OperationPhase, OperationResult,
        OperationTarget,
    },
    request_evidence::RequestRecordId,
};
use std::sync::Arc;

pub(crate) enum ExecutionOutcome {
    Succeeded,
    Failed(OperationResult),
    Unknown,
}

pub(crate) struct ExecutionAudit {
    service: Arc<OperationAuditService>,
    progress: Option<OperationProgress>,
}

impl ExecutionAudit {
    #[cfg(test)]
    pub(super) fn operation_id(&self) -> cyder_domain::operation_audit::OperationId {
        self.progress.as_ref().unwrap().operation().id()
    }
    pub(crate) async fn start(
        service: Arc<OperationAuditService>,
        actor: &VerifiedOperationActor,
        kind: OperationKind,
        target: OperationTarget,
        links: OperationLinks,
    ) -> Result<Self, OperationAuditServiceError> {
        let operation =
            service.prepare(actor, kind, target, AuditSummary::Execution {}, None, links)?;
        let actor = actor.clone();
        crate::service::admin::await_cancellation_safe(async move {
            let requested_id = match operation.target() {
                OperationTarget::Provider { id } => Some(*id),
                OperationTarget::Diagnostics { provider_id, .. } => Some(*provider_id),
                _ => None,
            };
            let progress = match service.begin(operation, OperationPhase::Started).await {
                Ok(progress) => progress,
                Err(error) => {
                    // This owner records the safe admission failure once when
                    // storage can still accept it. Uncertain database outcomes
                    // never become a fabricated FAILED execution result.
                    actor.mark_command_started();
                    let known = match &error {
                        OperationAuditServiceError::Repository(
                            super::OperationAuditRepositoryError::Persistence(error),
                        ) => crate::service::admin::audit::persistence_failure(error),
                        _ => Some(OperationResult::StorageUnavailable),
                    };
                    if let Some(result) = known {
                        service
                            .record_command_failure(
                                &actor,
                                kind,
                                requested_id,
                                OperationPhase::Failed,
                                result,
                            )
                            .await;
                    }
                    return Err(error);
                }
            };
            actor.mark_command_started();
            Ok(Self {
                service,
                progress: Some(progress),
            })
        })
        .await
        .map_err(|_| cyder_domain::operation_audit::OperationAuditError::InvalidState)?
    }

    pub(crate) async fn finish(
        self,
        outcome: ExecutionOutcome,
        request_id: Option<RequestRecordId>,
    ) {
        // The append is owned once a result is known, even if HTTP cancels it.
        let _ = crate::service::admin::await_cancellation_safe(async move {
            let mut guard = self;
            if let Some(progress) = guard.progress.take() {
                let (phase, result) = match outcome {
                    ExecutionOutcome::Succeeded => {
                        (OperationPhase::Succeeded, OperationResult::Completed)
                    }
                    ExecutionOutcome::Failed(result) => (OperationPhase::Failed, result),
                    ExecutionOutcome::Unknown => {
                        (OperationPhase::Unknown, OperationResult::Unknown)
                    }
                };
                append(&guard.service, progress, phase, result, request_id).await;
            }
        })
        .await;
    }
}

impl Drop for ExecutionAudit {
    fn drop(&mut self) {
        if let Some(progress) = self.progress.take() {
            let service = Arc::clone(&self.service);
            if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                runtime.spawn(async move {
                    append(
                        &service,
                        progress,
                        OperationPhase::Unknown,
                        OperationResult::Unknown,
                        None,
                    )
                    .await;
                });
            }
        }
    }
}

async fn append(
    service: &OperationAuditService,
    progress: OperationProgress,
    phase: OperationPhase,
    result: OperationResult,
    request_id: Option<RequestRecordId>,
) {
    if service
        .append_known(&progress, phase, result, request_id)
        .await
        .is_err()
    {
        crate::warn_event!(
            "operation_audit.execution_stage_append_failed",
            operation_id = progress.operation().id().get()
        );
    }
}
