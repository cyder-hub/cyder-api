//! Singleton, transactionally serialized limit for all User Key commands.

use cyder_domain::user_key_policy::{UserKeyPolicy, UserKeyPolicyError};
use diesel::{
    OptionalExtension, QueryableByName,
    sql_types::{BigInt, Integer},
};
use thiserror::Error;

use crate::{
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};

use crate::operation_audit::{
    DatabaseMutationAudit,
    mutation::{MutationAudit, append_mutation_audit},
};
use cyder_domain::operation_audit::{AuditSummary, OperationKind, OperationTarget};
pub struct UserKeyPolicyRepository;

#[derive(Debug, Error)]
pub enum UserKeyPolicyRepositoryError {
    #[error(transparent)]
    Invalid(#[from] UserKeyPolicyError),
    #[error("User Key policy revision conflict")]
    RevisionConflict,
    #[error("User Key policy row is missing or inconsistent")]
    Inconsistent,
    #[error("database operation failed: {0}")]
    Database(#[from] diesel::result::Error),
    #[error("database runtime failed: {0}")]
    Runtime(#[from] PersistenceError),
}

#[derive(QueryableByName)]
struct PolicyRow {
    #[diesel(sql_type = Integer)]
    max_keys_per_user: i32,
    #[diesel(sql_type = BigInt)]
    revision: i64,
}

impl PolicyRow {
    fn decode(self) -> Result<UserKeyPolicy, UserKeyPolicyRepositoryError> {
        UserKeyPolicy::try_new(i64::from(self.max_keys_per_user), self.revision)
            .map_err(|_| UserKeyPolicyRepositoryError::Inconsistent)
    }
}

impl UserKeyPolicyRepository {
    pub async fn get(
        database: &DatabaseRuntime,
    ) -> Result<UserKeyPolicy, UserKeyPolicyRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let row = async_db_execute!(connection as conn, no_models, {
                        diesel_async::RunQueryDsl::get_result::<PolicyRow>(
                            diesel::sql_query(
                                "SELECT max_keys_per_user,revision FROM user_key_policy WHERE id=1",
                            ),
                            &mut **conn,
                        )
                        .await
                        .optional()
                    })?;
                    row.ok_or(UserKeyPolicyRepositoryError::Inconsistent)?
                        .decode()
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn update(
        database: &DatabaseRuntime,
        expected_revision: i64,
        max_keys_per_user: i64,
        now_ms: i64,
    ) -> Result<UserKeyPolicy, UserKeyPolicyRepositoryError> {
        Self::update_internal(
            database,
            expected_revision,
            max_keys_per_user,
            now_ms,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn update_audited(
        database: &DatabaseRuntime,
        expected_revision: i64,
        max_keys_per_user: i64,
        now_ms: i64,
        audit: DatabaseMutationAudit,
    ) -> Result<UserKeyPolicy, UserKeyPolicyRepositoryError> {
        Self::update_internal(
            database,
            expected_revision,
            max_keys_per_user,
            now_ms,
            MutationAudit::Required(audit),
        )
        .await
    }

    async fn update_internal(
        database: &DatabaseRuntime,
        expected_revision: i64,
        max_keys_per_user: i64,
        now_ms: i64,
        audit: MutationAudit,
    ) -> Result<UserKeyPolicy, UserKeyPolicyRepositoryError> {
        let requested = UserKeyPolicy::try_new(max_keys_per_user, expected_revision)?;
        if now_ms < 0 {
            return Err(UserKeyPolicyRepositoryError::Inconsistent);
        }
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                use diesel_async::AsyncConnection;
                conn.transaction::<UserKeyPolicy, UserKeyPolicyRepositoryError, _>(async move |conn| {
                    let locked = diesel_async::RunQueryDsl::execute(
                        diesel::sql_query("UPDATE user_key_policy SET updated_at=updated_at WHERE id=1"),
                        &mut *conn,
                    ).await?;
                    if locked != 1 { return Err(UserKeyPolicyRepositoryError::Inconsistent); }
                    let current = diesel_async::RunQueryDsl::get_result::<PolicyRow>(
                        diesel::sql_query("SELECT max_keys_per_user,revision FROM user_key_policy WHERE id=1"),
                        &mut *conn,
                    ).await?.decode()?;
                    if current.revision() != expected_revision {
                        return Err(UserKeyPolicyRepositoryError::RevisionConflict);
                    }
                    let next_revision = expected_revision.checked_add(1).ok_or(UserKeyPolicyRepositoryError::RevisionConflict)?;
                    let changed = diesel_async::RunQueryDsl::execute(
                        diesel::sql_query("UPDATE user_key_policy SET max_keys_per_user=$1,revision=$2,updated_at=$3 WHERE id=1 AND revision=$4")
                            .bind::<Integer,_>(requested.max_keys_per_user())
                            .bind::<BigInt,_>(next_revision)
                            .bind::<BigInt,_>(now_ms)
                            .bind::<BigInt,_>(expected_revision),
                        &mut *conn,
                    ).await?;
                    if changed != 1 { return Err(UserKeyPolicyRepositoryError::RevisionConflict); }
                    audit.require(OperationKind::KeyPolicyUpdate, OperationTarget::KeyPolicy {}, Some(next_revision))?;
                    audit.require_summary(&AuditSummary::KeyPolicy { max_keys: requested.max_keys_per_user() as u32 })?;
                    append_mutation_audit!(conn, audit);
                    UserKeyPolicy::try_new(i64::from(requested.max_keys_per_user()), next_revision)
                        .map_err(UserKeyPolicyRepositoryError::from)
                }).await
            })
        })).await
    }
}
