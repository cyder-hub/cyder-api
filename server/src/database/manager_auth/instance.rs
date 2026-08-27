use diesel::prelude::*;

use crate::database::error::PersistenceError;
use crate::db_object;
use crate::utils::ID_GENERATOR;

use crate::database::{
    DbResult,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};
use crate::domain::auth::{MANAGER_ID, MANAGER_SUBJECT};

pub const INITIAL_SESSION_VERSION: i64 = 1;
pub const INITIAL_REFRESH_GENERATION: i64 = 1;

db_object! {
    #[derive(Queryable, Selectable, Identifiable, Clone, PartialEq, Eq)]
    #[diesel(table_name = manager_auth_instance)]
    pub struct ManagerAuthInstance {
        pub id: i64,
        pub manager_id: i64,
        pub manager_subject: String,
        pub current_refresh_jti: String,
        pub refresh_generation: i64,
        pub session_version: i64,
        pub signing_key_id: String,
        pub credential_epoch: String,
        pub created_at: i64,
        pub last_rotated_at: i64,
        pub idle_expires_at: i64,
        pub absolute_expires_at: i64,
        pub revoked_at: Option<i64>,
        pub revoked_reason: Option<String>,
    }

    #[derive(Insertable, Clone)]
    #[diesel(table_name = manager_auth_instance)]
    pub struct NewManagerAuthInstance {
        pub id: i64,
        pub manager_id: i64,
        pub manager_subject: String,
        pub current_refresh_jti: String,
        pub refresh_generation: i64,
        pub session_version: i64,
        pub signing_key_id: String,
        pub credential_epoch: String,
        pub created_at: i64,
        pub last_rotated_at: i64,
        pub idle_expires_at: i64,
        pub absolute_expires_at: i64,
        pub revoked_at: Option<i64>,
        pub revoked_reason: Option<String>,
    }
}

fn map_write_error(context: &str, err: diesel::result::Error) -> PersistenceError {
    match err {
        diesel::result::Error::DatabaseError(
            diesel::result::DatabaseErrorKind::UniqueViolation,
            _,
        ) => PersistenceError::DatabaseDup(Some(context.to_string())),
        other => PersistenceError::DatabaseFatal(Some(format!("{context}: {other}"))),
    }
}

