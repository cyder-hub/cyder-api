use super::*;

pub(super) fn failure(error: &UserGroupAdminError) -> ResultFailure {
    use UserGroupRepositoryError as E;
    match error {
        UserGroupAdminError::Repository(
            E::NameConflict | E::GroupRevisionConflict | E::DefaultRevisionConflict,
        ) => ResultFailure::Failed(FailureReason::Conflict),
        UserGroupAdminError::Repository(
            E::GroupNotFound(_) | E::UserNotFound(_) | E::TargetNotFound(_),
        ) => ResultFailure::Failed(FailureReason::NotFound),
        UserGroupAdminError::Repository(E::Runtime(error)) => ResultFailure::persistence(error),
        UserGroupAdminError::Repository(E::Database(_)) => {
            ResultFailure::Unknown(UnknownReason::CommitUnconfirmed)
        }
        UserGroupAdminError::Repository(E::Inconsistent) => {
            ResultFailure::Unknown(UnknownReason::ResultUnavailable)
        }
        UserGroupAdminError::Access(_) => {
            ResultFailure::PostCommit(PostCommitFailure::CacheSynchronizationFailed)
        }
        UserGroupAdminError::OutcomeUnknown => {
            ResultFailure::Unknown(UnknownReason::CompletionLost)
        }
        _ => ResultFailure::Failed(FailureReason::BusinessRejected),
    }
}

pub(super) fn group_changed(before: &UserGroup, after: &UserGroup) -> bool {
    before.state.name != after.state.name
        || before.state.description != after.state.description
        || before.state.is_enabled != after.state.is_enabled
        || before.state.default_action != after.state.default_action
        || before.rules.len() != after.rules.len()
        || before.rules.iter().any(|rule| !after.rules.contains(rule))
}

pub(super) fn default_clear(id: i64) -> Result<FieldChange, RecordError> {
    Ok(FieldChange::DefaultGroup(ValueChange {
        before: Some(EntityId::new(id)?),
        after: None,
    }))
}

pub(super) fn group(
    before: Option<&UserGroup>,
    after: &UserGroup,
    default_cleared: bool,
) -> Result<Changes, RecordError> {
    let mut changes = Changes::default();
    let name = before.map(|row| row.state.name.clone());
    if name.as_deref() != Some(after.state.name.as_str()) {
        changes.fields.push(FieldChange::Name(ValueChange {
            before: name,
            after: Some(after.state.name.clone()),
        }));
    }
    let enabled = before.map(|row| row.state.is_enabled);
    if enabled != Some(after.state.is_enabled) {
        changes.fields.push(FieldChange::Enabled(ValueChange {
            before: enabled,
            after: Some(after.state.is_enabled),
        }));
    }
    let action = before.map(|row| row.state.default_action);
    if action != Some(after.state.default_action) {
        changes
            .fields
            .push(FieldChange::GroupDefaultAction(ValueChange {
                before: action,
                after: Some(after.state.default_action),
            }));
    }
    if before.is_some_and(|row| row.state.description != after.state.description) {
        changes.fields.push(FieldChange::DescriptionEdited);
    }
    if default_cleared {
        changes.fields.push(default_clear(after.state.id)?);
    }
    let previous = before.map(|row| row.rules.as_slice()).unwrap_or_default();
    let added = after
        .rules
        .iter()
        .filter(|rule| !previous.contains(rule))
        .cloned()
        .map(GroupRule::try_from)
        .collect::<Result<Vec<_>, _>>()?;
    let removed = previous
        .iter()
        .filter(|rule| !after.rules.contains(rule))
        .cloned()
        .map(GroupRule::try_from)
        .collect::<Result<Vec<_>, _>>()?;
    if !added.is_empty() || !removed.is_empty() {
        changes
            .sets
            .push(SetFieldChange::GroupRules(SetChange { added, removed }));
    }
    if before.is_none() {
        changes.lifecycle.push(LifecycleChange::Created);
    }
    Ok(changes)
}

pub(super) fn members(
    before: &UserMembership,
    after: &UserMembership,
) -> Result<Changes, RecordError> {
    let added = after
        .group_ids
        .iter()
        .filter(|id| !before.group_ids.contains(id))
        .copied()
        .map(EntityId::new)
        .collect::<Result<Vec<_>, _>>()?;
    let removed = before
        .group_ids
        .iter()
        .filter(|id| !after.group_ids.contains(id))
        .copied()
        .map(EntityId::new)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Changes {
        sets: vec![SetFieldChange::UserGroups(SetChange { added, removed })],
        ..Default::default()
    })
}
