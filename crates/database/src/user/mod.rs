//! User-owned identities, admission and wallet-facing commands.

use cyder_domain::{
    credit::{AccountCurrency, CreditAmountError},
    enums::CreditTransactionKind,
    user::{UserAdmissionPolicy, UserError, UserMutationPlan, UserRoot, UserUpdateDraft},
};
use diesel::{
    OptionalExtension, QueryableByName,
    result::Error as DieselError,
    sql_types::{BigInt, Bool, Nullable, Text},
};
use thiserror::Error;
use uuid::Uuid;

use crate::{
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};

mod identity;
pub(crate) use identity::UserRootRow;
mod key;
mod read;
mod request;
mod search;
pub mod self_credit;
pub use read::{UserSearchPage, UserSnapshot};
mod wallet;
pub use key::{
    CreateUserKeyInput, PersonalKeySession, UpdateUserKeyInput, UserKeyPage, UserKeyRepository,
    UserKeySnapshot, UserKeySummary,
};
pub use request::{UserRequestAttribution, UserResourceCounts};
pub use search::UserSearch;
pub use wallet::{UserWalletAdjustmentInput, UserWalletAdjustmentResult, UserWalletRepository};

pub struct UserRepository;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserUpdateResult {
    pub user: UserRoot,
    pub admission_policy: UserAdmissionPolicy,
    pub changed: bool,
    pub reenabled: bool,
}

