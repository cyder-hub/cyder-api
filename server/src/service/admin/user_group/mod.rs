//! Group commands retain their admission fence through commit and publication.
use crate::service::operation_audit::{
    CommittedChanges, OperationAuditService, ResultFailure, ResultRecord, VerifiedOperationActor,
};
use cyder_domain::operation_audit::records::*;
mod record;
use cyder_domain::user::UserOperation;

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

#[derive(Clone)]
pub(crate) struct UserGroupAdminService {
    database: Arc<DatabaseRuntime>,
    access: Arc<UserModelAccessService>,
    operation_records: Arc<OperationAuditService>,
    record: Option<CommittedChanges>,
}

#[derive(Debug, Error)]
pub(crate) enum UserGroupAdminError {
    #[error("group operation is forbidden")]
    PermissionDenied,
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
        operation_records: Arc<OperationAuditService>,
    ) -> Self {
        Self {
            database,
            access,
            operation_records,
            record: None,
        }
    }
    async fn recorded<T, F, Fut>(
        self: &Arc<Self>,
        actor: &VerifiedOperationActor,
        kind: OperationKind,
        target_id: Option<i64>,
        operation: F,
    ) -> Result<T, UserGroupAdminError>
    where
        T: Send + 'static,
        F: FnOnce(Arc<Self>) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, UserGroupAdminError>> + Send + 'static,
    {
        let record = ResultRecord::new(Arc::clone(&self.operation_records), actor, kind, target_id);
        let mut service = self.as_ref().clone();
        service.record = Some(record.committed.clone());
        super::await_cancellation_safe(async move {
            let result = operation(Arc::new(service)).await;
            record
                .finish(result.as_ref().err().map(record::failure))
                .await;
            result
        })
        .await
        .map_err(|_| UserGroupAdminError::OutcomeUnknown)?
    }

    async fn write<T, F>(
        self: &Arc<Self>,
        operation: &'static str,
        subject_id: Option<i64>,
        future: F,
    ) -> Result<T, UserGroupAdminError>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, UserGroupAdminError>> + Send + 'static,
    {
        let service = Arc::clone(self);
        tokio::spawn(async move {
            let fence = service.access.begin_mutation().await?;
            match future.await {
                Ok(value) => {
                    let synchronized = service.access.finish_committed(fence).await;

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

    pub(crate) async fn create_audited(
        self: &Arc<Self>,
        actor: &VerifiedOperationActor,
        draft: GroupDraft,
        now_ms: i64,
    ) -> Result<UserGroup, UserGroupAdminError> {
        if actor.permission() != UserOperation::GroupManagement {
            return Err(UserGroupAdminError::PermissionDenied);
        }
        self.recorded(
            actor,
            OperationKind::UserGroupCreate,
            None,
            move |service| async move { service.create(draft, now_ms).await },
        )
        .await
    }

    pub(crate) async fn create(
        self: &Arc<Self>,
        draft: GroupDraft,
        now_ms: i64,
    ) -> Result<UserGroup, UserGroupAdminError> {
        let database = Arc::clone(&self.database);
        let record = self.record.clone();
        self.write("create", None, async move {
            let group = UserGroupRepository::create(&database, draft, now_ms).await?;
            if let Some(record) = &record {
                record.applied(Some(group.state.id), || record::group(None, &group, false));
            }
            Ok(group)
        })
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
        if actor.permission() != UserOperation::GroupManagement {
            return Err(UserGroupAdminError::PermissionDenied);
        }
        self.recorded(
            actor,
            OperationKind::UserGroupUpdate,
            Some(group_id),
            move |service| async move {
                service
                    .update(group_id, expected_revision, draft, now_ms)
                    .await
            },
        )
        .await
    }

    pub(crate) async fn update(
        self: &Arc<Self>,
        group_id: i64,
        expected_revision: i64,
        draft: GroupDraft,
        now_ms: i64,
    ) -> Result<UserGroup, UserGroupAdminError> {
        let database = Arc::clone(&self.database);
        let record = self.record.clone();
        self.write("update", Some(group_id), async move {
            let commit = UserGroupRepository::update_committed(
                &database,
                group_id,
                expected_revision,
                draft,
                now_ms,
            )
            .await?;
            if let Some(record) = &record {
                if let Some(before) = &commit.before {
                    if record::group_changed(before, &commit.after) || commit.default_cleared {
                        record.applied(Some(group_id), || {
                            record::group(Some(before), &commit.after, commit.default_cleared)
                        });
                    } else {
                        record.noop();
                    }
                } else {
                    record.applied(Some(group_id), || Err(RecordError::InvalidChange));
                }
            }
            Ok(commit.after)
        })
        .await
    }

    pub(crate) async fn delete_audited(
        self: &Arc<Self>,
        actor: &VerifiedOperationActor,
        group_id: i64,
        expected_revision: i64,
        now_ms: i64,
    ) -> Result<UserGroupState, UserGroupAdminError> {
        if actor.permission() != UserOperation::GroupManagement {
            return Err(UserGroupAdminError::PermissionDenied);
        }
        self.recorded(
            actor,
            OperationKind::UserGroupDelete,
            Some(group_id),
            move |service| async move { service.delete(group_id, expected_revision, now_ms).await },
        )
        .await
    }

    pub(crate) async fn delete(
        self: &Arc<Self>,
        group_id: i64,
        expected_revision: i64,
        now_ms: i64,
    ) -> Result<UserGroupState, UserGroupAdminError> {
        let database = Arc::clone(&self.database);
        let record = self.record.clone();
        self.write("delete", Some(group_id), async move {
            let commit = UserGroupRepository::delete_committed(
                &database,
                group_id,
                expected_revision,
                now_ms,
            )
            .await?;
            if let Some(record) = &record {
                record.applied(Some(group_id), || {
                    let mut changes = Changes {
                        lifecycle: vec![LifecycleChange::Deleted],
                        ..Default::default()
                    };
                    if commit.default_cleared {
                        changes.fields.push(record::default_clear(group_id)?);
                    }
                    Ok(changes)
                });
            }
            Ok(commit.state)
        })
        .await
    }

    pub(crate) async fn set_default_audited(
        self: &Arc<Self>,
        actor: &VerifiedOperationActor,
        expected_revision: i64,
        group_id: Option<i64>,
        now_ms: i64,
    ) -> Result<DefaultGroupSetting, UserGroupAdminError> {
        if actor.permission() != UserOperation::GroupManagement {
            return Err(UserGroupAdminError::PermissionDenied);
        }
        self.recorded(
            actor,
            OperationKind::DefaultGroupSet,
            None,
            move |service| async move {
                service
                    .set_default(expected_revision, group_id, now_ms)
                    .await
            },
        )
        .await
    }

    pub(crate) async fn set_default(
        self: &Arc<Self>,
        expected_revision: i64,
        group_id: Option<i64>,
        now_ms: i64,
    ) -> Result<DefaultGroupSetting, UserGroupAdminError> {
        let database = Arc::clone(&self.database);
        let record = self.record.clone();
        self.write("default", group_id, async move {
            let commit = UserGroupRepository::set_default_committed(
                &database,
                expected_revision,
                group_id,
                now_ms,
            )
            .await?;
            if let Some(record) = &record {
                if commit.before.default_group_id == commit.after.default_group_id {
                    record.noop();
                } else {
                    record.applied(None, || {
                        Ok(Changes {
                            fields: vec![FieldChange::DefaultGroup(ValueChange {
                                before: commit
                                    .before
                                    .default_group_id
                                    .map(EntityId::new)
                                    .transpose()?,
                                after: commit
                                    .after
                                    .default_group_id
                                    .map(EntityId::new)
                                    .transpose()?,
                            })],
                            ..Default::default()
                        })
                    });
                }
            }
            Ok(commit.after)
        })
        .await
    }

    pub(crate) async fn patch_members_audited(
        self: &Arc<Self>,
        actor: &VerifiedOperationActor,
        user_id: i64,
        delta: cyder_domain::user_group::MembershipDelta,
        now_ms: i64,
    ) -> Result<UserMembership, UserGroupAdminError> {
        if actor.permission() != UserOperation::GroupManagement {
            return Err(UserGroupAdminError::PermissionDenied);
        }
        self.recorded(
            actor,
            OperationKind::UserGroupMembersReplace,
            Some(user_id),
            move |service| async move { service.patch_members(user_id, delta, now_ms).await },
        )
        .await
    }

    pub(crate) async fn patch_members(
        self: &Arc<Self>,
        user_id: i64,
        delta: cyder_domain::user_group::MembershipDelta,
        now_ms: i64,
    ) -> Result<UserMembership, UserGroupAdminError> {
        let database = Arc::clone(&self.database);
        let record = self.record.clone();
        self.write("members", Some(user_id), async move {
            let commit =
                UserGroupRepository::patch_members_committed(&database, user_id, delta, now_ms)
                    .await?;
            if let Some(record) = &record {
                if commit.before == commit.after {
                    record.noop();
                } else {
                    record.applied(Some(user_id), || {
                        record::members(&commit.before, &commit.after)
                    });
                }
            }
            Ok(commit.after)
        })
        .await
    }

    #[cfg(test)]
    pub(crate) async fn recover(
        &self,
    ) -> Result<crate::service::user_model_access::AccessStateId, UserGroupAdminError> {
        Ok(self.access.recover().await?)
    }
}
