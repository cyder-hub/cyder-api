//! Candidate-Schema User owner. Startup and public routes switch together in
//! the coordinated cutover; source-Schema services continue to own production.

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
    user::{UserError, UserMutationPlan, UserRole, UserRoot, UserRootState, UserUpdateDraft},
};
use diesel::{
    QueryableByName,
    result::{DatabaseErrorKind, Error as DieselError},
    sql_types::{BigInt, Bool, Integer, Nullable, Text},
};
use thiserror::Error;
use uuid::Uuid;

use crate::{
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};

mod key;
mod request;
mod search;
pub mod self_credit;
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserAccountSnapshot {
    pub user: UserRoot,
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
    pub reenabled: bool,
}

#[derive(Debug, Error)]
pub enum UserRepositoryError {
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

#[derive(QueryableByName)]
struct UserAccountRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = Text)]
    username: String,
    #[diesel(sql_type = Text)]
    nickname: String,
    #[diesel(sql_type = Bool)]
    is_enabled: bool,
    #[diesel(sql_type = Nullable<Integer>)]
    rate_limit_rpm: Option<i32>,
    #[diesel(sql_type = Nullable<Integer>)]
    max_concurrent_requests: Option<i32>,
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

impl UserAccountRow {
    fn decode(self) -> Result<UserAccountSnapshot, UserRepositoryError> {
        let user = UserRoot::from_state(UserRootState {
            id: self.id,
            username: self.username,
            role: UserRole::User,
            nickname: self.nickname,
            is_enabled: self.is_enabled,
            rate_limit_rpm: self.rate_limit_rpm,
            max_concurrent_requests: self.max_concurrent_requests,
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

const USER_ACCOUNT_SELECT: &str = "SELECT u.id,u.username,u.nickname,u.is_enabled,u.rate_limit_rpm,u.max_concurrent_requests,u.revision,u.created_at,u.updated_at,a.id AS account_id,a.currency_code,a.status AS account_status,a.revision AS account_revision,a.updated_at AS account_updated_at,b.revision AS balance_revision,b.updated_at AS balance_updated_at,b.available_amount_picos,b.consumed_amount_picos,b.unknown_exposure_count FROM users u JOIN credit_account a ON a.user_id=u.id JOIN credit_balance_projection b ON b.credit_account_id=a.id";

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
    /// One transaction owns the User, its independent account, the opening
    /// ledger event when nonzero, and its settled balance projection.
    #[cfg(any(test, feature = "test-support"))]
    pub async fn create_with_account(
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
        let currency = input.currency;
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        use diesel_async::AsyncConnection;
                        conn.transaction::<(), UserRepositoryError, _>(async move |conn| {
                        diesel_async::RunQueryDsl::execute(
                            diesel::sql_query("INSERT INTO users(id,username,nickname,is_enabled,rate_limit_rpm,max_concurrent_requests,revision,created_at,updated_at) VALUES($1,$2,$3,$4,NULL,NULL,0,$5,$5)")
                                .bind::<BigInt,_>(state.id)
                                .bind::<Text,_>(&state.username)
                                .bind::<Text,_>(&state.nickname)
                                .bind::<Bool,_>(state.is_enabled)
                                .bind::<BigInt,_>(state.created_at),
                            &mut *conn,
                        ).await.map_err(map_user_insert_error)?;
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
                        Ok(())
                        }).await
                    })?;
                    Ok(UserAccountSnapshot {
                        user,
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

    pub async fn get(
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

    pub async fn get_by_account_id(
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

    pub async fn list_account_snapshots_after(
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
            false,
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
            true,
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
        audit: DatabaseMutationAudit,
    ) -> Result<UserUpdateResult, UserRepositoryError> {
        Self::update_internal(
            database,
            user_id,
            expected_revision,
            now,
            draft,
            true,
            MutationAudit::Required(audit),
        )
        .await
    }

    pub(crate) async fn update_internal(
        database: &DatabaseRuntime,
        user_id: i64,
        expected_revision: i64,
        now: i64,
        draft: UserUpdateDraft,
        auth_revocation: bool,
        audit: MutationAudit,
    ) -> Result<UserUpdateResult, UserRepositoryError> {
        if user_id <= 0 {
            return Err(UserRepositoryError::InvalidUser(UserError::InvalidId));
        }
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        use diesel_async::AsyncConnection;
                        conn.transaction::<UserUpdateResult, UserRepositoryError, _>(async move |conn| {
                        let row = diesel_async::RunQueryDsl::get_result::<UserAccountRow>(
                            diesel::sql_query(format!("{USER_ACCOUNT_SELECT} WHERE u.id=$1"))
                                .bind::<BigInt,_>(user_id),
                            &mut *conn,
                        ).await.optional()?;
                        let user = row.ok_or(UserRepositoryError::NotFound(user_id))?.decode()?.user;
                            let plan = user.plan_update(expected_revision, now, draft).map_err(|error| {
                                if error == UserError::RevisionConflict {
                                    UserRepositoryError::RevisionConflict
                                } else {
                                    UserRepositoryError::InvalidUser(error)
                                }
                            })?;
                        let UserMutationPlan::Update { next, reenabled, .. } = plan else {
                            return Ok(UserUpdateResult { user, reenabled: false });
                        };
                        let state = next.state();
                        let disabling = auth_revocation && user.is_enabled() && !state.is_enabled;
                        let changed = if disabling {
                            diesel_async::RunQueryDsl::execute(
                                diesel::sql_query("UPDATE users SET nickname=$1,is_enabled=$2,rate_limit_rpm=$3,max_concurrent_requests=$4,revision=$5,updated_at=$6,credential_epoch=$7 WHERE id=$8 AND revision=$9")
                                .bind::<Text,_>(&state.nickname)
                                .bind::<Bool,_>(state.is_enabled)
                                .bind::<Nullable<Integer>,_>(state.rate_limit_rpm)
                                .bind::<Nullable<Integer>,_>(state.max_concurrent_requests)
                                .bind::<BigInt,_>(state.revision)
                                .bind::<BigInt,_>(state.updated_at)
                                .bind::<Text,_>(Uuid::new_v4().hyphenated().to_string())
                                .bind::<BigInt,_>(state.id)
                                .bind::<BigInt,_>(expected_revision),
                                &mut *conn,
                            ).await?
                        } else {
                            diesel_async::RunQueryDsl::execute(
                                diesel::sql_query("UPDATE users SET nickname=$1,is_enabled=$2,rate_limit_rpm=$3,max_concurrent_requests=$4,revision=$5,updated_at=$6 WHERE id=$7 AND revision=$8")
                                    .bind::<Text,_>(&state.nickname)
                                    .bind::<Bool,_>(state.is_enabled)
                                    .bind::<Nullable<Integer>,_>(state.rate_limit_rpm)
                                    .bind::<Nullable<Integer>,_>(state.max_concurrent_requests)
                                    .bind::<BigInt,_>(state.revision)
                                    .bind::<BigInt,_>(state.updated_at)
                                    .bind::<BigInt,_>(state.id)
                                    .bind::<BigInt,_>(expected_revision),
                                &mut *conn,
                            ).await?
                        };
                        if changed != 1 {
                            return Err(UserRepositoryError::RevisionConflict);
                        }
                        if disabling {
                            diesel_async::RunQueryDsl::execute(
                                diesel::sql_query("UPDATE user_auth_session SET revoked_at=CASE WHEN created_at>$1 THEN created_at ELSE $1 END,revoked_reason='user-disabled' WHERE user_id=$2 AND revoked_at IS NULL")
                                    .bind::<BigInt,_>(now / 1000)
                                    .bind::<BigInt,_>(state.id),
                                &mut *conn,
                            ).await?;
                        }
                        audit.require(OperationKind::UserUpdate, OperationTarget::User { id: state.id }, Some(state.revision))?;
                        audit.require_summary(&AuditSummary::User {
                            is_enabled: Some(state.is_enabled), role: None,
                            limits_changed: user.state().rate_limit_rpm != state.rate_limit_rpm || user.state().max_concurrent_requests != state.max_concurrent_requests,
                            credential_revision: None,
                        })?;
                        append_mutation_audit!(conn, audit);
                        Ok(UserUpdateResult { user: next, reenabled })
                        }).await
                    })
                })
            })
            .await
    }
}
