use std::collections::HashMap;

use crate::runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute};

use super::*;

impl UserGroupRepository {
    pub async fn get(
        database: &DatabaseRuntime,
        group_id: i64,
    ) -> Result<UserGroup, UserGroupRepositoryError> {
        if group_id <= 0 {
            return Err(UserGroupError::InvalidId.into());
        }
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        diesel_async::AsyncConnection::transaction::<UserGroup, UserGroupRepositoryError, _>(&mut **conn, async move |conn| {
                        if backend == crate::runtime::DatabaseBackendKind::Postgres {
                            diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY"), &mut *conn).await?;
                        }
                        let row = diesel_async::RunQueryDsl::get_result::<GroupRow>(
                            diesel::sql_query(format!("{GROUP_SELECT} WHERE id=$1"))
                                .bind::<BigInt,_>(group_id),
                            &mut *conn,
                        ).await.optional()?.ok_or(UserGroupRepositoryError::GroupNotFound(group_id))?;
                        let rules = diesel_async::RunQueryDsl::load::<RuleRow>(
                            diesel::sql_query("SELECT group_id,effect,target_kind,provider_id,model_id,logical_model_id FROM user_group_model_rule WHERE group_id=$1 ORDER BY id")
                                .bind::<BigInt,_>(group_id),
                            &mut *conn,
                        ).await?.into_iter().map(RuleRow::decode).collect::<Result<Vec<_>,_>>()?;
                        Ok(UserGroup::try_new(row.decode()?, rules)
                            .map_err(|_| UserGroupRepositoryError::Inconsistent)?)
                        }).await
                    })
                })
            })
            .await
    }

    pub async fn list(
        database: &DatabaseRuntime,
        limit: i64,
        offset: i64,
    ) -> Result<GroupPage, UserGroupRepositoryError> {
        if !(1..=100).contains(&limit) || offset < 0 {
            return Err(UserGroupError::InvalidState.into());
        }
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        diesel_async::AsyncConnection::transaction::<GroupPage, UserGroupRepositoryError, _>(&mut **conn, async move |conn| {
                        if backend == crate::runtime::DatabaseBackendKind::Postgres {
                            diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY"), &mut *conn).await?;
                        }
                        let total = diesel_async::RunQueryDsl::get_result::<CountRow>(
                            diesel::sql_query("SELECT COUNT(*) AS value FROM user_group WHERE deleted_at IS NULL"),
                            &mut *conn,
                        ).await?.value;
                        let groups = diesel_async::RunQueryDsl::load::<GroupRow>(
                            diesel::sql_query(format!("{GROUP_SELECT} WHERE deleted_at IS NULL ORDER BY id LIMIT $1 OFFSET $2"))
                                .bind::<BigInt,_>(limit)
                                .bind::<BigInt,_>(offset),
                            &mut *conn,
                        ).await?.into_iter().map(GroupRow::decode).collect::<Result<Vec<_>,_>>()?;
                        Ok(GroupPage { groups, total })
                        }).await
                    })
                })
            })
            .await
    }

    pub async fn load_snapshot(
        database: &DatabaseRuntime,
    ) -> Result<GroupAccessSnapshot, UserGroupRepositoryError> {
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        diesel_async::AsyncConnection::transaction::<GroupAccessSnapshot, UserGroupRepositoryError, _>(&mut **conn, async move |conn| {
                        if backend == crate::runtime::DatabaseBackendKind::Postgres {
                            diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY"),&mut *conn).await?;
                        }
                        let mut by_id = HashMap::<i64,Vec<GroupModelRule>>::new();
                        for row in diesel_async::RunQueryDsl::load::<RuleRow>(
                            diesel::sql_query("SELECT r.group_id,r.effect,r.target_kind,r.provider_id,r.model_id,r.logical_model_id FROM user_group_model_rule r JOIN user_group g ON g.id=r.group_id WHERE g.deleted_at IS NULL ORDER BY r.group_id,r.id"),
                            &mut *conn,
                        ).await? {
                            let group_id = row.group_id;
                            by_id.entry(group_id).or_default().push(row.decode()?);
                        }
                        let groups = diesel_async::RunQueryDsl::load::<GroupRow>(
                            diesel::sql_query(format!("{GROUP_SELECT} WHERE deleted_at IS NULL ORDER BY id")),
                            &mut *conn,
                        ).await?.into_iter().map(|row| {
                            let state = row.decode()?;
                            let rules = by_id.remove(&state.id).unwrap_or_default();
                            UserGroup::try_new(state, rules).map_err(|_| UserGroupRepositoryError::Inconsistent)
                        }).collect::<Result<Vec<_>,_>>()?;
                        if !by_id.is_empty() {
                            return Err(UserGroupRepositoryError::Inconsistent);
                        }
                        let members = diesel_async::RunQueryDsl::load::<MemberRow>(
                            diesel::sql_query("SELECT m.user_id,m.group_id FROM user_group_member m JOIN user_group g ON g.id=m.group_id WHERE g.deleted_at IS NULL ORDER BY m.user_id,m.group_id"),
                            &mut *conn,
                        ).await?.into_iter().map(|row| UserGroupMember::try_new(row.user_id,row.group_id)
                            .map_err(|_| UserGroupRepositoryError::Inconsistent)).collect::<Result<Vec<_>,_>>()?;
                        Ok(GroupAccessSnapshot { groups, members })
                        }).await
                    })
                })
            })
            .await
    }

    pub async fn membership(
        database: &DatabaseRuntime,
        user_id: i64,
    ) -> Result<UserMembership, UserGroupRepositoryError> {
        if user_id <= 0 {
            return Err(UserGroupError::InvalidId.into());
        }
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        diesel_async::AsyncConnection::transaction::<UserMembership, UserGroupRepositoryError, _>(&mut **conn, async move |conn| {
                        if backend == crate::runtime::DatabaseBackendKind::Postgres {
                            diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY"), &mut *conn).await?;
                        }
                        let user_count = diesel_async::RunQueryDsl::get_result::<CountRow>(
                            diesel::sql_query("SELECT COUNT(*) AS value FROM users WHERE id=$1")
                                .bind::<BigInt,_>(user_id),
                            &mut *conn,
                        ).await?.value;
                        if user_count != 1 { return Err(UserGroupRepositoryError::UserNotFound(user_id)); }
                        let group_ids = diesel_async::RunQueryDsl::load::<IdRow>(
                            diesel::sql_query("SELECT group_id AS id FROM user_group_member WHERE user_id=$1 ORDER BY group_id")
                                .bind::<BigInt,_>(user_id),
                            &mut *conn,
                        ).await?.into_iter().map(|row| row.id).collect();
                        Ok(UserMembership { user_id, group_ids })
                        }).await
                    })
                })
            })
            .await
    }
}
