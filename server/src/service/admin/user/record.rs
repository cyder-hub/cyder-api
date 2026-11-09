use super::*;
use cyder_domain::operation_audit::records::*;

pub(super) fn failure(error: &UserAdminError) -> ResultFailure {
    match error {
        UserAdminError::Credential(error) => {
            crate::service::auth::record::credential_failure(error)
        }
        UserAdminError::Plan(error) => plan_failure(error),
        UserAdminError::Policy(UserPolicyUpdateError::Repository(error))
        | UserAdminError::Repository(error) => repository_failure(error),
        UserAdminError::InvalidInput(_)
        | UserAdminError::Money(_)
        | UserAdminError::PermissionDenied => {
            ResultFailure::Failed(FailureReason::BusinessRejected)
        }
        UserAdminError::Persistence(error) => ResultFailure::persistence(error),
        #[cfg(test)]
        UserAdminError::CommittedButUnpublished { .. } => {
            ResultFailure::PostCommit(PostCommitFailure::CacheSynchronizationFailed)
        }
        UserAdminError::Policy(UserPolicyUpdateError::CommittedButUnpublished { .. }) => {
            ResultFailure::PostCommit(PostCommitFailure::CacheSynchronizationFailed)
        }
        UserAdminError::SavedUser { failure, .. }
        | UserAdminError::SavedCommand { failure, .. } => {
            ResultFailure::PostCommit(match failure {
                UserSavedFailure::ResultRead => PostCommitFailure::ResultReadFailed,
                UserSavedFailure::Publication => PostCommitFailure::CacheSynchronizationFailed,
            })
        }
        UserAdminError::SecretProtection | UserAdminError::SecretUnavailable => {
            ResultFailure::Failed(FailureReason::ExecutionFailed)
        }
        UserAdminError::MutationTask => ResultFailure::Unknown(UnknownReason::CompletionLost),
        _ => ResultFailure::Unknown(UnknownReason::ResultUnavailable),
    }
}
fn repository_failure(error: &UserRepositoryError) -> ResultFailure {
    use UserRepositoryError as E;
    use cyder_database::user_admission_policy::UserAdmissionPolicyRepositoryError as A;
    match error {
        E::Plan(error) => plan_failure(error),
        E::AdjustmentConflict
        | E::RevisionConflict
        | E::UsernameConflict
        | E::KeyConflict
        | E::Admission(A::RevisionConflict) => ResultFailure::Failed(FailureReason::Conflict),
        E::NotFound(_) => ResultFailure::Failed(FailureReason::NotFound),
        E::InvalidUser(_)
        | E::InvalidAmount(_)
        | E::InvalidKey(_)
        | E::KeyLimitExceeded { .. }
        | E::InvalidSearch(_)
        | E::Admission(A::Invalid(_)) => ResultFailure::Failed(FailureReason::BusinessRejected),
        E::Runtime(error) | E::Admission(A::Runtime(error)) => ResultFailure::persistence(error),
        E::Database(_) | E::Admission(A::Database(_)) => {
            ResultFailure::Unknown(UnknownReason::CommitUnconfirmed)
        }
        E::Inconsistent | E::Admission(A::Inconsistent(_)) => {
            ResultFailure::Unknown(UnknownReason::ResultUnavailable)
        }
    }
}

pub(super) fn user_update(
    before: &cyder_database::user::UserSnapshot,
    after: &cyder_database::user::UserUpdateResult,
) -> Result<Changes, RecordError> {
    use cyder_domain::operation_audit::records::*;
    let mut changes = Changes::default();
    if before.user.nickname() != after.user.nickname() {
        changes.fields.push(FieldChange::Nickname(ValueChange {
            before: Some(before.user.nickname().into()),
            after: Some(after.user.nickname().into()),
        }));
    }
    if before.user.is_enabled() != after.user.is_enabled() {
        changes.fields.push(FieldChange::Enabled(ValueChange {
            before: Some(before.user.is_enabled()),
            after: Some(after.user.is_enabled()),
        }));
        if !after.user.is_enabled() {
            changes.lifecycle.push(LifecycleChange::SessionsInvalidated);
        }
    }
    let old = before.admission_policy.governance();
    let new = after.admission_policy.governance();
    if old.rate_limit_rpm() != new.rate_limit_rpm() {
        changes.fields.push(FieldChange::AdmissionRpm(ValueChange {
            before: old.rate_limit_rpm().map(|n| n as u32),
            after: new.rate_limit_rpm().map(|n| n as u32),
        }));
    }
    if old.max_concurrent_requests() != new.max_concurrent_requests() {
        changes
            .fields
            .push(FieldChange::AdmissionConcurrency(ValueChange {
                before: old.max_concurrent_requests().map(|n| n as u32),
                after: new.max_concurrent_requests().map(|n| n as u32),
            }));
    }
    Ok(changes)
}

fn plan_failure(
    error: &cyder_database::credit_replenishment::PlanRepositoryError,
) -> ResultFailure {
    use cyder_database::credit_replenishment::PlanRepositoryError as E;
    match error {
        E::Domain(cyder_domain::credit::wallet::CreditError::Conflict) => {
            ResultFailure::Failed(FailureReason::Conflict)
        }
        E::Domain(_) => ResultFailure::Failed(FailureReason::BusinessRejected),
        E::UserNotFound(_) | E::PlanNotFound(_) => ResultFailure::Failed(FailureReason::NotFound),
        E::Persistence(error) => ResultFailure::persistence(error),
        E::Database(_) => ResultFailure::Unknown(UnknownReason::CommitUnconfirmed),
    }
}
pub(super) fn plan(
    write: &cyder_database::credit_replenishment::PlanMutation,
) -> Result<Changes, RecordError> {
    let mut changes = Changes::default();
    let version = write.snapshot.version.id();
    if write.previous_version_id != Some(version) {
        changes.versions.push(VersionReference::Advanced {
            version_kind: VersionKind::UserPlan,
            before: write.previous_version_id.map(EntityId::new).transpose()?,
            after: EntityId::new(version)?,
        });
    }
    if write.previous_enabled != Some(write.snapshot.plan.enabled()) {
        changes.fields.push(FieldChange::Enabled(ValueChange {
            before: write.previous_enabled,
            after: Some(write.snapshot.plan.enabled()),
        }));
    }
    if write.previous_version_id.is_none() {
        changes.lifecycle.push(LifecycleChange::Created);
    }
    if let Some(cycle) = &write.cycle {
        changes.financial.push(FinancialReference::PlanGrant {
            cycle_id: EntityId::new(cycle.id())?,
            transaction_id: EntityId::new(write.transaction_id.ok_or(RecordError::InvalidChange)?)?,
        });
    }
    Ok(changes)
}
