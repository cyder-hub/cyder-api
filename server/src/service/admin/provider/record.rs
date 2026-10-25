use super::*;
use cyder_domain::operation_audit::records::*;

pub(super) fn failure(error: &ProviderAdminError) -> ResultFailure {
    match error {
        ProviderAdminError::RevisionConflict { .. }
        | ProviderAdminError::CredentialRevisionConflict { .. } => {
            ResultFailure::Failed(FailureReason::Conflict)
        }
        ProviderAdminError::NotFound(_) => ResultFailure::Failed(FailureReason::NotFound),
        ProviderAdminError::LogicalModelReferences { .. }
        | ProviderAdminError::InvalidInput(_)
        | ProviderAdminError::PermissionDenied => {
            ResultFailure::Failed(FailureReason::BusinessRejected)
        }
        ProviderAdminError::CredentialUnavailable => {
            ResultFailure::Failed(FailureReason::ExecutionFailed)
        }
        ProviderAdminError::RuntimeSync { .. } => {
            ResultFailure::PostCommit(PostCommitFailure::CacheSynchronizationFailed)
        }
        ProviderAdminError::RuntimeRefreshFailed => {
            ResultFailure::Unknown(UnknownReason::CompletionLost)
        }
        ProviderAdminError::Persistence(error) => ResultFailure::persistence(error),
        ProviderAdminError::Invariant(_) => {
            ResultFailure::Unknown(UnknownReason::ResultUnavailable)
        }
    }
}

pub(super) fn provider(
    before: Option<(&str, bool, i64)>,
    after: &ProviderAggregate,
) -> Result<Changes, RecordError> {
    let mut changes = Changes::default();
    let old_name = before.map(|row| row.0.to_owned());
    if old_name.as_deref() != Some(after.name.as_str()) {
        changes.fields.push(FieldChange::Name(ValueChange {
            before: old_name,
            after: Some(after.name.clone()),
        }));
    }
    let enabled = before.map(|row| row.1);
    if enabled != Some(after.is_enabled) {
        changes.fields.push(FieldChange::Enabled(ValueChange {
            before: enabled,
            after: Some(after.is_enabled),
        }));
    }
    let version = before.map(|row| row.2);
    if version != Some(after.current_version_id) {
        changes.versions.push(VersionReference::Advanced {
            version_kind: VersionKind::Provider,
            before: version.map(EntityId::new).transpose()?,
            after: EntityId::new(after.current_version_id)?,
        });
    }
    if before.is_none() {
        changes.fields.push(FieldChange::ProviderKey(ValueChange {
            before: None,
            after: Some(after.provider_key.clone()),
        }));
        changes.lifecycle.push(LifecycleChange::Created);
    }
    Ok(changes)
}

pub(super) fn credential(
    before: Option<&ProviderCredentialSummary>,
    after: &ProviderCredentialSummary,
) -> Result<Changes, RecordError> {
    let mut changes = Changes {
        owner: Some(RelatedOwner::Provider(EntityId::new(after.provider_id)?)),
        ..Default::default()
    };
    let enabled = before.map(|row| row.is_enabled);
    if enabled != Some(after.is_enabled) {
        changes.fields.push(FieldChange::Enabled(ValueChange {
            before: enabled,
            after: Some(after.is_enabled),
        }));
    }
    if before.is_some_and(|row| row.description != after.description) {
        changes.fields.push(FieldChange::DescriptionEdited);
    }
    if before.is_none() {
        changes.lifecycle.push(LifecycleChange::Created);
        changes.secrets.push(SecretChange {
            field: SecretField::ProviderCredential,
            action: SecretAction::Set,
        });
    }
    Ok(changes)
}
