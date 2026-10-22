//! Current29 User ownership and identity commands; historical wallets are fixture-only.

use std::str::FromStr;

use crate::operation_audit::{
    DatabaseMutationAudit,
    mutation::{MutationAudit, append_mutation_audit},
};
use cyder_domain::operation_audit::{AuditSummary, OperationKind, OperationTarget};
use cyder_domain::{
    credit::{
        AccountCurrency, CreditAmountError, CreditBalanceProjection, CreditLedgerError,
        ManagerAmountMicros,
    },
    enums::{CreditAccountStatus, CreditTransactionKind},
    user::{
        UserAdmissionPolicy, UserAdmissionPolicyState, UserError, UserMutationPlan, UserRole,
        UserRoot, UserRootState, UserUpdateDraft,
    },
};
use diesel::{
    OptionalExtension, QueryableByName,
    result::{DatabaseErrorKind, Error as DieselError},
    sql_types::{BigInt, Bool, Integer, Nullable, Text},
};
use thiserror::Error;
use uuid::Uuid;

use crate::{
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};

#[cfg(any(test, feature = "test-support"))]
mod source28_update;
#[cfg(any(test, feature = "test-support"))]
pub use source28_update::Source28UserRepository;

mod identity;
pub(crate) use identity::UserRootRow;
mod key;
mod request;
mod search;
pub mod self_credit;
pub mod v2;
mod wallet;
pub use key::{
    CreateUserKeyInput, UpdateUserKeyInput, UserKeyPage, UserKeyRepository, UserKeySnapshot,
};
pub use request::{UserRequestAttribution, UserResourceCounts};
pub use search::{UserSearch, UserSearchPage};
pub use wallet::{
    AuditedUserWalletAdjustmentResult, UserWalletAdjustmentInput, UserWalletAdjustmentResult,
    UserWalletRepository,
};

pub struct UserRepository;

