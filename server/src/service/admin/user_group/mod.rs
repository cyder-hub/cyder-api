//! Administrator-owned group commands. HTTP handlers only validate and map
//! responses; this owner holds the access fence across every database write.

use std::{future::Future, sync::Arc};

use cyder_database::{
    runtime::DatabaseRuntime,
    user_group::{
        GroupDraft, GroupPage, GroupUserPage, UserGroupRepository, UserGroupRepositoryError,
        UserMembership,
    },
};
use cyder_domain::user_group::{UserGroup, UserGroupState, UserModelAccessPolicy};
use thiserror::Error;

use crate::service::user_model_access::{UserModelAccessError, UserModelAccessService};

pub(crate) struct UserGroupAdminService {
    database: Arc<DatabaseRuntime>,
    access: Arc<UserModelAccessService>,
}

#[derive(Debug, Error)]
pub(crate) enum UserGroupAdminError {
    #[error(transparent)]
    Repository(#[from] UserGroupRepositoryError),
    #[error(transparent)]
    Access(#[from] UserModelAccessError),
    #[error("group operation outcome is unknown; read current state before retrying")]
    OutcomeUnknown,
}

impl UserGroupAdminService {
    pub(crate) fn new(database: Arc<DatabaseRuntime>, access: Arc<UserModelAccessService>) -> Self {
        Self { database, access }
    }

    async fn write<T, F>(
        self: &Arc<Self>,
        operation: &'static str,
        subject_id: Option<i64>,
        future: F,
    ) -> Result<T, UserGroupAdminError>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, UserGroupRepositoryError>> + Send + 'static,
    {
        let service = Arc::clone(self);
        tokio::spawn(async move {
            let fence = service.access.begin_mutation().await?;
            match future.await {
                Ok(value) => {
                    let revision = service.access.finish_committed(fence).await?;
                    crate::info_event!(
                        "user_group.mutation_published",
                        operation = operation,
                        subject_id = subject_id,
                        access_revision = revision
                    );
                    Ok(value)
                }
                Err(error) => {
                    match service.access.finish_uncommitted(fence).await {
                        Ok(revision) => crate::info_event!(
                            "user_group.mutation_rolled_back",
                            operation = operation,
                            subject_id = subject_id,
                            access_revision = revision
                        ),
                        Err(recovery) => {
                            crate::warn_event!(
                                "user_group.mutation_recovery_failed",
                                operation = operation,
                                subject_id = subject_id,
                                failure_reason = recovery.to_string()
                            );
                            return Err(UserGroupAdminError::Access(recovery));
                        }
                    }
                    Err(UserGroupAdminError::Repository(error))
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

    pub(crate) async fn get_default(&self) -> Result<UserModelAccessPolicy, UserGroupAdminError> {
        Ok(self.access.trusted_lease().await?.snapshot().policy)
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

    pub(crate) async fn create(
        self: &Arc<Self>,
        draft: GroupDraft,
        now_ms: i64,
    ) -> Result<UserGroup, UserGroupAdminError> {
        let database = Arc::clone(&self.database);
        let group = self
            .write("create", None, async move {
                UserGroupRepository::create(&database, draft, now_ms).await
            })
            .await?;
        crate::info_event!(
            "user_group.created",
            group_id = group.state.id,
            group_revision = group.state.revision
        );
        Ok(group)
    }

    pub(crate) async fn update(
        self: &Arc<Self>,
        group_id: i64,
        expected_revision: i64,
        draft: GroupDraft,
        now_ms: i64,
    ) -> Result<UserGroup, UserGroupAdminError> {
        let database = Arc::clone(&self.database);
        self.write("update", Some(group_id), async move {
            UserGroupRepository::update(&database, group_id, expected_revision, draft, now_ms).await
        })
        .await
    }

    pub(crate) async fn delete(
        self: &Arc<Self>,
        group_id: i64,
        expected_revision: i64,
        now_ms: i64,
    ) -> Result<UserGroupState, UserGroupAdminError> {
        let database = Arc::clone(&self.database);
        self.write("delete", Some(group_id), async move {
            UserGroupRepository::delete(&database, group_id, expected_revision, now_ms).await
        })
        .await
    }

    pub(crate) async fn set_default(
        self: &Arc<Self>,
        expected_access_revision: i64,
        group_id: Option<i64>,
        now_ms: i64,
    ) -> Result<UserModelAccessPolicy, UserGroupAdminError> {
        let database = Arc::clone(&self.database);
        self.write("default", group_id, async move {
            UserGroupRepository::set_default(&database, expected_access_revision, group_id, now_ms)
                .await
        })
        .await
    }

    pub(crate) async fn replace_members(
        self: &Arc<Self>,
        user_id: i64,
        expected_access_revision: i64,
        group_ids: Vec<i64>,
        now_ms: i64,
    ) -> Result<UserMembership, UserGroupAdminError> {
        let database = Arc::clone(&self.database);
        self.write("members", Some(user_id), async move {
            UserGroupRepository::replace_members(
                &database,
                user_id,
                expected_access_revision,
                group_ids,
                now_ms,
            )
            .await
        })
        .await
    }

    pub(crate) async fn recover(&self) -> Result<i64, UserGroupAdminError> {
        Ok(self.access.recover().await?)
    }
}
