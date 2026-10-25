use super::*;

pub(super) fn failure(error: &LogicalModelAdminError) -> ResultFailure {
    match error {
        LogicalModelAdminError::RevisionConflict { .. }
        | LogicalModelAdminError::Contract(CapabilityLogicalModelError::RevisionConflict)
        | LogicalModelAdminError::Persistence(CatalogV2PersistenceError::RevisionConflict) => {
            ResultFailure::Failed(FailureReason::Conflict)
        }
        LogicalModelAdminError::Persistence(CatalogV2PersistenceError::Persistence(error)) => {
            ResultFailure::persistence(error)
        }
        LogicalModelAdminError::RuntimeSync { .. } => {
            ResultFailure::PostCommit(PostCommitFailure::CacheSynchronizationFailed)
        }
        LogicalModelAdminError::Internal | LogicalModelAdminError::Access(_) => {
            ResultFailure::Unknown(UnknownReason::CompletionLost)
        }
        LogicalModelAdminError::Persistence(CatalogV2PersistenceError::Inconsistent) => {
            ResultFailure::Unknown(UnknownReason::ResultUnavailable)
        }
        _ => ResultFailure::Failed(FailureReason::BusinessRejected),
    }
}

pub(super) fn changes(
    before: Option<&VersionedCapabilityLogicalModel>,
    after: &LogicalModelView,
) -> Result<Changes, RecordError> {
    let mut changes = Changes::default();
    let name = before.map(|row| row.current.public_name.clone());
    if name.as_deref() != Some(after.public_name.as_str()) {
        changes.fields.push(FieldChange::PublicName(ValueChange {
            before: name,
            after: Some(after.public_name.clone()),
        }));
    }
    let enabled = before.map(|row| row.current.is_enabled);
    if enabled != Some(after.is_enabled) {
        changes.fields.push(FieldChange::Enabled(ValueChange {
            before: enabled,
            after: Some(after.is_enabled),
        }));
    }
    if before.is_some_and(|row| row.root.description != after.description) {
        changes.fields.push(FieldChange::DescriptionEdited);
    }
    let version = before.map(|row| row.current.id);
    if version != Some(after.version_id) {
        changes.versions.push(VersionReference::Advanced {
            version_kind: VersionKind::LogicalModel,
            before: version.map(EntityId::new).transpose()?,
            after: EntityId::new(after.version_id)?,
        });
    }
    if before.is_none() {
        changes.lifecycle.push(LifecycleChange::Created);
    }
    Ok(changes)
}
