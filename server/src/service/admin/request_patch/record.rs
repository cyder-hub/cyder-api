use super::*;
use cyder_database::logical_public_name::LogicalPublicNameRepositoryError as PublicNameError;

pub(super) fn failure(error: &RequestPatchAdminError) -> ResultFailure {
    match error {
        RequestPatchAdminError::Persistence(error)
        | RequestPatchAdminError::Mutation(RequestPatchMutationError::Persistence(error))
        | RequestPatchAdminError::Mutation(RequestPatchMutationError::PublicName(
            PublicNameError::Persistence(error),
        )) => ResultFailure::persistence(error),
        RequestPatchAdminError::Mutation(RequestPatchMutationError::PublicName(
            PublicNameError::StateConflict { .. }
            | PublicNameError::ProjectedStateConflict { .. }
            | PublicNameError::NameConflict { .. },
        )) => ResultFailure::Failed(FailureReason::Conflict),
        RequestPatchAdminError::Mutation(RequestPatchMutationError::PublicName(
            PublicNameError::MutationRootNotFound { .. },
        )) => ResultFailure::Failed(FailureReason::NotFound),
        RequestPatchAdminError::Mutation(RequestPatchMutationError::PublicName(
            PublicNameError::Database { .. },
        )) => ResultFailure::Unknown(UnknownReason::CommitUnconfirmed),
        RequestPatchAdminError::RuntimeSync { .. } => {
            ResultFailure::PostCommit(PostCommitFailure::CacheSynchronizationFailed)
        }
        RequestPatchAdminError::Internal => ResultFailure::Unknown(UnknownReason::CompletionLost),
        _ => ResultFailure::Failed(FailureReason::BusinessRejected),
    }
}

pub(super) fn changes(
    before: Option<&PersistedRequestPatchVariantAggregate>,
    after: &PersistedRequestPatchVariantAggregate,
) -> Result<Changes, RecordError> {
    let variant = &after.variant;
    let mut changes = Changes {
        owner: Some(match variant.model_id {
            Some(id) => RelatedOwner::PhysicalModel(EntityId::new(id)?),
            None => RelatedOwner::Provider(EntityId::new(variant.provider_id)?),
        }),
        ..Default::default()
    };
    if variant.deleted_at.is_some() {
        changes.lifecycle.push(LifecycleChange::Deleted);
        changes.versions.push(VersionReference::Retained {
            version_kind: VersionKind::RequestPatch,
            id: EntityId::new(variant.current_version_id)?,
        });
    } else {
        let suffix = before.and_then(|row| row.variant.current_suffix.clone());
        if suffix != variant.current_suffix {
            changes.fields.push(FieldChange::PatchSuffix(ValueChange {
                before: suffix,
                after: variant.current_suffix.clone(),
            }));
        }
        let version = before.map(|row| row.variant.current_version_id);
        if version != Some(variant.current_version_id) {
            changes.versions.push(VersionReference::Advanced {
                version_kind: VersionKind::RequestPatch,
                before: version.map(EntityId::new).transpose()?,
                after: EntityId::new(variant.current_version_id)?,
            });
        }
        if before.is_none() {
            changes.lifecycle.push(LifecycleChange::Created);
        }
    }
    Ok(changes)
}