impl ManagerAuthInstance {
    pub async fn create_instance(
        database: &DatabaseRuntime,
        current_refresh_jti_value: String,
        signing_key_id_value: String,
        credential_epoch_value: String,
        now: i64,
        idle_expires_at_value: i64,
        absolute_expires_at_value: i64,
    ) -> DbResult<ManagerAuthInstance> {
        let new_instance = NewManagerAuthInstance {
            id: ID_GENERATOR.generate_id(),
            manager_id: MANAGER_ID,
            manager_subject: MANAGER_SUBJECT.to_string(),
            current_refresh_jti: current_refresh_jti_value,
            refresh_generation: INITIAL_REFRESH_GENERATION,
            session_version: INITIAL_SESSION_VERSION,
            signing_key_id: signing_key_id_value,
            credential_epoch: credential_epoch_value,
            created_at: now,
            last_rotated_at: now,
            idle_expires_at: idle_expires_at_value,
            absolute_expires_at: absolute_expires_at_value,
            revoked_at: None,
            revoked_reason: None,
        };
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = diesel::insert_into(manager_auth_instance::table)
                            .values(NewManagerAuthInstanceDb::to_db(&new_instance))
                            .returning(ManagerAuthInstanceDb::as_returning());
                        diesel_async::RunQueryDsl::get_result::<ManagerAuthInstanceDb>(
                            query,
                            &mut **conn,
                        )
                        .await
                        .map(ManagerAuthInstanceDb::from_db)
                        .map_err(|error| {
                            map_write_error("Failed to create manager auth instance", error)
                        })
                    })
                })
            })
            .await
    }

    pub async fn get_instance(database: &DatabaseRuntime, id_value: i64) -> DbResult<Option<Self>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = manager_auth_instance::table
                            .filter(manager_auth_instance::dsl::id.eq(id_value))
                            .select(ManagerAuthInstanceDb::as_select());
                        diesel_async::RunQueryDsl::first::<ManagerAuthInstanceDb>(
                            query,
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map(|row| row.map(ManagerAuthInstanceDb::from_db))
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to get manager auth instance {id_value}: {error}"
                            )))
                        })
                    })
                })
            })
            .await
    }

    pub async fn list_active_instances(
        database: &DatabaseRuntime,
        now: i64,
    ) -> DbResult<Vec<Self>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = manager_auth_instance::table
                            .filter(manager_auth_instance::dsl::revoked_at.is_null())
                            .filter(manager_auth_instance::dsl::idle_expires_at.gt(now))
                            .filter(manager_auth_instance::dsl::absolute_expires_at.gt(now))
                            .select(ManagerAuthInstanceDb::as_select());
                        diesel_async::RunQueryDsl::load::<ManagerAuthInstanceDb>(query, &mut **conn)
                            .await
                            .map(|rows| {
                                rows.into_iter()
                                    .map(ManagerAuthInstanceDb::from_db)
                                    .collect()
                            })
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to list active manager auth instances: {error}"
                                )))
                            })
                    })
                })
            })
            .await
    }

    pub async fn rotate_refresh_jti(
        database: &DatabaseRuntime,
        id_value: i64,
        expected_current_refresh_jti: &str,
        expected_refresh_generation: i64,
        expected_credential_epoch: &str,
        new_refresh_jti: String,
        now: i64,
        idle_expires_at_value: i64,
    ) -> DbResult<Option<Self>> {
        let new_refresh_generation =
            expected_refresh_generation.checked_add(1).ok_or_else(|| {
                PersistenceError::InternalServerError(Some(
                    "Manager auth refresh generation overflow".to_string(),
                ))
            })?;
        let expected_current_refresh_jti = expected_current_refresh_jti.to_string();
        let expected_credential_epoch = expected_credential_epoch.to_string();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = diesel::update(
                            manager_auth_instance::table.filter(
                                manager_auth_instance::dsl::id
                                    .eq(id_value)
                                    .and(
                                        manager_auth_instance::dsl::current_refresh_jti
                                            .eq(&expected_current_refresh_jti),
                                    )
                                    .and(
                                        manager_auth_instance::dsl::refresh_generation
                                            .eq(expected_refresh_generation),
                                    )
                                    .and(
                                        manager_auth_instance::dsl::credential_epoch
                                            .eq(&expected_credential_epoch),
                                    )
                                    .and(manager_auth_instance::dsl::revoked_at.is_null())
                                    .and(manager_auth_instance::dsl::idle_expires_at.gt(now))
                                    .and(manager_auth_instance::dsl::absolute_expires_at.gt(now)),
                            ),
                        )
                        .set((
                            manager_auth_instance::dsl::current_refresh_jti.eq(new_refresh_jti),
                            manager_auth_instance::dsl::refresh_generation
                                .eq(new_refresh_generation),
                            manager_auth_instance::dsl::last_rotated_at.eq(now),
                            manager_auth_instance::dsl::idle_expires_at.eq(idle_expires_at_value),
                        ))
                        .returning(ManagerAuthInstanceDb::as_returning());
                        diesel_async::RunQueryDsl::get_result::<ManagerAuthInstanceDb>(
                            query,
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map(|row| row.map(ManagerAuthInstanceDb::from_db))
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to rotate manager auth instance {id_value}: {error}"
                            )))
                        })
                    })
                })
            })
            .await
    }

    async fn revoke_runtime_inner(
        database: &DatabaseRuntime,
        id_value: i64,
        credential_epoch_value: Option<String>,
        now: i64,
        reason: String,
    ) -> DbResult<Option<Self>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let result = if let Some(epoch) = credential_epoch_value.as_ref() {
                            let query = diesel::update(
                                manager_auth_instance::table.filter(
                                    manager_auth_instance::dsl::id
                                        .eq(id_value)
                                        .and(manager_auth_instance::dsl::credential_epoch.eq(epoch))
                                        .and(manager_auth_instance::dsl::revoked_at.is_null())
                                        .and(manager_auth_instance::dsl::idle_expires_at.gt(now))
                                        .and(
                                            manager_auth_instance::dsl::absolute_expires_at.gt(now),
                                        ),
                                ),
                            )
                            .set((
                                manager_auth_instance::dsl::revoked_at.eq(Some(now)),
                                manager_auth_instance::dsl::revoked_reason.eq(Some(reason.clone())),
                            ))
                            .returning(ManagerAuthInstanceDb::as_returning());
                            diesel_async::RunQueryDsl::get_result::<ManagerAuthInstanceDb>(
                                query,
                                &mut **conn,
                            )
                            .await
                        } else {
                            let query = diesel::update(
                                manager_auth_instance::table.filter(
                                    manager_auth_instance::dsl::id
                                        .eq(id_value)
                                        .and(manager_auth_instance::dsl::revoked_at.is_null())
                                        .and(manager_auth_instance::dsl::idle_expires_at.gt(now))
                                        .and(
                                            manager_auth_instance::dsl::absolute_expires_at.gt(now),
                                        ),
                                ),
                            )
                            .set((
                                manager_auth_instance::dsl::revoked_at.eq(Some(now)),
                                manager_auth_instance::dsl::revoked_reason.eq(Some(reason)),
                            ))
                            .returning(ManagerAuthInstanceDb::as_returning());
                            diesel_async::RunQueryDsl::get_result::<ManagerAuthInstanceDb>(
                                query,
                                &mut **conn,
                            )
                            .await
                        };
                        result
                            .optional()
                            .map(|row| row.map(ManagerAuthInstanceDb::from_db))
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to revoke manager auth instance {id_value}: {error}"
                                )))
                            })
                    })
                })
            })
            .await
    }

    pub async fn revoke_instance(
        database: &DatabaseRuntime,
        id_value: i64,
        now: i64,
        reason: &str,
    ) -> DbResult<Option<Self>> {
        Self::revoke_runtime_inner(database, id_value, None, now, reason.to_string()).await
    }

    pub async fn revoke_instance_for_epoch(
        database: &DatabaseRuntime,
        id_value: i64,
        credential_epoch_value: &str,
        now: i64,
        reason: &str,
    ) -> DbResult<Option<Self>> {
        Self::revoke_runtime_inner(
            database,
            id_value,
            Some(credential_epoch_value.to_string()),
            now,
            reason.to_string(),
        )
        .await
    }

    pub async fn revoke_all_active(
        database: &DatabaseRuntime,
        now: i64,
        reason: &str,
    ) -> DbResult<usize> {
        let reason = reason.to_string();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = diesel::update(
                            manager_auth_instance::table
                                .filter(manager_auth_instance::dsl::manager_id.eq(MANAGER_ID))
                                .filter(manager_auth_instance::dsl::revoked_at.is_null())
                                .filter(manager_auth_instance::dsl::idle_expires_at.gt(now))
                                .filter(manager_auth_instance::dsl::absolute_expires_at.gt(now)),
                        )
                        .set((
                            manager_auth_instance::dsl::revoked_at.eq(Some(now)),
                            manager_auth_instance::dsl::revoked_reason.eq(Some(reason)),
                        ));
                        diesel_async::RunQueryDsl::execute(query, &mut **conn)
                            .await
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to revoke all manager auth instances: {error}"
                                )))
                            })
                    })
                })
            })
            .await
    }

    pub async fn cleanup_expired_instances(
        database: &DatabaseRuntime,
        now: i64,
    ) -> DbResult<usize> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = diesel::delete(
                            manager_auth_instance::table.filter(
                                manager_auth_instance::dsl::idle_expires_at
                                    .le(now)
                                    .or(manager_auth_instance::dsl::absolute_expires_at.le(now)),
                            ),
                        );
                        diesel_async::RunQueryDsl::execute(query, &mut **conn)
                            .await
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to cleanup expired manager auth instances: {error}"
                                )))
                            })
                    })
                })
            })
            .await
    }

    pub async fn revoke_signing_key_mismatches(
        database: &DatabaseRuntime,
        current_signing_key_id: &str,
        now: i64,
    ) -> DbResult<usize> {
        let current_signing_key_id = current_signing_key_id.to_string();
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, {
                let query = diesel::update(manager_auth_instance::table
                    .filter(manager_auth_instance::dsl::manager_id.eq(MANAGER_ID))
                    .filter(manager_auth_instance::dsl::revoked_at.is_null())
                    .filter(manager_auth_instance::dsl::signing_key_id.ne(&current_signing_key_id)))
                    .set((
                        manager_auth_instance::dsl::revoked_at.eq(Some(now)),
                        manager_auth_instance::dsl::revoked_reason.eq(Some("signing_key_changed".to_string())),
                    ));
                diesel_async::RunQueryDsl::execute(query, &mut **conn).await
                    .map_err(|error| PersistenceError::DatabaseFatal(Some(format!("Failed to revoke manager auth instances signed by a previous key: {error}"))))
            })
        })).await
    }
}

#[cfg(test)]
mod tests;
