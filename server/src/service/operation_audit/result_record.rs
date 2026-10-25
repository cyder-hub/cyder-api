//! Selected command facts held only until its one final, best-effort write.
use super::{OperationAuditService, VerifiedOperationActor};
use cyder_domain::operation_audit::records::*;
use std::sync::{Arc, Mutex};

enum CapturedResult {
    Applied(Option<EntityId>, Changes),
    Noop,
}
#[derive(Clone, Default)]
pub(crate) struct CommittedChanges(Arc<Mutex<Option<Result<CapturedResult, RecordError>>>>);

impl CommittedChanges {
    /// Call only after the repository has returned its actual committed value.
    pub(crate) fn applied(
        &self,
        target_id: Option<i64>,
        build: impl FnOnce() -> Result<Changes, RecordError>,
    ) {
        let selected = target_id
            .map(EntityId::new)
            .transpose()
            .and_then(|id| build().map(|changes| CapturedResult::Applied(id, changes)));
        *self.0.lock().unwrap() = Some(selected);
    }
    pub(crate) fn noop(&self) {
        *self.0.lock().unwrap() = Some(Ok(CapturedResult::Noop));
    }
}

pub(crate) enum ResultFailure {
    Failed(FailureReason),
    Unknown(UnknownReason),
    PostCommit(PostCommitFailure),
}
impl ResultFailure {
    pub(crate) fn persistence(error: &cyder_database::error::PersistenceError) -> Self {
        use cyder_database::error::PersistenceError as E;
        match error {
            E::ParamInvalid(_) => Self::Failed(FailureReason::BusinessRejected),
            E::DatabaseDup(_) => Self::Failed(FailureReason::Conflict),
            E::NotFound(_) => Self::Failed(FailureReason::NotFound),
            E::ShuttingDown
            | E::QueueFull { .. }
            | E::AcquireTimeout { .. }
            | E::PoolAcquire { .. }
            | E::SqliteBusy(_) => Self::Failed(FailureReason::DatabaseFailure),
            _ => Self::Unknown(UnknownReason::CommitUnconfirmed),
        }
    }
}

pub(crate) struct ResultRecord {
    service: Arc<OperationAuditService>,
    actor_user_id: i64,
    permission: cyder_domain::user::UserOperation,
    kind: OperationKind,
    target_id: Option<i64>,
    pub(crate) committed: CommittedChanges,
}

impl ResultRecord {
    pub(crate) fn new(
        service: Arc<OperationAuditService>,
        actor: &VerifiedOperationActor,
        kind: OperationKind,
        target_id: Option<i64>,
    ) -> Self {
        Self {
            service,
            actor_user_id: actor.actor().user_id(),
            permission: actor.permission(),
            kind,
            target_id,
            committed: Default::default(),
        }
    }

    pub(crate) async fn finish(self, failure: Option<ResultFailure>) {
        let captured = self.committed.0.lock().unwrap().take();
        self.service
            .record_result(|| {
                if self.permission != self.kind.permission() {
                    return Err(RecordError::ContentMismatch);
                }
                let (target_id, outcome) = match captured {
                    Some(Ok(CapturedResult::Applied(id, changes))) => (
                        id,
                        SingleOutcome::Applied {
                            changes,
                            post_commit_failure: failure.map(|error| match error {
                                ResultFailure::PostCommit(reason) => reason,
                                _ => PostCommitFailure::ResultReadFailed,
                            }),
                        },
                    ),
                    Some(Ok(CapturedResult::Noop)) => return Ok(None),
                    Some(Err(error)) => return Err(error),
                    None => (
                        self.target_id.map(EntityId::new).transpose()?,
                        match failure {
                            Some(ResultFailure::Failed(reason)) => SingleOutcome::Failed(reason),
                            Some(ResultFailure::Unknown(reason)) => SingleOutcome::Unknown {
                                reason,
                                known_changes: None,
                            },
                            Some(ResultFailure::PostCommit(_)) => SingleOutcome::Unknown {
                                reason: UnknownReason::ResultUnavailable,
                                known_changes: None,
                            },
                            None => return Err(RecordError::InvalidDetail),
                        },
                    ),
                };
                RecordContext {
                    id: EntityId::new(self.service.database.id_generator().generate_id())?,
                    occurred_at: chrono::Utc::now().timestamp_millis(),
                    actor_user_id: EntityId::new(self.actor_user_id)?,
                    operation_kind: self.kind,
                    target: RecordTarget {
                        kind: self.kind.target_kind(),
                        id: target_id,
                    },
                }
                .finish(outcome)
            })
            .await;
    }

    pub(crate) async fn finish_batch(self, items: Vec<Result<BatchItem, RecordError>>) {
        self.service
            .record_result(|| {
                if !self.kind.is_batch() || self.permission != self.kind.permission() {
                    return Err(RecordError::ContentMismatch);
                }
                RecordContext {
                    id: EntityId::new(self.service.database.id_generator().generate_id())?,
                    occurred_at: chrono::Utc::now().timestamp_millis(),
                    actor_user_id: EntityId::new(self.actor_user_id)?,
                    operation_kind: self.kind,
                    target: RecordTarget {
                        kind: self.kind.target_kind(),
                        id: self.target_id.map(EntityId::new).transpose()?,
                    },
                }
                .finish_batch(items.into_iter().collect::<Result<Vec<_>, _>>()?)
                .map(Some)
            })
            .await;
    }

    pub(crate) async fn finish_reveal(self, failure: Option<ResultFailure>) {
        self.service
            .record_result(|| {
                if !self.kind.is_reveal() || self.permission != self.kind.permission() {
                    return Err(RecordError::ContentMismatch);
                }
                let outcome = match failure {
                    None => SingleOutcome::SecretReleased,
                    Some(ResultFailure::Failed(reason)) => SingleOutcome::Failed(reason),
                    Some(ResultFailure::Unknown(reason)) => SingleOutcome::Unknown {
                        reason,
                        known_changes: None,
                    },
                    Some(ResultFailure::PostCommit(_)) => SingleOutcome::Unknown {
                        reason: UnknownReason::ResultUnavailable,
                        known_changes: None,
                    },
                };
                RecordContext {
                    id: EntityId::new(self.service.database.id_generator().generate_id())?,
                    occurred_at: chrono::Utc::now().timestamp_millis(),
                    actor_user_id: EntityId::new(self.actor_user_id)?,
                    operation_kind: self.kind,
                    target: RecordTarget {
                        kind: self.kind.target_kind(),
                        id: self.target_id.map(EntityId::new).transpose()?,
                    },
                }
                .finish(outcome)
            })
            .await;
    }
}
