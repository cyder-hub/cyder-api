use super::*;

pub(super) fn failure(error: &ModelAdminError) -> ResultFailure {
    match error {
        ModelAdminError::Contract(CapabilityContractError::RevisionConflict)
        | ModelAdminError::Persistence(CatalogV2PersistenceError::RevisionConflict) => {
            ResultFailure::Failed(FailureReason::Conflict)
        }
        ModelAdminError::Persistence(CatalogV2PersistenceError::Persistence(error)) => {
            ResultFailure::persistence(error)
        }
        ModelAdminError::Persistence(CatalogV2PersistenceError::Inconsistent)
        | ModelAdminError::Invariant(_) => ResultFailure::Unknown(UnknownReason::ResultUnavailable),
        ModelAdminError::RuntimeSync { .. } => {
            ResultFailure::PostCommit(PostCommitFailure::CacheSynchronizationFailed)
        }
        ModelAdminError::Internal => ResultFailure::Unknown(UnknownReason::CompletionLost),
        _ => ResultFailure::Failed(FailureReason::BusinessRejected),
    }
}

pub(super) fn model(
    before: Option<&VersionedCapabilityModel>,
    after: &CapabilityModelView,
    added_profiles: &[BillingProfileView],
) -> Result<Changes, RecordError> {
    let mut changes = Changes {
        owner: Some(RelatedOwner::Provider(EntityId::new(after.provider_id)?)),
        ..Default::default()
    };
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
    let previous = before
        .map(|row| row.current.capabilities.iter().collect::<Vec<_>>())
        .unwrap_or_default();
    let added = after
        .capabilities
        .iter()
        .filter(|value| !previous.contains(value))
        .copied()
        .collect::<Vec<_>>();
    let removed = previous
        .iter()
        .filter(|value| !after.capabilities.contains(value))
        .copied()
        .collect::<Vec<_>>();
    if !added.is_empty() || !removed.is_empty() {
        changes
            .sets
            .push(SetFieldChange::ModelCapabilities(SetChange {
                added,
                removed,
            }));
    }
    let version = before.map(|row| row.current.id);
    if version != Some(after.version_id) {
        changes.versions.push(VersionReference::Advanced {
            version_kind: VersionKind::PhysicalModel,
            before: version.map(EntityId::new).transpose()?,
            after: EntityId::new(after.version_id)?,
        });
    }
    for profile in added_profiles {
        changes.versions.push(VersionReference::Advanced {
            version_kind: VersionKind::ModelBillingProfile(profile.scene),
            before: None,
            after: EntityId::new(profile.version_id)?,
        });
    }
    if before.is_none() {
        changes.lifecycle.push(LifecycleChange::Created);
    }
    Ok(changes)
}

pub(super) fn billing(
    provider_id: i64,
    scene: BillingScene,
    before: Option<i64>,
    after: i64,
) -> Result<Changes, RecordError> {
    Ok(Changes {
        owner: Some(RelatedOwner::Provider(EntityId::new(provider_id)?)),
        versions: vec![VersionReference::Advanced {
            version_kind: VersionKind::ModelBillingProfile(scene),
            before: before.map(EntityId::new).transpose()?,
            after: EntityId::new(after)?,
        }],
        ..Default::default()
    })
}

