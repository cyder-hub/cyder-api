//! Narrow group-member selector. No wallet, credential or Key table is read.

use super::{CountRow, MemberRow, UserGroupRepository, UserGroupRepositoryError};
use crate::runtime::{
    DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute,
};
use cyder_domain::user::UserRole;
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Bool, Text},
};
use std::{collections::HashMap, str::FromStr};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct GroupUserOption {
    pub user_id: i64,
    pub username: String,
    pub nickname: String,
    pub is_enabled: bool,
    pub role: UserRole,
    pub group_ids: Vec<i64>,
}
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct GroupUserPage {
    pub items: Vec<GroupUserOption>,
    pub total: i64,
}
#[derive(QueryableByName)]
struct UserOptionRow {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=Text)]
    username: String,
    #[diesel(sql_type=Text)]
    nickname: String,
    #[diesel(sql_type=Bool)]
    is_enabled: bool,
    #[diesel(sql_type=Text)]
    role: String,
}

impl UserGroupRepository {
    pub async fn member_options(
        database: &DatabaseRuntime,
        limit: i64,
        offset: i64,
    ) -> Result<GroupUserPage, UserGroupRepositoryError> {
        if !(1..=100).contains(&limit) || offset < 0 {
            return Err(cyder_domain::user_group::UserGroupError::InvalidState.into());
        }
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        diesel_async::AsyncConnection::transaction::<
                            GroupUserPage,
                            UserGroupRepositoryError,
                            _,
                        >(&mut **conn, async move |conn| {
                            if backend == DatabaseBackendKind::Postgres {
                                diesel_async::RunQueryDsl::execute(
                                    diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY"),
                                    &mut *conn,
                                ).await?;
                            }
                            let total = diesel_async::RunQueryDsl::get_result::<CountRow>(
                                diesel::sql_query("SELECT COUNT(*) AS value FROM users"),
                                &mut *conn,
                            ).await?.value;
                            let users = diesel_async::RunQueryDsl::load::<UserOptionRow>(
                                diesel::sql_query("SELECT id,username,nickname,is_enabled,role FROM users ORDER BY username,id LIMIT $1 OFFSET $2")
                                    .bind::<BigInt, _>(limit)
                                    .bind::<BigInt, _>(offset),
                                &mut *conn,
                            ).await?;
                            let mut memberships = HashMap::<i64, Vec<i64>>::new();
                            if !users.is_empty() {
                                // Only trusted, positive database IDs form this bounded IN list.
                                if users.iter().any(|user| user.id <= 0) {
                                    return Err(UserGroupRepositoryError::Inconsistent);
                                }
                                let ids = users.iter().map(|user| user.id.to_string())
                                    .collect::<Vec<_>>().join(",");
                                let rows = diesel_async::RunQueryDsl::load::<MemberRow>(
                                    diesel::sql_query(format!(
                                        "SELECT user_id,group_id FROM user_group_member WHERE user_id IN ({ids}) ORDER BY user_id,group_id"
                                    )),
                                    &mut *conn,
                                ).await?;
                                for row in rows {
                                    memberships.entry(row.user_id).or_default().push(row.group_id);
                                }
                            }
                            let items = users.into_iter().map(|row| {
                                Ok(GroupUserOption {
                                    user_id: row.id,
                                    username: row.username,
                                    nickname: row.nickname,
                                    is_enabled: row.is_enabled,
                                    role: UserRole::from_str(&row.role)
                                        .map_err(|_| UserGroupRepositoryError::Inconsistent)?,
                                    group_ids: memberships.remove(&row.id).unwrap_or_default(),
                                })
                            }).collect::<Result<Vec<_>, UserGroupRepositoryError>>()?;
                            Ok(GroupUserPage { items, total })
                        }).await
                    })
                })
            })
            .await
    }
}