#[derive(Debug, Error)]
pub enum UserRepositoryError {
    #[error(transparent)]
    Plan(#[from] crate::credit_replenishment::PlanRepositoryError),
    #[error("invalid User: {0}")]
    InvalidUser(#[from] UserError),
    #[error("invalid opening balance: {0}")]
    InvalidAmount(#[from] CreditAmountError),
    #[error("User wallet operation ID conflicts with a different adjustment")]
    AdjustmentConflict,
    #[error("username already exists")]
    UsernameConflict,
    #[error("User {0} not found")]
    NotFound(i64),
    #[error("User revision conflict")]
    RevisionConflict,
    #[error("User admission operation failed: {0}")]
    Admission(#[from] crate::user_admission_policy::UserAdmissionPolicyRepositoryError),
    #[error("invalid API Key: {0}")]
    InvalidKey(String),
    #[error("API Key name or credential already exists")]
    KeyConflict,
    #[error("User Key limit exceeded: {active_key_roots} active roots, limit {max_keys_per_user}")]
    KeyLimitExceeded {
        active_key_roots: i64,
        max_keys_per_user: i32,
    },
    #[error("invalid User search: {0}")]
    InvalidSearch(String),
    #[error("stored User or Credit Account is inconsistent")]
    Inconsistent,
    #[error("database operation failed: {0}")]
    Database(#[from] DieselError),
    #[error("database runtime failed: {0}")]
    Runtime(#[from] PersistenceError),
}

impl From<crate::system_setting::SystemSettingRepositoryError> for UserRepositoryError {
    fn from(error: crate::system_setting::SystemSettingRepositoryError) -> Self {
        use crate::system_setting::SystemSettingRepositoryError as E;
        match error {
            E::Database(error) => Self::Database(error),
            E::Runtime(error) => Self::Runtime(error),
            _ => Self::Inconsistent,
        }
    }
}

impl UserRepository {
    /// Identity-only read for User configuration and User-keyed plan commands.
    pub async fn get_root(
        database: &DatabaseRuntime,
        user_id: i64,
    ) -> Result<UserRoot, UserRepositoryError> {
        if user_id <= 0 {
            return Err(UserError::InvalidId.into());
        }
        database.run_domain_error(DatabaseWorkload::Foreground,move|connection|Box::pin(async move{
            let query=diesel::sql_query("SELECT id,username,nickname,role,is_enabled,revision,created_at,updated_at FROM users WHERE id=$1").bind::<BigInt,_>(user_id);
            let row=match connection{
                crate::runtime::RuntimeConnection::Postgres(conn)=>diesel_async::RunQueryDsl::get_result::<crate::user::UserRootRow>(query,&mut **conn).await,
                crate::runtime::RuntimeConnection::Sqlite(conn)=>diesel_async::RunQueryDsl::get_result::<crate::user::UserRootRow>(query,&mut **conn).await,
            }.optional()?.ok_or(UserRepositoryError::NotFound(user_id))?;
            row.decode().map_err(UserRepositoryError::from)
        })).await
    }
    pub async fn update(
        database: &DatabaseRuntime,
        user_id: i64,
        expected_revision: i64,
        now: i64,
        draft: UserUpdateDraft,
    ) -> Result<UserUpdateResult, UserRepositoryError> {
        Self::update_internal(database, user_id, expected_revision, now, draft).await
    }

    /// Use for production disable operations so the policy write, credential
    /// epoch rotation, and session revocation commit together.
    pub async fn update_with_auth_revocation(
        database: &DatabaseRuntime,
        user_id: i64,
        expected_revision: i64,
        now: i64,
        draft: UserUpdateDraft,
    ) -> Result<UserUpdateResult, UserRepositoryError> {
        Self::update_internal(database, user_id, expected_revision, now, draft).await
    }

    pub(crate) async fn update_internal(
        database: &DatabaseRuntime,
        user_id: i64,
        expected_revision: i64,
        now_ms: i64,
        draft: UserUpdateDraft,
    ) -> Result<UserUpdateResult, UserRepositoryError> {
        Self::update_internal_in_timezone(database, user_id, expected_revision, now_ms, draft, None)
            .await
    }
    pub async fn update_in_timezone(
        database: &DatabaseRuntime,
        user_id: i64,
        expected_revision: i64,
        now_ms: i64,
        draft: UserUpdateDraft,
        timezone: chrono_tz::Tz,
    ) -> Result<UserUpdateResult, UserRepositoryError> {
        Self::update_internal_in_timezone(
            database,
            user_id,
            expected_revision,
            now_ms,
            draft,
            Some(timezone),
        )
        .await
    }
    async fn update_internal_in_timezone(
        database: &DatabaseRuntime,
        user_id: i64,
        expected_revision: i64,
        now_ms: i64,
        draft: UserUpdateDraft,
        server_timezone: Option<chrono_tz::Tz>,
    ) -> Result<UserUpdateResult, UserRepositoryError> {
        if user_id <= 0 {
            return Err(UserError::InvalidId.into());
        }
        let backend = database.backend();
        let generator = database.id_generator().clone();
        database.run_write_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, write_transaction(UserRepositoryError), async move |conn| {
                let query=if backend==crate::runtime::DatabaseBackendKind::Postgres {
                    "SELECT id,username,nickname,role,is_enabled,revision,created_at,updated_at FROM users WHERE id=$1 FOR UPDATE"
                }else{"SELECT id,username,nickname,role,is_enabled,revision,created_at,updated_at FROM users WHERE id=$1"};
                let user=diesel_async::RunQueryDsl::get_result::<crate::user::UserRootRow>(diesel::sql_query(query).bind::<BigInt,_>(user_id),&mut *conn).await.optional()?.ok_or(UserRepositoryError::NotFound(user_id))?.decode()?;
                let prior_policy=crate::user_admission_policy::load_admission_policy!(conn,user_id);
                let plan = user.plan_update(expected_revision, now_ms, draft.identity()).map_err(|error| {
                    if error == UserError::RevisionConflict { UserRepositoryError::RevisionConflict } else { UserRepositoryError::InvalidUser(error) }
                })?;
                let (policy, policy_changed) = crate::user_admission_policy::write_admission_policy!(conn, prior_policy, draft.expected_policy_revision, now_ms, draft.admission());
                let (next, reenabled, identity_changed) = match plan {
                    UserMutationPlan::Noop => (user.clone(), false, false),
                    UserMutationPlan::Update { next, reenabled, .. } => (next, reenabled, true),
                };
                if !identity_changed && !policy_changed {
                    return Ok(UserUpdateResult { user, admission_policy: policy, changed: false, reenabled: false });
                }
                let state = next.state();
                let disabling = user.is_enabled() && !state.is_enabled;
                if identity_changed {
                    let changed = if disabling {
                        diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE users SET nickname=$1,is_enabled=$2,revision=$3,updated_at=$4,credential_epoch=$5 WHERE id=$6 AND revision=$7")
                            .bind::<Text,_>(&state.nickname).bind::<Bool,_>(state.is_enabled)
                            .bind::<BigInt,_>(state.revision).bind::<BigInt,_>(state.updated_at)
                            .bind::<Text,_>(Uuid::new_v4().to_string()).bind::<BigInt,_>(state.id)
                            .bind::<BigInt,_>(expected_revision), &mut *conn).await?
                    } else {
                        diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE users SET nickname=$1,is_enabled=$2,revision=$3,updated_at=$4 WHERE id=$5 AND revision=$6")
                            .bind::<Text,_>(&state.nickname).bind::<Bool,_>(state.is_enabled)
                            .bind::<BigInt,_>(state.revision).bind::<BigInt,_>(state.updated_at)
                            .bind::<BigInt,_>(state.id).bind::<BigInt,_>(expected_revision), &mut *conn).await?
                    };
                    if changed != 1 { return Err(UserRepositoryError::RevisionConflict); }
                }
                if disabling {
                    diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE user_auth_session SET revoked_at=CASE WHEN created_at>$1 THEN created_at ELSE $1 END,revoked_reason='user-disabled' WHERE user_id=$2 AND revoked_at IS NULL")
                        .bind::<BigInt,_>(now_ms).bind::<BigInt,_>(state.id), &mut *conn).await?;
                }
                if user.is_enabled()!=state.is_enabled {
                    crate::credit_replenishment::transaction::coordinate_user_state!(conn,backend,generator,user_id,state.is_enabled,now_ms,server_timezone)?;
                }



                Ok(UserUpdateResult { user: next, admission_policy: policy, changed: true, reenabled })
            })
        })).await
    }
}