#[cfg(any(test, feature = "test-support"))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreateUserInput {
    pub username: String,
    pub nickname: String,
    pub currency: AccountCurrency,
    pub opening_balance: ManagerAmountMicros,
    pub created_at: i64,
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserAccountSnapshot {
    pub user: UserRoot,
    pub admission_policy: UserAdmissionPolicy,
    pub account_id: i64,
    pub currency: AccountCurrency,
    pub account_status: CreditAccountStatus,
    pub account_revision: i64,
    pub account_updated_at: i64,
    pub available_amount_picos: i64,
    pub consumed_amount_picos: i64,
    pub unknown_exposure_count: i64,
    pub balance_revision: i64,
    pub balance_updated_at: i64,
}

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
    Plan(#[from] crate::credit_replenishment::v2::PlanRepositoryErrorV2),
    #[error("invalid User: {0}")]
    InvalidUser(#[from] UserError),
    #[error("invalid opening balance: {0}")]
    InvalidAmount(#[from] CreditAmountError),
    #[error("invalid User wallet adjustment: {0}")]
    InvalidLedger(#[from] CreditLedgerError),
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

#[cfg(any(test, feature = "test-support"))]
#[derive(QueryableByName)]
struct UserAccountRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = Text)]
    username: String,
    #[diesel(sql_type = Text)]
    nickname: String,
    #[diesel(sql_type = Text)]
    role: String,
    #[diesel(sql_type = Bool)]
    is_enabled: bool,
    #[diesel(sql_type = Nullable<Integer>)]
    rate_limit_rpm: Option<i32>,
    #[diesel(sql_type = Nullable<Integer>)]
    max_concurrent_requests: Option<i32>,
    #[diesel(sql_type = Nullable<BigInt>)]
    policy_revision: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    policy_created_at: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    policy_updated_at: Option<i64>,
    #[diesel(sql_type = BigInt)]
    revision: i64,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
    #[diesel(sql_type = BigInt)]
    updated_at: i64,
    #[diesel(sql_type = BigInt)]
    account_id: i64,
    #[diesel(sql_type = Text)]
    currency_code: String,
    #[diesel(sql_type = Text)]
    account_status: String,
    #[diesel(sql_type = BigInt)]
    account_revision: i64,
    #[diesel(sql_type = BigInt)]
    account_updated_at: i64,
    #[diesel(sql_type = BigInt)]
    balance_revision: i64,
    #[diesel(sql_type = BigInt)]
    balance_updated_at: i64,
    #[diesel(sql_type = BigInt)]
    available_amount_picos: i64,
    #[diesel(sql_type = BigInt)]
    consumed_amount_picos: i64,
    #[diesel(sql_type = BigInt)]
    unknown_exposure_count: i64,
}

#[cfg(any(test, feature = "test-support"))]
impl UserAccountRow {
    fn decode(self) -> Result<UserAccountSnapshot, UserRepositoryError> {
        let admission_policy = UserAdmissionPolicy::from_state(UserAdmissionPolicyState {
            user_id: self.id,
            rate_limit_rpm: self.rate_limit_rpm,
            max_concurrent_requests: self.max_concurrent_requests,
            revision: self
                .policy_revision
                .ok_or(UserRepositoryError::Inconsistent)?,
            created_at: self
                .policy_created_at
                .ok_or(UserRepositoryError::Inconsistent)?,
            updated_at: self
                .policy_updated_at
                .ok_or(UserRepositoryError::Inconsistent)?,
        })
        .map_err(|_| UserRepositoryError::Inconsistent)?;
        let user = UserRoot::from_state(UserRootState {
            id: self.id,
            username: self.username,
            role: UserRole::from_str(&self.role).map_err(|_| UserRepositoryError::Inconsistent)?,
            nickname: self.nickname,
            is_enabled: self.is_enabled,
            revision: self.revision,
            created_at: self.created_at,
            updated_at: self.updated_at,
        })
        .map_err(|_| UserRepositoryError::Inconsistent)?;
        let currency = AccountCurrency::from_str(&self.currency_code)
            .map_err(|_| UserRepositoryError::Inconsistent)?;
        let account_status = match self.account_status.as_str() {
            "OPEN" => CreditAccountStatus::Open,
            "CLOSED" => CreditAccountStatus::Closed,
            _ => return Err(UserRepositoryError::Inconsistent),
        };
        if self.account_id <= 0
            || self.account_revision < 0
            || self.balance_revision < 0
            || self.account_updated_at < 0
            || self.balance_updated_at < 0
            || self.consumed_amount_picos < 0
            || self.unknown_exposure_count < 0
        {
            return Err(UserRepositoryError::Inconsistent);
        }
        Ok(UserAccountSnapshot {
            user,
            admission_policy,
            account_id: self.account_id,
            currency,
            account_status,
            account_revision: self.account_revision,
            account_updated_at: self.account_updated_at,
            available_amount_picos: self.available_amount_picos,
            consumed_amount_picos: self.consumed_amount_picos,
            unknown_exposure_count: self.unknown_exposure_count,
            balance_revision: self.balance_revision,
            balance_updated_at: self.balance_updated_at,
        })
    }
}

#[cfg(any(test, feature = "test-support"))]
const USER_ACCOUNT_SELECT: &str = "SELECT u.id,u.username,u.nickname,u.role,u.is_enabled,p.rate_limit_rpm,p.max_concurrent_requests,p.revision AS policy_revision,p.created_at AS policy_created_at,p.updated_at AS policy_updated_at,u.revision,u.created_at,u.updated_at,a.id AS account_id,a.currency_code,a.status AS account_status,a.revision AS account_revision,a.updated_at AS account_updated_at,b.revision AS balance_revision,b.updated_at AS balance_updated_at,b.available_amount_picos,b.consumed_amount_picos,b.unknown_exposure_count FROM users u LEFT JOIN user_admission_policy p ON p.user_id=u.id JOIN credit_account a ON a.user_id=u.id JOIN credit_balance_projection b ON b.credit_account_id=a.id";

fn map_user_insert_error(error: DieselError) -> UserRepositoryError {
    match &error {
        DieselError::DatabaseError(DatabaseErrorKind::UniqueViolation, details)
            if details.constraint_name() == Some("users_username_key")
                || details.message().contains("users.username") =>
        {
            UserRepositoryError::UsernameConflict
        }
        _ => UserRepositoryError::Database(error),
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
    /// One transaction owns the User, its independent account, the opening
    /// ledger event when nonzero, and its settled balance projection.
    #[cfg(any(test, feature = "test-support"))]
    pub async fn create_source28_with_account(
        database: &DatabaseRuntime,
        input: CreateUserInput,
    ) -> Result<UserAccountSnapshot, UserRepositoryError> {
        let user_id = database.id_generator().generate_id();
        let account_id = database.id_generator().generate_id();
        let user = UserRoot::create(user_id, input.username, input.nickname, input.created_at)?;
        let opening_amount_picos = input.opening_balance.to_picos()?;
        if opening_amount_picos > 0 {
            CreditBalanceProjection::default()
                .apply_transaction(CreditTransactionKind::OpeningGrant, opening_amount_picos)?;
        }
        let opening_transaction_id =
            (opening_amount_picos > 0).then(|| database.id_generator().generate_id());
        let state = user.state();
        let admission_policy = UserAdmissionPolicy::create(
            state.id,
            state.created_at,
            cyder_domain::user::UserAdmissionPolicyDraft {
                rate_limit_rpm: None,
                max_concurrent_requests: None,
            },
        )?;
        let epoch = Uuid::new_v4().to_string();
        let currency = input.currency;
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        use diesel_async::AsyncConnection;
                        conn.transaction::<(), UserRepositoryError, _>(async move |conn| {
                        let default_group = crate::system_setting::creation_default_group!(conn);
                        diesel_async::RunQueryDsl::execute(
                            diesel::sql_query("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES($1,$2,$3,$4,0,$5,$5,'user',NULL,$6,0)")
                                .bind::<BigInt,_>(state.id)
                                .bind::<Text,_>(&state.username)
                                .bind::<Text,_>(&state.nickname)
                                .bind::<Bool,_>(state.is_enabled)
                                .bind::<BigInt,_>(state.created_at)
                                .bind::<Text,_>(&epoch),
                            &mut *conn,
                        ).await.map_err(map_user_insert_error)?;
                        diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO user_admission_policy(user_id,rate_limit_rpm,max_concurrent_requests,revision,created_at,updated_at) VALUES($1,NULL,NULL,1,$2,$2)")
                            .bind::<BigInt,_>(state.id).bind::<BigInt,_>(state.created_at),&mut *conn).await?;
                        diesel_async::RunQueryDsl::execute(
                            diesel::sql_query("INSERT INTO credit_account(id,user_id,currency_code,status,revision,created_at,updated_at) VALUES($1,$2,$3,'OPEN',0,$4,$4)")
                                .bind::<BigInt,_>(account_id)
                                .bind::<BigInt,_>(state.id)
                                .bind::<Text,_>(currency.as_str())
                                .bind::<BigInt,_>(state.created_at),
                            &mut *conn,
                        ).await?;
                        if let Some(transaction_id) = opening_transaction_id {
                            diesel_async::RunQueryDsl::execute(
                                diesel::sql_query("INSERT INTO credit_transaction(id,credit_account_id,kind,amount_picos,created_at) VALUES($1,$2,'OPENING_GRANT',$3,$4)")
                                    .bind::<BigInt,_>(transaction_id)
                                    .bind::<BigInt,_>(account_id)
                                    .bind::<BigInt,_>(opening_amount_picos)
                                    .bind::<BigInt,_>(state.created_at),
                                &mut *conn,
                            ).await?;
                        }
                        diesel_async::RunQueryDsl::execute(
                            diesel::sql_query("INSERT INTO credit_balance_projection(credit_account_id,revision,available_amount_picos,consumed_amount_picos,unknown_exposure_count,updated_at) VALUES($1,$2,$3,0,0,$4)")
                                .bind::<BigInt,_>(account_id)
                                .bind::<BigInt,_>(i64::from(opening_transaction_id.is_some()))
                                .bind::<BigInt,_>(opening_amount_picos)
                                .bind::<BigInt,_>(state.created_at),
                            &mut *conn,
                        ).await?;
                        if let Some(group)=default_group {
                            diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO user_group_member(user_id,group_id) VALUES($1,$2)").bind::<BigInt,_>(state.id).bind::<BigInt,_>(group),&mut *conn).await?;
                        }
                        Ok(())
                        }).await
                    })?;
                    Ok(UserAccountSnapshot {
                        user,
                        admission_policy,
                        account_id,
                        currency,
                        account_status: CreditAccountStatus::Open,
                        account_revision: 0,
                        account_updated_at: state.created_at,
                        available_amount_picos: opening_amount_picos,
                        consumed_amount_picos: 0,
                        unknown_exposure_count: 0,
                        balance_revision: i64::from(opening_transaction_id.is_some()),
                        balance_updated_at: state.created_at,
                    })
                })
            })
            .await
    }

    /// Native User identity, policy and single-row wallet snapshot.
    pub async fn get(
        database: &DatabaseRuntime,
        user_id: i64,
    ) -> Result<v2::UserSnapshotV2, UserRepositoryError> {
        v2::UserRepositoryV2::get(database, user_id).await
    }
    #[cfg(any(test, feature = "test-support"))]
    pub async fn create_with_account(
        database: &DatabaseRuntime,
        input: CreateUserInput,
    ) -> Result<v2::UserSnapshotV2, UserRepositoryError> {
        v2::UserRepositoryV2::create_with_wallet(database, input).await
    }
    #[cfg(any(test, feature = "test-support"))]
    pub async fn get_retiring_source28(
        database: &DatabaseRuntime,
        user_id: i64,
    ) -> Result<UserAccountSnapshot, UserRepositoryError> {
        if user_id <= 0 {
            return Err(UserRepositoryError::InvalidUser(UserError::InvalidId));
        }
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let row = async_db_execute!(connection as conn, no_models, {
                        diesel_async::RunQueryDsl::get_result::<UserAccountRow>(
                            diesel::sql_query(format!("{USER_ACCOUNT_SELECT} WHERE u.id=$1"))
                                .bind::<BigInt, _>(user_id),
                            &mut **conn,
                        )
                        .await
                        .optional()
                    })?;
                    row.ok_or(UserRepositoryError::NotFound(user_id))?.decode()
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn get_retiring_source28_by_account_id(
        database: &DatabaseRuntime,
        account_id: i64,
    ) -> Result<Option<UserAccountSnapshot>, UserRepositoryError> {
        if account_id <= 0 {
            return Err(UserRepositoryError::InvalidUser(UserError::InvalidId));
        }
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let row = async_db_execute!(connection as conn, no_models, {
                        diesel_async::RunQueryDsl::get_result::<UserAccountRow>(
                            diesel::sql_query(format!("{USER_ACCOUNT_SELECT} WHERE a.id=$1"))
                                .bind::<BigInt, _>(account_id),
                            &mut **conn,
                        )
                        .await
                        .optional()
                    })?;
                    row.map(UserAccountRow::decode).transpose()
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn list_retiring_source28_account_snapshots_after(
        database: &DatabaseRuntime,
        after_account_id: Option<i64>,
        limit: usize,
    ) -> Result<Vec<UserAccountSnapshot>, UserRepositoryError> {
        if after_account_id.is_some_and(|id| id < 0) || limit == 0 || limit > 500 {
            return Err(UserRepositoryError::InvalidSearch(
                "invalid User account keyset page".into(),
            ));
        }
        let after_account_id = after_account_id.unwrap_or(0);
        let limit = i64::try_from(limit).map_err(|_| {
            UserRepositoryError::InvalidSearch("invalid User account page limit".into())
        })?;
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let rows = async_db_execute!(connection as conn, no_models, {
                        diesel_async::RunQueryDsl::load::<UserAccountRow>(
                            diesel::sql_query(format!(
                                "{USER_ACCOUNT_SELECT} WHERE a.id>$1 ORDER BY a.id LIMIT $2"
                            ))
                            .bind::<BigInt, _>(after_account_id)
                            .bind::<BigInt, _>(limit),
                            &mut **conn,
                        )
                        .await
                    })?;
                    rows.into_iter().map(UserAccountRow::decode).collect()
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn update(
        database: &DatabaseRuntime,
        user_id: i64,
        expected_revision: i64,
        now: i64,
        draft: UserUpdateDraft,
    ) -> Result<UserUpdateResult, UserRepositoryError> {
        Self::update_internal(
            database,
            user_id,
            expected_revision,
            now,
            draft,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    /// Use for production disable operations so the policy write, credential
    /// epoch rotation, and session revocation commit together.
    #[cfg(any(test, feature = "test-support"))]
    pub async fn update_with_auth_revocation(
        database: &DatabaseRuntime,
        user_id: i64,
        expected_revision: i64,
        now: i64,
        draft: UserUpdateDraft,
    ) -> Result<UserUpdateResult, UserRepositoryError> {
        Self::update_internal(
            database,
            user_id,
            expected_revision,
            now,
            draft,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn update_authenticated_audited(
        database: &DatabaseRuntime,
        user_id: i64,
        expected_revision: i64,
        now: i64,
        draft: UserUpdateDraft,
        server_timezone: chrono_tz::Tz,
        audit: DatabaseMutationAudit,
    ) -> Result<UserUpdateResult, UserRepositoryError> {
        Self::update_internal_in_timezone(
            database,
            user_id,
            expected_revision,
            now,
            draft,
            MutationAudit::Required(audit),
            Some(server_timezone),
        )
        .await
    }

    pub(crate) async fn update_internal(
        database: &DatabaseRuntime,
        user_id: i64,
        expected_revision: i64,
        now_ms: i64,
        draft: UserUpdateDraft,
        audit: MutationAudit,
    ) -> Result<UserUpdateResult, UserRepositoryError> {
        Self::update_internal_in_timezone(
            database,
            user_id,
            expected_revision,
            now_ms,
            draft,
            audit,
            None,
        )
        .await
    }
    #[cfg(any(test, feature = "test-support"))]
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
            MutationAudit::HistoricalFixture,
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
        audit: MutationAudit,
        server_timezone: Option<chrono_tz::Tz>,
    ) -> Result<UserUpdateResult, UserRepositoryError> {
        if user_id <= 0 {
            return Err(UserError::InvalidId.into());
        }
        let backend = database.backend();
        let generator = database.id_generator().clone();
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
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
                    crate::credit_replenishment::v2::transaction::coordinate_user_state!(conn,backend,generator,user_id,state.is_enabled,now_ms,server_timezone)?;
                }
                audit.require(OperationKind::UserUpdate, OperationTarget::User { id: state.id }, Some(state.revision))?;
                audit.require_summary(&AuditSummary::User { is_enabled: Some(state.is_enabled), role: None,
                    limits_changed: prior_policy.governance() != policy.governance(), credential_revision: None })?;
                append_mutation_audit!(conn, audit);
                Ok(UserUpdateResult { user: next, admission_policy: policy, changed: true, reenabled })
            })
        })).await
    }
}
