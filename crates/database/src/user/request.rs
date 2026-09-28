//! Current Manager request attribution, batched after the request page read.

use super::UserRepository;
use crate::{
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Text},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserResourceCounts {
    pub users: i64,
    pub enabled_users: i64,
}

#[derive(QueryableByName)]
struct UserResourceCountsRow {
    #[diesel(sql_type = BigInt)]
    users: i64,
    #[diesel(sql_type = BigInt)]
    enabled_users: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, QueryableByName)]
pub struct UserRequestAttribution {
    #[diesel(sql_type = BigInt)]
    pub record_id: i64,
    #[diesel(sql_type = BigInt)]
    pub user_id: i64,
    #[diesel(sql_type = Text)]
    pub nickname: String,
}

impl UserRepository {
    pub async fn resource_counts(
        database: &DatabaseRuntime,
    ) -> Result<UserResourceCounts, PersistenceError> {
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let row = diesel_async::RunQueryDsl::get_result::<UserResourceCountsRow>(
                    diesel::sql_query("SELECT COUNT(*) AS users,CAST(COALESCE(SUM(CASE WHEN is_enabled THEN 1 ELSE 0 END),0) AS BIGINT) AS enabled_users FROM users"), &mut **conn
                ).await.map_err(PersistenceError::from)?;
                Ok(UserResourceCounts { users: row.users, enabled_users: row.enabled_users })
            })
        })).await
    }

    pub async fn request_attributions(
        database: &DatabaseRuntime,
        record_ids: &[i64],
    ) -> Result<Vec<UserRequestAttribution>, PersistenceError> {
        if record_ids.is_empty() {
            return Ok(Vec::new());
        }
        if record_ids.len() > 100 || record_ids.iter().any(|id| *id <= 0) {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid User request attribution page".into(),
            )));
        }
        let ids = record_ids
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let query = format!(
            "SELECT r.record_id,u.id AS user_id,u.nickname FROM request_record r JOIN users u ON u.id=r.user_id WHERE r.record_id IN ({ids})"
        );
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        diesel_async::RunQueryDsl::load::<UserRequestAttribution>(
                            diesel::sql_query(query),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)
                    })
                })
            })
            .await
    }
}
