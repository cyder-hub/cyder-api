#[cfg(any(test, feature = "test-support"))]
use crate::runtime::DatabaseBackendKind;
use crate::{
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};
#[cfg(any(test, feature = "test-support"))]
use cyder_domain::user::UserAdmissionPolicyDraft;
use cyder_domain::user::{UserAdmissionPolicy, UserAdmissionPolicyState, UserError};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Integer, Nullable},
};
use thiserror::Error;

pub struct UserAdmissionPolicyRepository;

#[derive(Debug, Error)]
pub enum UserAdmissionPolicyRepositoryError {
    #[error("invalid User admission policy: {0}")]
    Invalid(#[from] UserError),
    #[error("User admission policy revision conflict")]
    RevisionConflict,
    #[error("User {0} has missing or inconsistent admission state")]
    Inconsistent(i64),
    #[error("database operation failed: {0}")]
    Database(#[from] diesel::result::Error),
    #[error("database runtime failed: {0}")]
    Runtime(#[from] PersistenceError),
}

#[derive(QueryableByName)]
pub(crate) struct AdmissionPolicyRow {
    #[diesel(sql_type=BigInt)]
    user_id: i64,
    #[diesel(sql_type=Nullable<Integer>)]
    rate_limit_rpm: Option<i32>,
    #[diesel(sql_type=Nullable<Integer>)]
    max_concurrent_requests: Option<i32>,
    #[diesel(sql_type=BigInt)]
    revision: i64,
    #[diesel(sql_type=BigInt)]
    created_at: i64,
    #[diesel(sql_type=BigInt)]
    updated_at: i64,
}

impl AdmissionPolicyRow {
    pub(crate) fn decode(self) -> Result<UserAdmissionPolicy, UserAdmissionPolicyRepositoryError> {
        let user_id = self.user_id;
        UserAdmissionPolicy::from_state(UserAdmissionPolicyState {
            user_id,
            rate_limit_rpm: self.rate_limit_rpm,
            max_concurrent_requests: self.max_concurrent_requests,
            revision: self.revision,
            created_at: self.created_at,
            updated_at: self.updated_at,
        })
        .map_err(|_| UserAdmissionPolicyRepositoryError::Inconsistent(user_id))
    }
}

macro_rules! load_admission_policy {
    ($conn:ident, $user_id:expr) => {{
        let user_id = $user_id;
        diesel::OptionalExtension::optional(diesel_async::RunQueryDsl::get_result::<crate::user_admission_policy::AdmissionPolicyRow>(
            diesel::sql_query("SELECT user_id,rate_limit_rpm,max_concurrent_requests,revision,created_at,updated_at FROM user_admission_policy WHERE user_id=$1")
                .bind::<diesel::sql_types::BigInt,_>(user_id), &mut *$conn,
        ).await)?.ok_or(crate::user_admission_policy::UserAdmissionPolicyRepositoryError::Inconsistent(user_id))?.decode()?
    }};
}
pub(crate) use load_admission_policy;

/// The caller owns the User-row lock and its enclosing business transaction.
macro_rules! write_admission_policy {
    ($conn:ident, $policy:expr, $expected:expr, $now_ms:expr, $draft:expr) => {{
        let policy = $policy;
        let plan = policy.plan_update($expected, $now_ms, $draft).map_err(|error| {
            if error == cyder_domain::user::UserError::RevisionConflict {
                crate::user_admission_policy::UserAdmissionPolicyRepositoryError::RevisionConflict
            } else { crate::user_admission_policy::UserAdmissionPolicyRepositoryError::Invalid(error) }
        })?;
        match plan {
            cyder_domain::user::UserAdmissionPolicyPlan::Noop => (policy, false),
            cyder_domain::user::UserAdmissionPolicyPlan::Update { expected_revision, next } => {
                let state = next.state();
                let changed = diesel_async::RunQueryDsl::execute(
                    diesel::sql_query("UPDATE user_admission_policy SET rate_limit_rpm=$1,max_concurrent_requests=$2,revision=$3,updated_at=$4 WHERE user_id=$5 AND revision=$6")
                        .bind::<diesel::sql_types::Nullable<diesel::sql_types::Integer>,_>(state.rate_limit_rpm)
                        .bind::<diesel::sql_types::Nullable<diesel::sql_types::Integer>,_>(state.max_concurrent_requests)
                        .bind::<diesel::sql_types::BigInt,_>(state.revision)
                        .bind::<diesel::sql_types::BigInt,_>(state.updated_at)
                        .bind::<diesel::sql_types::BigInt,_>(state.user_id)
                        .bind::<diesel::sql_types::BigInt,_>(expected_revision), &mut *$conn,
                ).await?;
                if changed != 1 {
                    return Err(crate::user_admission_policy::UserAdmissionPolicyRepositoryError::RevisionConflict.into());
                }
                (next, true)
            }
        }
    }};
}
pub(crate) use write_admission_policy;

impl UserAdmissionPolicyRepository {
    pub async fn get(
        database: &DatabaseRuntime,
        user_id: i64,
    ) -> Result<UserAdmissionPolicy, UserAdmissionPolicyRepositoryError> {
        if user_id <= 0 {
            return Err(UserError::InvalidId.into());
        }
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            let row = async_db_execute!(connection as conn, no_models, {
                diesel::OptionalExtension::optional(diesel_async::RunQueryDsl::get_result::<AdmissionPolicyRow>(
                    diesel::sql_query("SELECT user_id,rate_limit_rpm,max_concurrent_requests,revision,created_at,updated_at FROM user_admission_policy WHERE user_id=$1")
                        .bind::<BigInt,_>(user_id), &mut **conn,
                ).await)
            })?.ok_or(UserAdmissionPolicyRepositoryError::Inconsistent(user_id))?;
            row.decode()
        })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn update(
        database: &DatabaseRuntime,
        user_id: i64,
        expected_revision: i64,
        now_ms: i64,
        draft: UserAdmissionPolicyDraft,
    ) -> Result<UserAdmissionPolicy, UserAdmissionPolicyRepositoryError> {
        if user_id <= 0 {
            return Err(UserError::InvalidId.into());
        }
        let backend = database.backend();
        database
            .run_write_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        no_models,
                        write_transaction(UserAdmissionPolicyRepositoryError),
                        async move |conn| {
                            #[derive(QueryableByName)]
                            struct Owner {
                                #[diesel(sql_type=BigInt)]
                                id: i64,
                            }
                            let query = if backend == DatabaseBackendKind::Postgres {
                                "SELECT id FROM users WHERE id=$1 FOR UPDATE"
                            } else {
                                "SELECT id FROM users WHERE id=$1"
                            };
                            let owner = diesel::OptionalExtension::optional(
                                diesel_async::RunQueryDsl::get_result::<Owner>(
                                    diesel::sql_query(query).bind::<BigInt, _>(user_id),
                                    &mut *conn,
                                )
                                .await,
                            )?
                            .ok_or(UserAdmissionPolicyRepositoryError::Inconsistent(user_id))?;
                            let policy = load_admission_policy!(conn, owner.id);
                            let (next, _) = write_admission_policy!(
                                conn,
                                policy,
                                expected_revision,
                                now_ms,
                                draft
                            );
                            Ok(next)
                        }
                    )
                })
            })
            .await
    }
}
