use diesel::prelude::*;

use crate::{
    DbResult, db_object,
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};
use cyder_domain::auth::{MANAGER_ID, MANAGER_SUBJECT, validate_manager_credential_epoch};

pub const INITIAL_SESSION_VERSION: i64 = 1;
pub const INITIAL_REFRESH_GENERATION: i64 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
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

#[derive(Clone, Debug)]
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

db_object! {
    #[derive(Queryable, Selectable, Identifiable, Clone)]
    #[diesel(table_name = manager_auth_instance)]
    pub struct StoredManagerAuthInstance {
        pub id: i64,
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
    pub struct NewStoredManagerAuthInstance {
        pub id: i64,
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

impl StoredManagerAuthInstance {
    pub(super) fn into_domain(self) -> ManagerAuthInstance {
        ManagerAuthInstance {
            id: self.id,
            manager_id: MANAGER_ID,
            manager_subject: MANAGER_SUBJECT.to_string(),
            current_refresh_jti: self.current_refresh_jti,
            refresh_generation: self.refresh_generation,
            session_version: self.session_version,
            signing_key_id: self.signing_key_id,
            credential_epoch: self.credential_epoch,
            created_at: self.created_at,
            last_rotated_at: self.last_rotated_at,
            idle_expires_at: self.idle_expires_at,
            absolute_expires_at: self.absolute_expires_at,
            revoked_at: self.revoked_at,
            revoked_reason: self.revoked_reason,
        }
    }
}

impl NewStoredManagerAuthInstance {
    pub(super) fn try_from_domain(value: &NewManagerAuthInstance) -> DbResult<Self> {
        if value.manager_id != MANAGER_ID
            || value.manager_subject != MANAGER_SUBJECT
            || value.id <= 0
            || value.current_refresh_jti.is_empty()
            || value.current_refresh_jti.len() > 128
            || value.refresh_generation < 0
            || value.session_version <= 0
            || value.signing_key_id.is_empty()
            || value.signing_key_id.len() > 128
            || validate_manager_credential_epoch(&value.credential_epoch).is_err()
            || value.created_at < 0
            || value.last_rotated_at < value.created_at
            || value.idle_expires_at < value.last_rotated_at
            || value.absolute_expires_at < value.idle_expires_at
            || value.revoked_at.is_some() != value.revoked_reason.is_some()
        {
            return Err(PersistenceError::InternalServerError(Some(
                "manager auth instance violates the single-manager persistence contract"
                    .to_string(),
            )));
        }
        Ok(Self {
            id: value.id,
            current_refresh_jti: value.current_refresh_jti.clone(),
            refresh_generation: value.refresh_generation,
            session_version: value.session_version,
            signing_key_id: value.signing_key_id.clone(),
            credential_epoch: value.credential_epoch.clone(),
            created_at: value.created_at,
            last_rotated_at: value.last_rotated_at,
            idle_expires_at: value.idle_expires_at,
            absolute_expires_at: value.absolute_expires_at,
            revoked_at: value.revoked_at,
            revoked_reason: value.revoked_reason.clone(),
        })
    }
}

fn map_write_error(context: &str, error: diesel::result::Error) -> PersistenceError {
    match error {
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
        current_refresh_jti: String,
        signing_key_id: String,
        credential_epoch: String,
        now: i64,
        idle_expires_at: i64,
        absolute_expires_at: i64,
    ) -> DbResult<Self> {
        let input = NewManagerAuthInstance {
            id: database.id_generator().generate_id(),
            manager_id: MANAGER_ID,
            manager_subject: MANAGER_SUBJECT.to_string(),
            current_refresh_jti,
            refresh_generation: INITIAL_REFRESH_GENERATION,
            session_version: INITIAL_SESSION_VERSION,
            signing_key_id,
            credential_epoch,
            created_at: now,
            last_rotated_at: now,
            idle_expires_at,
            absolute_expires_at,
            revoked_at: None,
            revoked_reason: None,
        };
        let row = NewStoredManagerAuthInstance::try_from_domain(&input)?;
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = diesel::insert_into(manager_auth_instance::table)
                            .values(NewStoredManagerAuthInstanceDb::to_db(&row))
                            .returning(StoredManagerAuthInstanceDb::as_returning());
                        diesel_async::RunQueryDsl::get_result::<StoredManagerAuthInstanceDb>(
                            query,
                            &mut **conn,
                        )
                        .await
                        .map(StoredManagerAuthInstanceDb::from_db)
                        .map(StoredManagerAuthInstance::into_domain)
                        .map_err(|error| map_write_error("create manager auth instance", error))
                    })
                })
            })
            .await
    }

    pub async fn get_instance(database: &DatabaseRuntime, id: i64) -> DbResult<Option<Self>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::first::<StoredManagerAuthInstanceDb>(
                            manager_auth_instance::table
                                .filter(manager_auth_instance::dsl::id.eq(id))
                                .select(StoredManagerAuthInstanceDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map(|row| {
                            row.map(StoredManagerAuthInstanceDb::from_db)
                                .map(StoredManagerAuthInstance::into_domain)
                        })
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "failed to load manager auth instance {id}: {error}"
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
                        diesel_async::RunQueryDsl::load::<StoredManagerAuthInstanceDb>(
                            manager_auth_instance::table
                                .filter(manager_auth_instance::dsl::revoked_at.is_null())
                                .filter(manager_auth_instance::dsl::idle_expires_at.gt(now))
                                .filter(manager_auth_instance::dsl::absolute_expires_at.gt(now))
                                .select(StoredManagerAuthInstanceDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .map(|rows| {
                            rows.into_iter()
                                .map(StoredManagerAuthInstanceDb::from_db)
                                .map(StoredManagerAuthInstance::into_domain)
                                .collect()
                        })
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "failed to list manager auth instances: {error}"
                            )))
                        })
                    })
                })
            })
            .await
    }

    pub async fn rotate_refresh_jti(
        database: &DatabaseRuntime,
        id: i64,
        expected_jti: &str,
        expected_generation: i64,
        expected_epoch: &str,
        new_jti: String,
        now: i64,
        idle_expires_at: i64,
    ) -> DbResult<Option<Self>> {
        let next_generation = expected_generation.checked_add(1).ok_or_else(|| {
            PersistenceError::InternalServerError(Some(
                "manager auth refresh generation overflow".to_string(),
            ))
        })?;
        if now < 0 || idle_expires_at < now || new_jti.is_empty() || new_jti.len() > 128 {
            return Err(PersistenceError::InternalServerError(Some(
                "manager auth refresh rotation input is invalid".to_string(),
            )));
        }
        let expected_jti = expected_jti.to_string();
        let expected_epoch = expected_epoch.to_string();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = diesel::update(
                            manager_auth_instance::table.filter(
                                manager_auth_instance::dsl::id
                                    .eq(id)
                                    .and(
                                        manager_auth_instance::dsl::current_refresh_jti
                                            .eq(expected_jti),
                                    )
                                    .and(
                                        manager_auth_instance::dsl::refresh_generation
                                            .eq(expected_generation),
                                    )
                                    .and(
                                        manager_auth_instance::dsl::credential_epoch
                                            .eq(expected_epoch),
                                    )
                                    .and(manager_auth_instance::dsl::revoked_at.is_null())
                                    .and(manager_auth_instance::dsl::idle_expires_at.gt(now))
                                    .and(manager_auth_instance::dsl::absolute_expires_at.gt(now))
                                    .and(
                                        manager_auth_instance::dsl::absolute_expires_at
                                            .ge(idle_expires_at),
                                    ),
                            ),
                        )
                        .set((
                            manager_auth_instance::dsl::current_refresh_jti.eq(new_jti),
                            manager_auth_instance::dsl::refresh_generation.eq(next_generation),
                            manager_auth_instance::dsl::last_rotated_at.eq(now),
                            manager_auth_instance::dsl::idle_expires_at.eq(idle_expires_at),
                        ))
                        .returning(StoredManagerAuthInstanceDb::as_returning());
                        diesel_async::RunQueryDsl::get_result::<StoredManagerAuthInstanceDb>(
                            query,
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map(|row| {
                            row.map(StoredManagerAuthInstanceDb::from_db)
                                .map(StoredManagerAuthInstance::into_domain)
                        })
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "failed to rotate manager auth instance {id}: {error}"
                            )))
                        })
                    })
                })
            })
            .await
    }

    async fn revoke_inner(
        database: &DatabaseRuntime,
        id: i64,
        credential_epoch: Option<String>,
        now: i64,
        reason: String,
    ) -> DbResult<Option<Self>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let result = if let Some(epoch) = credential_epoch {
                            diesel_async::RunQueryDsl::get_result::<StoredManagerAuthInstanceDb>(
                                diesel::update(
                                    manager_auth_instance::table.filter(
                                        manager_auth_instance::dsl::id
                                            .eq(id)
                                            .and(
                                                manager_auth_instance::dsl::credential_epoch
                                                    .eq(epoch),
                                            )
                                            .and(manager_auth_instance::dsl::revoked_at.is_null())
                                            .and(
                                                manager_auth_instance::dsl::idle_expires_at.gt(now),
                                            )
                                            .and(
                                                manager_auth_instance::dsl::absolute_expires_at
                                                    .gt(now),
                                            ),
                                    ),
                                )
                                .set((
                                    manager_auth_instance::dsl::revoked_at.eq(Some(now)),
                                    manager_auth_instance::dsl::revoked_reason.eq(Some(reason)),
                                ))
                                .returning(StoredManagerAuthInstanceDb::as_returning()),
                                &mut **conn,
                            )
                            .await
                        } else {
                            diesel_async::RunQueryDsl::get_result::<StoredManagerAuthInstanceDb>(
                                diesel::update(
                                    manager_auth_instance::table.filter(
                                        manager_auth_instance::dsl::id
                                            .eq(id)
                                            .and(manager_auth_instance::dsl::revoked_at.is_null())
                                            .and(
                                                manager_auth_instance::dsl::idle_expires_at.gt(now),
                                            )
                                            .and(
                                                manager_auth_instance::dsl::absolute_expires_at
                                                    .gt(now),
                                            ),
                                    ),
                                )
                                .set((
                                    manager_auth_instance::dsl::revoked_at.eq(Some(now)),
                                    manager_auth_instance::dsl::revoked_reason.eq(Some(reason)),
                                ))
                                .returning(StoredManagerAuthInstanceDb::as_returning()),
                                &mut **conn,
                            )
                            .await
                        };
                        result
                            .optional()
                            .map(|row| {
                                row.map(StoredManagerAuthInstanceDb::from_db)
                                    .map(StoredManagerAuthInstance::into_domain)
                            })
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "failed to revoke manager auth instance {id}: {error}"
                                )))
                            })
                    })
                })
            })
            .await
    }

    pub async fn revoke_instance(
        database: &DatabaseRuntime,
        id: i64,
        now: i64,
        reason: &str,
    ) -> DbResult<Option<Self>> {
        Self::revoke_inner(database, id, None, now, reason.to_string()).await
    }

    pub async fn revoke_instance_for_epoch(
        database: &DatabaseRuntime,
        id: i64,
        credential_epoch: &str,
        now: i64,
        reason: &str,
    ) -> DbResult<Option<Self>> {
        Self::revoke_inner(
            database,
            id,
            Some(credential_epoch.to_string()),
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
                        diesel_async::RunQueryDsl::execute(
                            diesel::update(
                                manager_auth_instance::table
                                    .filter(manager_auth_instance::dsl::revoked_at.is_null())
                                    .filter(manager_auth_instance::dsl::idle_expires_at.gt(now))
                                    .filter(
                                        manager_auth_instance::dsl::absolute_expires_at.gt(now),
                                    ),
                            )
                            .set((
                                manager_auth_instance::dsl::revoked_at.eq(Some(now)),
                                manager_auth_instance::dsl::revoked_reason.eq(Some(reason)),
                            )),
                            &mut **conn,
                        )
                        .await
                        .map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))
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
                        diesel_async::RunQueryDsl::execute(
                            diesel::delete(manager_auth_instance::table.filter(
                                manager_auth_instance::dsl::idle_expires_at
                                    .le(now)
                                    .or(manager_auth_instance::dsl::absolute_expires_at.le(now)),
                            )),
                            &mut **conn,
                        )
                        .await
                        .map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))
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
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::execute(
                            diesel::update(
                                manager_auth_instance::table
                                    .filter(manager_auth_instance::dsl::revoked_at.is_null())
                                    .filter(
                                        manager_auth_instance::dsl::signing_key_id
                                            .ne(current_signing_key_id),
                                    ),
                            )
                            .set((
                                manager_auth_instance::dsl::revoked_at.eq(Some(now)),
                                manager_auth_instance::dsl::revoked_reason
                                    .eq(Some("signing_key_changed".to_string())),
                            )),
                            &mut **conn,
                        )
                        .await
                        .map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))
                    })
                })
            })
            .await
    }
}

#[cfg(test)]
mod tests;
