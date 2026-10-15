//! Group commands retain their admission fence through commit and publication.
use super::audit::{MutationCommandActor, PreparedMutationAudit, audited_repository_write};
use crate::service::operation_audit::VerifiedOperationActor;
use cyder_domain::operation_audit::{
    AuditSummary, OperationId, OperationKind, OperationLinks, OperationPhase, OperationResult,
    OperationTarget,
};

use std::{future::Future, sync::Arc};

use cyder_database::{
    runtime::DatabaseRuntime,
    user_group::{
        GroupDraft, GroupPage, GroupUserPage, UserGroupRepository, UserGroupRepositoryError,
        UserMembership,
    },
};
use cyder_domain::system_setting::{DefaultGroupSetting, SystemSettingKey};
use cyder_domain::user_group::{UserGroup, UserGroupState};
use thiserror::Error;

use crate::service::user_model_access::{UserModelAccessError, UserModelAccessService};

pub(crate) struct UserGroupAdminService {
    database: Arc<DatabaseRuntime>,
    access: Arc<UserModelAccessService>,
    operation_audit: Arc<crate::service::operation_audit::OperationAuditService>,
}

#[derive(Debug, Error)]
pub(crate) enum UserGroupAdminError {
    #[error("operation audit preparation failed")]
    AuditUnavailable(#[from] crate::service::operation_audit::OperationAuditServiceError),
    #[error(transparent)]
    Repository(#[from] UserGroupRepositoryError),
    #[error(transparent)]
    Access(#[from] UserModelAccessError),
    #[error("group operation outcome is unknown; read current state before retrying")]
    OutcomeUnknown,
}

impl UserGroupAdminService {
    pub(crate) fn new(
        database: Arc<DatabaseRuntime>,
        access: Arc<UserModelAccessService>,
        operation_audit: Arc<crate::service::operation_audit::OperationAuditService>,
    ) -> Self {
        Self {
            database,
            access,
            operation_audit,
        }
    }

    async fn write<T, F>(
        self: &Arc<Self>,
        operation: &'static str,
        subject_id: Option<i64>,
        future: F,
    ) -> Result<T, UserGroupAdminError>
    where
        T: Send + 'static,
        F: Future<Output = Result<(T, Option<PreparedMutationAudit>), UserGroupAdminError>>
            + Send
            + 'static,
    {
        let service = Arc::clone(self);
        tokio::spawn(async move {
            let fence = service.access.begin_mutation().await?;
            match future.await {
                Ok((value, audit)) => {
                    let synchronized = service.access.finish_committed(fence).await;
                    if let Some(audit) = audit {
                        audit
                            .record_sync_with_service(
                                &service.operation_audit,
                                synchronized.is_ok(),
                            )
                            .await;
                    }
                    let revision = synchronized?;
                    crate::info_event!(
                        "user_group.mutation_published",
                        operation = operation,
                        subject_id = subject_id,
                        access_state_id = revision.to_string()
                    );
                    Ok(value)
                }
                Err(error) => {
                    match service.access.finish_uncommitted(fence).await {
                        Ok(revision) => crate::info_event!(
                            "user_group.mutation_rolled_back",
                            operation = operation,
                            subject_id = subject_id,
                            access_state_id = revision.to_string()
                        ),
                        Err(recovery) => {
                            crate::warn_event!(
                                "user_group.mutation_recovery_failed",
                                operation = operation,
                                subject_id = subject_id,
                                failure_reason = recovery.to_string()
                            );
                            // Preserve whether the original business outcome is known.
                            // Recovery failure keeps the access fence closed.
                        }
                    }
                    Err(error)
                }
            }
        })
        .await
        .map_err(|_| UserGroupAdminError::OutcomeUnknown)?
    }

    pub(crate) async fn list(
        &self,
        limit: i64,
        offset: i64,
    ) -> Result<GroupPage, UserGroupAdminError> {
        Ok(UserGroupRepository::list(&self.database, limit, offset).await?)
    }

    pub(crate) async fn get(&self, group_id: i64) -> Result<UserGroup, UserGroupAdminError> {
        Ok(UserGroupRepository::get(&self.database, group_id).await?)
    }

    pub(crate) async fn get_default(&self) -> Result<DefaultGroupSetting, UserGroupAdminError> {
        Ok(DefaultGroupSetting::try_from(
            cyder_database::system_setting::SystemSettingRepository::get(
                &self.database,
                SystemSettingKey::UserDefaultGroupId,
            )
            .await
            .map_err(UserGroupRepositoryError::from)?,
        )
        .map_err(|_| UserGroupRepositoryError::Inconsistent)?)
    }

    pub(crate) async fn membership(
        &self,
        user_id: i64,
    ) -> Result<UserMembership, UserGroupAdminError> {
        Ok(UserGroupRepository::membership(&self.database, user_id).await?)
    }

    pub(crate) async fn member_options(
        &self,
        limit: i64,
        offset: i64,
    ) -> Result<GroupUserPage, UserGroupAdminError> {
        Ok(UserGroupRepository::member_options(&self.database, limit, offset).await?)
    }

    #[cfg(test)]
    pub(crate) async fn create(
        self: &Arc<Self>,
        draft: GroupDraft,
        now_ms: i64,
    ) -> Result<UserGroup, UserGroupAdminError> {
        self.create_with_actor(MutationCommandActor::HistoricalFixture, draft, now_ms)
            .await
    }

    pub(crate) async fn create_audited(
        self: &Arc<Self>,
        actor: &VerifiedOperationActor,
        draft: GroupDraft,
        now_ms: i64,
    ) -> Result<UserGroup, UserGroupAdminError> {
        actor.mark_command_started();
        let actor = actor.clone();
        let service = Arc::clone(self);
        tokio::spawn(async move {
            let outcome = service
                .create_with_actor(MutationCommandActor::Verified(actor.clone()), draft, now_ms)
                .await;
            if let Err(error) = &outcome {
                if let Some(result) = group_failure(error) {
                    service
                        .operation_audit
                        .record_command_failure(
                            &actor,
                            OperationKind::UserGroupCreate,
                            None,
                            OperationPhase::Failed,
                            result,
                        )
                        .await;
                }
            }
            outcome
        })
        .await
        .map_err(|_| UserGroupAdminError::OutcomeUnknown)?
    }

    async fn create_with_actor(
        self: &Arc<Self>,
        actor: MutationCommandActor,
        draft: GroupDraft,
        now_ms: i64,
    ) -> Result<UserGroup, UserGroupAdminError> {
        let database = Arc::clone(&self.database);
        let audit_service = Arc::clone(&self.operation_audit);
        let group_id = database.id_generator().generate_id();
        let group = self
            .write("create", None, async move {
                let rule_count = u32::try_from(draft.rules.len())
                    .map_err(|_| UserGroupRepositoryError::Inconsistent)?;
                let audit = actor.prepare_with_service(
                    &audit_service,
                    OperationKind::UserGroupCreate,
                    OperationTarget::UserGroup { id: group_id },
                    AuditSummary::Group {
                        member_count: 0,
                        rule_count,
                    },
                    Some(0),
                    OperationLinks::default(),
                )?;
                let value = match &audit {
                    PreparedMutationAudit::Required(evidence) => {
                        UserGroupRepository::create_audited(
                            &database,
                            group_id,
                            draft,
                            now_ms,
                            evidence.clone(),
                        )
                        .await?
                    }
                    #[cfg(test)]
                    PreparedMutationAudit::HistoricalFixture => {
                        UserGroupRepository::create(&database, draft, now_ms).await?
                    }
                };
                Ok((value, Some(audit)))
            })
            .await?;
        crate::info_event!(
            "user_group.created",
            group_id = group.state.id,
            group_revision = group.state.revision
        );
        Ok(group)
    }

    #[cfg(test)]
    pub(crate) async fn update(
        self: &Arc<Self>,
        group_id: i64,
        expected_revision: i64,
        draft: GroupDraft,
        now_ms: i64,
    ) -> Result<UserGroup, UserGroupAdminError> {
        self.update_with_actor(
            MutationCommandActor::HistoricalFixture,
            group_id,
            expected_revision,
            draft,
            now_ms,
        )
        .await
    }

    pub(crate) async fn update_audited(
        self: &Arc<Self>,
        actor: &VerifiedOperationActor,
        group_id: i64,
        expected_revision: i64,
        draft: GroupDraft,
        now_ms: i64,
    ) -> Result<UserGroup, UserGroupAdminError> {
        actor.mark_command_started();
        let actor = actor.clone();
        let service = Arc::clone(self);
        tokio::spawn(async move {
            let outcome = service
                .update_with_actor(
                    MutationCommandActor::Verified(actor.clone()),
                    group_id,
                    expected_revision,
                    draft,
                    now_ms,
                )
                .await;
            if let Err(error) = &outcome {
                if let Some(result) = group_failure(error) {
                    service
                        .operation_audit
                        .record_command_failure(
                            &actor,
                            OperationKind::UserGroupUpdate,
                            Some(group_id),
                            OperationPhase::Failed,
                            result,
                        )
                        .await;
                }
            }
            outcome
        })
        .await
        .map_err(|_| UserGroupAdminError::OutcomeUnknown)?
    }

    async fn update_with_actor(
        self: &Arc<Self>,
        actor: MutationCommandActor,
        group_id: i64,
        expected_revision: i64,
        draft: GroupDraft,
        now_ms: i64,
    ) -> Result<UserGroup, UserGroupAdminError> {
        let database = Arc::clone(&self.database);
        let audit_service = Arc::clone(&self.operation_audit);
        self.write("update", Some(group_id), async move {
            let rule_count = u32::try_from(draft.rules.len())
                .map_err(|_| UserGroupRepositoryError::Inconsistent)?;
            let audit = actor.prepare_with_service(
                &audit_service,
                OperationKind::UserGroupUpdate,
                OperationTarget::UserGroup { id: group_id },
                AuditSummary::Group {
                    member_count: 0,
                    rule_count,
                },
                Some(expected_revision.saturating_add(1)),
                OperationLinks::default(),
            )?;
            let value = audited_repository_write!(
                audit,
                UserGroupRepository,
                update,
                update_audited,
                (&database, group_id, expected_revision, draft, now_ms)
            )?;
            Ok((value, Some(audit)))
        })
        .await
    }

    #[cfg(test)]
    pub(crate) async fn delete(
        self: &Arc<Self>,
        group_id: i64,
        expected_revision: i64,
        now_ms: i64,
    ) -> Result<UserGroupState, UserGroupAdminError> {
        self.delete_with_actor(
            MutationCommandActor::HistoricalFixture,
            group_id,
            expected_revision,
            now_ms,
        )
        .await
    }

    pub(crate) async fn delete_audited(
        self: &Arc<Self>,
        actor: &VerifiedOperationActor,
        group_id: i64,
        expected_revision: i64,
        now_ms: i64,
    ) -> Result<UserGroupState, UserGroupAdminError> {
        actor.mark_command_started();
        let actor = actor.clone();
        let service = Arc::clone(self);
        tokio::spawn(async move {
            let outcome = service
                .delete_with_actor(
                    MutationCommandActor::Verified(actor.clone()),
                    group_id,
                    expected_revision,
                    now_ms,
                )
                .await;
            if let Err(error) = &outcome {
                if let Some(result) = group_failure(error) {
                    service
                        .operation_audit
                        .record_command_failure(
                            &actor,
                            OperationKind::UserGroupDelete,
                            Some(group_id),
                            OperationPhase::Failed,
                            result,
                        )
                        .await;
                }
            }
            outcome
        })
        .await
        .map_err(|_| UserGroupAdminError::OutcomeUnknown)?
    }

    async fn delete_with_actor(
        self: &Arc<Self>,
        actor: MutationCommandActor,
        group_id: i64,
        expected_revision: i64,
        now_ms: i64,
    ) -> Result<UserGroupState, UserGroupAdminError> {
        let database = Arc::clone(&self.database);
        let audit_service = Arc::clone(&self.operation_audit);
        self.write("delete", Some(group_id), async move {
            let audit = actor.prepare_with_service(
                &audit_service,
                OperationKind::UserGroupDelete,
                OperationTarget::UserGroup { id: group_id },
                AuditSummary::Group {
                    member_count: 0,
                    rule_count: 0,
                },
                Some(expected_revision.saturating_add(1)),
                OperationLinks::default(),
            )?;
            let value = audited_repository_write!(
                audit,
                UserGroupRepository,
                delete,
                delete_audited,
                (&database, group_id, expected_revision, now_ms)
            )?;
            Ok((value, Some(audit)))
        })
        .await
    }

    #[cfg(test)]
    pub(crate) async fn set_default(
        self: &Arc<Self>,
        expected_revision: i64,
        group_id: Option<i64>,
        now_ms: i64,
    ) -> Result<DefaultGroupSetting, UserGroupAdminError> {
        self.set_default_with_actor(
            MutationCommandActor::HistoricalFixture,
            expected_revision,
            group_id,
            now_ms,
        )
        .await
    }

    pub(crate) async fn set_default_audited(
        self: &Arc<Self>,
        actor: &VerifiedOperationActor,
        expected_revision: i64,
        group_id: Option<i64>,
        now_ms: i64,
    ) -> Result<DefaultGroupSetting, UserGroupAdminError> {
        actor.mark_command_started();
        let actor = actor.clone();
        let service = Arc::clone(self);
        tokio::spawn(async move {
            let outcome = service
                .set_default_with_actor(
                    MutationCommandActor::Verified(actor.clone()),
                    expected_revision,
                    group_id,
                    now_ms,
                )
                .await;
            if let Err(error) = &outcome {
                if let Some(result) = group_failure(error) {
                    service
                        .operation_audit
                        .record_command_failure(
                            &actor,
                            OperationKind::DefaultGroupSet,
                            None,
                            OperationPhase::Failed,
                            result,
                        )
                        .await;
                }
            }
            outcome
        })
        .await
        .map_err(|_| UserGroupAdminError::OutcomeUnknown)?
    }

    async fn set_default_with_actor(
        self: &Arc<Self>,
        actor: MutationCommandActor,
        expected_revision: i64,
        group_id: Option<i64>,
        now_ms: i64,
    ) -> Result<DefaultGroupSetting, UserGroupAdminError> {
        let database = Arc::clone(&self.database);
        let audit_service = Arc::clone(&self.operation_audit);
        self.write("default", group_id, async move {
            let current = DefaultGroupSetting::try_from(
                cyder_database::system_setting::SystemSettingRepository::get(
                    &database,
                    SystemSettingKey::UserDefaultGroupId,
                )
                .await
                .map_err(UserGroupRepositoryError::from)?,
            )
            .map_err(|_| UserGroupRepositoryError::Inconsistent)?;
            if current.revision != expected_revision {
                return Err(UserGroupRepositoryError::DefaultRevisionConflict.into());
            }
            let changed = current.default_group_id != group_id;
            let next = if changed {
                expected_revision
                    .checked_add(1)
                    .ok_or(UserGroupRepositoryError::Inconsistent)?
            } else {
                expected_revision
            };
            let audit = actor.prepare_with_service(
                &audit_service,
                OperationKind::DefaultGroupSet,
                OperationTarget::GroupPolicy {},
                AuditSummary::GroupPolicy {
                    default_group_id: group_id
                        .map(OperationId::new)
                        .transpose()
                        .map_err(|_| UserGroupRepositoryError::Inconsistent)?,
                },
                Some(next),
                OperationLinks::default(),
            )?;
            let value = audited_repository_write!(
                audit,
                UserGroupRepository,
                set_default,
                set_default_audited,
                (&database, expected_revision, group_id, now_ms)
            )?;
            Ok((value, changed.then_some(audit)))
        })
        .await
    }

    #[cfg(test)]
    pub(crate) async fn patch_members(
        self: &Arc<Self>,
        user_id: i64,
        delta: cyder_domain::user_group::MembershipDelta,
        now_ms: i64,
    ) -> Result<UserMembership, UserGroupAdminError> {
        self.patch_members_with_actor(
            MutationCommandActor::HistoricalFixture,
            user_id,
            delta,
            now_ms,
        )
        .await
    }
    pub(crate) async fn patch_members_audited(
        self: &Arc<Self>,
        actor: &VerifiedOperationActor,
        user_id: i64,
        delta: cyder_domain::user_group::MembershipDelta,
        now_ms: i64,
    ) -> Result<UserMembership, UserGroupAdminError> {
        actor.mark_command_started();
        let actor = actor.clone();
        let service = Arc::clone(self);
        tokio::spawn(async move {
            let outcome = service
                .patch_members_with_actor(
                    MutationCommandActor::Verified(actor.clone()),
                    user_id,
                    delta,
                    now_ms,
                )
                .await;
            if let Err(error) = &outcome {
                if let Some(result) = group_failure(error) {
                    service
                        .operation_audit
                        .record_command_failure(
                            &actor,
                            OperationKind::UserGroupMembersReplace,
                            Some(user_id),
                            OperationPhase::Failed,
                            result,
                        )
                        .await;
                }
            }
            outcome
        })
        .await
        .map_err(|_| UserGroupAdminError::OutcomeUnknown)?
    }
    async fn patch_members_with_actor(
        self: &Arc<Self>,
        actor: MutationCommandActor,
        user_id: i64,
        delta: cyder_domain::user_group::MembershipDelta,
        now_ms: i64,
    ) -> Result<UserMembership, UserGroupAdminError> {
        let database = Arc::clone(&self.database);
        let audit_service = Arc::clone(&self.operation_audit);
        self.write("members", Some(user_id), async move {
            delta.validate().map_err(UserGroupRepositoryError::from)?;
            let current = UserGroupRepository::membership(&database, user_id).await?;
            let final_ids = delta
                .apply_to(&current.group_ids)
                .map_err(UserGroupRepositoryError::from)?;
            let changed = final_ids != current.group_ids;
            let audit = actor.prepare_with_service(
                &audit_service,
                OperationKind::UserGroupMembersReplace,
                OperationTarget::User { id: user_id },
                AuditSummary::Group {
                    member_count: u32::try_from(final_ids.len())
                        .map_err(|_| UserGroupRepositoryError::Inconsistent)?,
                    rule_count: 0,
                },
                None,
                OperationLinks::default(),
            )?;
            let value = audited_repository_write!(
                audit,
                UserGroupRepository,
                patch_members,
                patch_members_audited,
                (&database, user_id, delta, now_ms)
            )?;
            Ok((value, changed.then_some(audit)))
        })
        .await
    }

    pub(crate) async fn recover(
        &self,
    ) -> Result<crate::service::user_model_access::AccessStateId, UserGroupAdminError> {
        Ok(self.access.recover().await?)
    }
}

fn group_failure(error: &UserGroupAdminError) -> Option<OperationResult> {
    match error {
        UserGroupAdminError::Repository(UserGroupRepositoryError::Runtime(error)) => {
            super::audit::persistence_failure(error)
        }
        UserGroupAdminError::Repository(UserGroupRepositoryError::GroupNotFound(_))
        | UserGroupAdminError::Repository(UserGroupRepositoryError::UserNotFound(_))
        | UserGroupAdminError::Repository(UserGroupRepositoryError::TargetNotFound(_)) => {
            Some(OperationResult::NotFound)
        }
        UserGroupAdminError::Repository(UserGroupRepositoryError::NameConflict)
        | UserGroupAdminError::Repository(UserGroupRepositoryError::GroupRevisionConflict)
        | UserGroupAdminError::Repository(UserGroupRepositoryError::DefaultRevisionConflict) => {
            Some(OperationResult::Conflict)
        }
        UserGroupAdminError::Repository(UserGroupRepositoryError::InvalidGroup(_))
        | UserGroupAdminError::Repository(UserGroupRepositoryError::InvalidDefaultGroup) => {
            Some(OperationResult::InvalidInput)
        }
        UserGroupAdminError::AuditUnavailable(_) | UserGroupAdminError::Repository(_) => {
            Some(OperationResult::StorageUnavailable)
        }
        UserGroupAdminError::Access(UserModelAccessError::CommittedButUnpublished)
        | UserGroupAdminError::OutcomeUnknown => None,
        UserGroupAdminError::Access(_) => Some(OperationResult::StorageUnavailable),
    }
}