pub(super) fn catalog_failure(error: &CatalogV2PersistenceError) -> ResultFailure {
    match error {
        CatalogV2PersistenceError::RevisionConflict => {
            ResultFailure::Failed(FailureReason::Conflict)
        }
        CatalogV2PersistenceError::Persistence(error) => ResultFailure::persistence(error),
        CatalogV2PersistenceError::InvalidBinding => {
            ResultFailure::Failed(FailureReason::BusinessRejected)
        }
        CatalogV2PersistenceError::Inconsistent => {
            ResultFailure::Unknown(UnknownReason::ResultUnavailable)
        }
    }
}
pub(super) fn batch_failure(reason: batch::BatchReason) -> ResultFailure {
    use batch::BatchReason as E;
    match reason {
        E::ModelNotFound => ResultFailure::Failed(FailureReason::NotFound),
        E::ModelRevisionConflict | E::ProfileRevisionConflict => {
            ResultFailure::Failed(FailureReason::Conflict)
        }
        E::SceneUnsupported
        | E::ProfileMissing
        | E::WalletRequiresRateCard
        | E::InvalidConfiguration => ResultFailure::Failed(FailureReason::BusinessRejected),
        E::Persistence => ResultFailure::Unknown(UnknownReason::CommitUnconfirmed),
        E::Unavailable => ResultFailure::Unknown(UnknownReason::ResultUnavailable),
        E::RuntimeSync => ResultFailure::PostCommit(PostCommitFailure::CacheSynchronizationFailed),
    }
}
pub(super) fn batch_changes(
    result: &batch::BatchResult,
    model: Option<(i64, i64)>,
    profile: Option<(BillingScene, i64, i64)>,
) -> Result<Changes, RecordError> {
    let before = result.before.as_ref().ok_or(RecordError::InvalidDetail)?;
    let after = result.after.as_ref().ok_or(RecordError::InvalidDetail)?;
    let mut changes = Changes {
        owner: Some(RelatedOwner::Provider(EntityId::new(
            result.provider_id.ok_or(RecordError::InvalidDetail)?,
        )?)),
        ..Default::default()
    };
    if before.is_enabled != after.is_enabled {
        changes.fields.push(FieldChange::Enabled(ValueChange {
            before: Some(before.is_enabled),
            after: Some(after.is_enabled),
        }));
    }
    if let Some((before, after)) = model {
        changes.versions.push(VersionReference::Advanced {
            version_kind: VersionKind::PhysicalModel,
            before: Some(EntityId::new(before)?),
            after: EntityId::new(after)?,
        });
    }
    if let Some((scene, before, after)) = profile {
        changes.versions.push(VersionReference::Advanced {
            version_kind: VersionKind::ModelBillingProfile(scene),
            before: Some(EntityId::new(before)?),
            after: EntityId::new(after)?,
        });
    }
    Ok(changes)
}

pub(super) fn import_failure(reason: import_models::ImportModelReason) -> ResultFailure {
    use import_models::ImportModelReason as E;
    match reason {
        E::InvalidName => ResultFailure::Failed(FailureReason::BusinessRejected),
        E::PublicNameConflict | E::ProviderRevisionConflict => {
            ResultFailure::Failed(FailureReason::Conflict)
        }
        E::ProviderNotFound => ResultFailure::Failed(FailureReason::NotFound),
        E::Persistence => ResultFailure::Unknown(UnknownReason::CommitUnconfirmed),
        E::RuntimeSync => ResultFailure::PostCommit(PostCommitFailure::CacheSynchronizationFailed),
        E::Unavailable => ResultFailure::Unknown(UnknownReason::ResultUnavailable),
    }
}
pub(super) fn import_created(
    model: &VersionedCapabilityModel,
    profiles: &[VersionedModelAccountingProfile],
) -> Result<Changes, RecordError> {
    let mut changes = Changes {
        owner: Some(RelatedOwner::Provider(EntityId::new(
            model.root.provider_id,
        )?)),
        fields: vec![
            FieldChange::PublicName(ValueChange {
                before: None,
                after: Some(model.current.public_name.clone()),
            }),
            FieldChange::Enabled(ValueChange {
                before: None,
                after: Some(model.current.is_enabled),
            }),
        ],
        sets: vec![SetFieldChange::ModelCapabilities(SetChange {
            added: model.current.capabilities.iter().collect(),
            removed: vec![],
        })],
        versions: vec![VersionReference::Advanced {
            version_kind: VersionKind::PhysicalModel,
            before: None,
            after: EntityId::new(model.current.id)?,
        }],
        lifecycle: vec![LifecycleChange::Created],
        ..Default::default()
    };
    for profile in profiles {
        changes.versions.push(VersionReference::Advanced {
            version_kind: VersionKind::ModelBillingProfile(profile.root.scene),
            before: None,
            after: EntityId::new(profile.current.id)?,
        });
    }
    Ok(changes)
}

pub(super) fn catalog_read_failure(error: &CatalogV2PersistenceError) -> ResultFailure {
    match catalog_failure(error) {
        ResultFailure::Unknown(_) => ResultFailure::Failed(FailureReason::DatabaseFailure),
        failure => failure,
    }
}
