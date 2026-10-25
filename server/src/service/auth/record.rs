use super::{CredentialMutationError, UserSecurityCommand, UserSecurityMutationError};
use crate::service::operation_audit::ResultFailure;
use cyder_database::user_auth::{
    CreatedAuthenticatedUser, UserAuthRepositoryError, UserSecurityMutationResult,
};
use cyder_domain::operation_audit::records::*;

pub(crate) fn repository_failure(error: &UserAuthRepositoryError) -> ResultFailure {
    use UserAuthRepositoryError as E;
    match error {
        E::UsernameConflict
        | E::AdminNameConflict
        | E::AlreadyInitialized
        | E::SessionConflict
        | E::CredentialRevisionConflict
        | E::UserRevisionConflict => ResultFailure::Failed(FailureReason::Conflict),
        E::NotFound(_) => ResultFailure::Failed(FailureReason::NotFound),
        E::InvalidUser(_)
        | E::InvalidCredential(_)
        | E::InvalidAmount(_)
        | E::InvalidSession
        | E::AdministratorTarget => ResultFailure::Failed(FailureReason::BusinessRejected),
        E::Runtime(error) => ResultFailure::persistence(error),
        E::InjectedFailure(_) => ResultFailure::Failed(FailureReason::ExecutionFailed),
        E::Database(_) | E::Inconsistent => {
            ResultFailure::Unknown(UnknownReason::CommitUnconfirmed)
        }
    }
}
pub(crate) fn credential_failure(error: &CredentialMutationError) -> ResultFailure {
    match error {
        CredentialMutationError::Repository(error) => repository_failure(error),
        CredentialMutationError::PermissionDenied | CredentialMutationError::InvalidInput => {
            ResultFailure::Failed(FailureReason::BusinessRejected)
        }
        CredentialMutationError::Busy | CredentialMutationError::Unavailable => {
            ResultFailure::Failed(FailureReason::ExecutionFailed)
        }
        CredentialMutationError::CommittedButUnpublished { .. } => {
            ResultFailure::PostCommit(PostCommitFailure::CacheSynchronizationFailed)
        }
        CredentialMutationError::OutcomeUnknown { .. } => {
            ResultFailure::Unknown(UnknownReason::CompletionLost)
        }
    }
}
pub(super) fn security_failure(error: &UserSecurityMutationError) -> ResultFailure {
    match error {
        UserSecurityMutationError::Repository(error) => repository_failure(error),
        UserSecurityMutationError::InvalidInput | UserSecurityMutationError::Authorization(_) => {
            ResultFailure::Failed(FailureReason::BusinessRejected)
        }
        UserSecurityMutationError::CommittedButUnpublished { .. } => {
            ResultFailure::PostCommit(PostCommitFailure::CacheSynchronizationFailed)
        }
        UserSecurityMutationError::OutcomeUnknown { .. } => {
            ResultFailure::Unknown(UnknownReason::CommitUnconfirmed)
        }
    }
}
pub(super) fn created(created: &CreatedAuthenticatedUser) -> Result<Changes, RecordError> {
    let user = &created.user;
    Ok(Changes {
        fields: vec![
            FieldChange::Nickname(ValueChange {
                before: None,
                after: Some(user.nickname().into()),
            }),
            FieldChange::Role(ValueChange {
                before: None,
                after: Some(user.role()),
            }),
            FieldChange::Enabled(ValueChange {
                before: None,
                after: Some(user.is_enabled()),
            }),
        ],
        sets: created
            .default_group_id
            .map(|id| {
                EntityId::new(id).map(|id| {
                    vec![SetFieldChange::UserGroups(SetChange {
                        added: vec![id],
                        removed: vec![],
                    })]
                })
            })
            .transpose()?
            .unwrap_or_default(),
        lifecycle: vec![LifecycleChange::Created],
        secrets: vec![SecretChange {
            field: SecretField::UserPassword,
            action: SecretAction::Set,
        }],
        ..Default::default()
    })
}
pub(super) fn password_reset(previously_had_password: bool) -> Changes {
    Changes {
        lifecycle: vec![LifecycleChange::SessionsInvalidated],
        secrets: vec![SecretChange {
            field: SecretField::UserPassword,
            action: if previously_had_password {
                SecretAction::Replaced
            } else {
                SecretAction::Set
            },
        }],
        ..Default::default()
    }
}
pub(super) fn security(
    command: UserSecurityCommand,
    result: &UserSecurityMutationResult,
) -> Result<Changes, RecordError> {
    let mut changes = Changes {
        lifecycle: vec![LifecycleChange::SessionsInvalidated],
        ..Default::default()
    };
    match command {
        UserSecurityCommand::ChangeRole(_) => changes.fields.push(FieldChange::Role(ValueChange {
            before: Some(result.previous_role),
            after: Some(result.role),
        })),
        UserSecurityCommand::ClearTotp => changes.secrets.push(SecretChange {
            field: SecretField::UserTotp,
            action: SecretAction::Cleared,
        }),
    }
    Ok(changes)
}
