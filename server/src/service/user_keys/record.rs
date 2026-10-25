use super::*;
use cyder_domain::operation_audit::records::*;

pub(super) fn metadata_changed(before: &UserKeySnapshot, after: &UserKeySnapshot) -> bool {
    before.name != after.name
        || before.description != after.description
        || before.is_enabled != after.is_enabled
        || before.expires_at != after.expires_at
}
pub(super) fn metadata(
    before: Option<&UserKeySnapshot>,
    after: &UserKeySnapshot,
) -> Result<Changes, RecordError> {
    let mut changes = Changes {
        owner: Some(RelatedOwner::User(EntityId::new(after.user_id)?)),
        ..Default::default()
    };
    let name = before.map(|key| key.name.clone());
    if name.as_deref() != Some(after.name.as_str()) {
        changes.fields.push(FieldChange::Name(ValueChange {
            before: name,
            after: Some(after.name.clone()),
        }));
    }
    let enabled = before.map(|key| key.is_enabled);
    if enabled != Some(after.is_enabled) {
        changes.fields.push(FieldChange::Enabled(ValueChange {
            before: enabled,
            after: Some(after.is_enabled),
        }));
    }
    let expires = before.and_then(|key| key.expires_at);
    if expires != after.expires_at {
        changes.fields.push(FieldChange::KeyExpiresAt(ValueChange {
            before: expires,
            after: after.expires_at,
        }));
    }
    if before.is_some_and(|key| key.description != after.description) {
        changes.fields.push(FieldChange::DescriptionEdited);
    }
    if before.is_none() {
        changes.lifecycle.push(LifecycleChange::Created);
        changes.secrets.push(SecretChange {
            field: SecretField::UserKey,
            action: SecretAction::Set,
        });
    }
    Ok(changes)
}
pub(super) fn secret(user_id: i64, revoked: bool) -> Result<Changes, RecordError> {
    Ok(Changes {
        owner: Some(RelatedOwner::User(EntityId::new(user_id)?)),
        lifecycle: if revoked {
            vec![LifecycleChange::Revoked]
        } else {
            vec![]
        },
        secrets: vec![SecretChange {
            field: SecretField::UserKey,
            action: if revoked {
                SecretAction::Cleared
            } else {
                SecretAction::Replaced
            },
        }],
        ..Default::default()
    })
}

pub(super) fn policy_failure(error: &UserKeyPolicyRepositoryError) -> ResultFailure {
    match error {
        UserKeyPolicyRepositoryError::Invalid(_) => {
            ResultFailure::Failed(FailureReason::BusinessRejected)
        }
        UserKeyPolicyRepositoryError::RevisionConflict => {
            ResultFailure::Failed(FailureReason::Conflict)
        }
        UserKeyPolicyRepositoryError::Runtime(error) => ResultFailure::persistence(error),
        _ => ResultFailure::Unknown(UnknownReason::CommitUnconfirmed),
    }
}
