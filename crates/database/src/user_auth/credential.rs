use crate::operation_audit::{
    DatabaseMutationAudit,
    mutation::{MutationAudit, append_mutation_audit},
};
use cyder_domain::operation_audit::{AuditSummary, OperationKind, OperationTarget};
use std::str::FromStr;

use cyder_domain::{
    auth::{
        UserCredentialRecord, UserCredentialState, UserCredentialStateError,
        validate_manager_credential_epoch,
    },
    credit::{AccountCurrency, CreditAmountError, CreditBalanceProjection, ManagerAmountMicros},
    enums::CreditTransactionKind,
    user::{UserError, UserIdentity, UserRole, UserRoot},
};
use diesel::{
    QueryableByName,
    result::{DatabaseErrorKind, Error as DieselError},
    sql_types::{BigInt, Bool, Nullable, Text},
};
use thiserror::Error;

use crate::{
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};

pub struct UserAuthRepository;

/// The verifier and epoch are prepared before entering the database operation.
/// This type intentionally has no Debug or serialization implementation.
pub struct CreateAuthenticatedUserInput {
    pub username: String,
    pub nickname: String,
    pub currency: AccountCurrency,
    pub opening_balance: ManagerAmountMicros,
    pub password_verifier: String,
    pub credential_epoch: String,
    pub now_ms: i64,
}

pub struct NewUserSession {
    pub refresh_jti: String,
    pub signing_key_id: String,
    pub idle_expires_at: i64,
    pub absolute_expires_at: i64,
}

pub struct BootstrapAdminInput {
    pub nickname: String,
    pub currency: AccountCurrency,
    pub password_verifier: String,
    pub credential_epoch: String,
    pub now_ms: i64,

    pub session: NewUserSession,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CreatedAuthenticatedUser {
    pub user_id: i64,
    pub account_id: i64,
    pub credential_revision: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BootstrappedAdmin {
    pub user_id: i64,
    pub account_id: i64,
    pub session_id: i64,
    pub credential_revision: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChangedPasswordSession {
    pub session_id: i64,
    pub credential_revision: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserCredentialSummary {
    pub user_id: i64,
    pub role: UserRole,
    pub has_password: bool,
    pub credential_revision: i64,
}

impl From<&UserCredentialState> for UserCredentialSummary {
    fn from(state: &UserCredentialState) -> Self {
        Self {
            user_id: state.user_id(),
            role: state.role(),
            has_password: state.has_password(),
            credential_revision: state.credential_revision(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreateFailurePoint {
    None,
    AfterUser,
    AfterWallet,
    AfterLedger,
    AfterProjection,
    AfterDefaultMembership,
}

#[derive(Debug, Error)]
pub enum UserAuthRepositoryError {
    #[error("invalid User: {0}")]
    InvalidUser(#[from] UserError),
    #[error("invalid login credential: {0}")]
    InvalidCredential(#[from] UserCredentialStateError),
    #[error("invalid opening balance: {0}")]
    InvalidAmount(#[from] CreditAmountError),
    #[error("username already exists")]
    UsernameConflict,
    #[error("administrator is already initialized")]
    AlreadyInitialized,
    #[error("reserved administrator username is occupied")]
    AdminNameConflict,
    #[error("new session fields are invalid")]
    InvalidSession,
    #[error("current session is unavailable or belongs to another User")]
    SessionConflict,
    #[error("credential revision conflict")]
    CredentialRevisionConflict,
    #[error("User revision conflict")]
    UserRevisionConflict,
    #[error("administrator target is not permitted for this operation")]
    AdministratorTarget,
    #[error("User {0} does not exist")]
    NotFound(i64),
    #[error("stored User credential is inconsistent")]
    Inconsistent,
    #[error("injected User creation failure after {0}")]
    InjectedFailure(&'static str),
    #[error("database operation failed: {0}")]
    Database(#[from] DieselError),
    #[error("database runtime failed: {0}")]
    Runtime(#[from] PersistenceError),
}

#[derive(QueryableByName)]
struct CredentialRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = Text)]
    role: String,
    #[diesel(sql_type = Bool)]
    is_enabled: bool,
    #[diesel(sql_type = Nullable<Text>)]
    password_verifier: Option<String>,
    #[diesel(sql_type = Text)]
    credential_epoch: String,
    #[diesel(sql_type = BigInt)]
    credential_revision: i64,
    #[diesel(sql_type = BigInt)]
    updated_at: i64,
}

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type = BigInt)]
    value: i64,
}

#[derive(QueryableByName)]
struct IdentityRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = Text)]
    username: String,
}

use crate::system_setting::creation_default_group;

impl From<crate::system_setting::SystemSettingRepositoryError> for UserAuthRepositoryError {
    fn from(error: crate::system_setting::SystemSettingRepositoryError) -> Self {
        match error {
            crate::system_setting::SystemSettingRepositoryError::Database(error) => {
                Self::Database(error)
            }
            crate::system_setting::SystemSettingRepositoryError::Runtime(error) => {
                Self::Runtime(error)
            }
            _ => Self::Inconsistent,
        }
    }
}

#[derive(QueryableByName)]
struct UserStatusRow {
    #[diesel(sql_type = Text)]
    role: String,
    #[diesel(sql_type = Bool)]
    is_enabled: bool,
    #[diesel(sql_type = BigInt)]
    revision: i64,
    #[diesel(sql_type = BigInt)]
    updated_at: i64,
    #[diesel(sql_type = Text)]
    credential_epoch: String,
}

impl CredentialRow {
    fn decode(self) -> Result<UserCredentialState, UserAuthRepositoryError> {
        UserCredentialState::from_record(UserCredentialRecord {
            user_id: self.id,
            role: UserRole::from_str(&self.role)
                .map_err(|_| UserAuthRepositoryError::Inconsistent)?,
            is_enabled: self.is_enabled,
            password_verifier: self.password_verifier,
            credential_epoch: self.credential_epoch,
            credential_revision: self.credential_revision,
        })
        .map_err(|_| UserAuthRepositoryError::Inconsistent)
    }
}

fn map_insert_error(error: DieselError) -> UserAuthRepositoryError {
    match &error {
        DieselError::DatabaseError(DatabaseErrorKind::UniqueViolation, details)
            if details.constraint_name() == Some("users_username_key")
                || details.message().contains("users.username") =>
        {
            UserAuthRepositoryError::UsernameConflict
        }
        DieselError::DatabaseError(DatabaseErrorKind::UniqueViolation, details)
            if details.constraint_name() == Some("uq_users_single_admin")
                || details.message().contains("uq_users_single_admin") =>
        {
            UserAuthRepositoryError::AlreadyInitialized
        }
        _ => UserAuthRepositoryError::Database(error),
    }
}

impl UserAuthRepository {
    pub async fn bootstrap_admin(
        database: &DatabaseRuntime,
        input: BootstrapAdminInput,
    ) -> Result<BootstrappedAdmin, UserAuthRepositoryError> {
        let user_id = database.id_generator().generate_id();
        let account_id = database.id_generator().generate_id();
        let session_id = database.id_generator().generate_id();
        let user = UserRoot::create_admin_for_bootstrap(user_id, input.nickname, input.now_ms)?;
        let credential = UserCredentialState::bootstrap_admin(
            user_id,
            input.password_verifier,
            input.credential_epoch,
            input.now_ms,
        )?;
        if input.session.refresh_jti.is_empty()
            || input.session.refresh_jti.len() > 128
            || input.session.signing_key_id.is_empty()
            || input.session.signing_key_id.len() > 128
            || input.now_ms < 0
            || input.session.idle_expires_at <= input.now_ms
            || input.session.absolute_expires_at < input.session.idle_expires_at
        {
            return Err(UserAuthRepositoryError::InvalidSession);
        }
        let state = user.state();
        let verifier = credential
            .password_verifier()
            .ok_or(UserAuthRepositoryError::Inconsistent)?
            .to_owned();
        let epoch = credential.credential_epoch().to_owned();
        let currency = input.currency;
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, write_transaction(UserAuthRepositoryError), async move |conn| {
                let default_group_id=creation_default_group!(conn);
                let admin_count = diesel_async::RunQueryDsl::get_result::<CountRow>(
                    diesel::sql_query("SELECT COUNT(*) AS value FROM users WHERE role='admin'"), &mut *conn,
                ).await?.value;
                if admin_count != 0 { return Err(UserAuthRepositoryError::AlreadyInitialized); }
                let name_count = diesel_async::RunQueryDsl::get_result::<CountRow>(
                    diesel::sql_query("SELECT COUNT(*) AS value FROM users WHERE username='admin'"), &mut *conn,
                ).await?.value;
                if name_count != 0 { return Err(UserAuthRepositoryError::AdminNameConflict); }
                diesel_async::RunQueryDsl::execute(
                    diesel::sql_query("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES($1,'admin',$2,TRUE,0,$3,$3,'admin',$4,$5,1)")
                        .bind::<BigInt,_>(state.id)
                        .bind::<Text,_>(&state.nickname)
                        .bind::<BigInt,_>(state.created_at)
                        .bind::<Text,_>(&verifier)
                        .bind::<Text,_>(&epoch), &mut *conn,
                ).await.map_err(map_insert_error)?;
                diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO user_admission_policy(user_id,rate_limit_rpm,max_concurrent_requests,revision,created_at,updated_at) VALUES($1,NULL,NULL,1,$2,$2)").bind::<BigInt,_>(user_id).bind::<BigInt,_>(state.created_at),&mut *conn).await?;
                diesel_async::RunQueryDsl::execute(
                    diesel::sql_query("INSERT INTO credit_account(id,user_id,currency_code,status,revision,created_at,updated_at) VALUES($1,$2,$3,'OPEN',0,$4,$4)")
                        .bind::<BigInt,_>(account_id)
                        .bind::<BigInt,_>(state.id)
                        .bind::<Text,_>(currency.as_str())
                        .bind::<BigInt,_>(state.created_at), &mut *conn,
                ).await?;
                diesel_async::RunQueryDsl::execute(
                    diesel::sql_query("INSERT INTO credit_balance_projection(credit_account_id,revision,available_amount_picos,consumed_amount_picos,unknown_exposure_count,updated_at) VALUES($1,0,0,0,0,$2)")
                        .bind::<BigInt,_>(account_id)
                        .bind::<BigInt,_>(state.created_at), &mut *conn,
                ).await?;
                diesel_async::RunQueryDsl::execute(
                    diesel::sql_query("INSERT INTO user_auth_session(id,user_id,current_refresh_jti,refresh_generation,signing_key_id,credential_epoch,created_at,last_rotated_at,idle_expires_at,absolute_expires_at) VALUES($1,$2,$3,1,$4,$5,$6,$6,$7,$8)")
                        .bind::<BigInt,_>(session_id)
                        .bind::<BigInt,_>(user_id)
                        .bind::<Text,_>(&input.session.refresh_jti)
                        .bind::<Text,_>(&input.session.signing_key_id)
                        .bind::<Text,_>(&epoch)
                        .bind::<BigInt,_>(input.now_ms)
                        .bind::<BigInt,_>(input.session.idle_expires_at)
                        .bind::<BigInt,_>(input.session.absolute_expires_at), &mut *conn,
                ).await?;
                if let Some(group)=default_group_id {
                    diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO user_group_member(user_id,group_id) VALUES($1,$2)").bind::<BigInt,_>(user_id).bind::<BigInt,_>(group),&mut *conn).await?;
                }
                Ok(BootstrappedAdmin { user_id, account_id, session_id, credential_revision: 1 })
            })
        })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn create_user(
        database: &DatabaseRuntime,
        input: CreateAuthenticatedUserInput,
    ) -> Result<CreatedAuthenticatedUser, UserAuthRepositoryError> {
        Self::create_user_inner(
            database,
            database.id_generator().generate_id(),
            input,
            CreateFailurePoint::None,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    /// Failure injection is used only by candidate transaction tests.
    #[cfg(feature = "test-support")]
    pub async fn create_user_with_failure(
        database: &DatabaseRuntime,
        input: CreateAuthenticatedUserInput,
        failure: CreateFailurePoint,
    ) -> Result<CreatedAuthenticatedUser, UserAuthRepositoryError> {
        Self::create_user_inner(
            database,
            database.id_generator().generate_id(),
            input,
            failure,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn create_user_audited(
        database: &DatabaseRuntime,
        user_id: i64,
        input: CreateAuthenticatedUserInput,
        audit: DatabaseMutationAudit,
    ) -> Result<CreatedAuthenticatedUser, UserAuthRepositoryError> {
        Self::create_user_inner(
            database,
            user_id,
            input,
            CreateFailurePoint::None,
            MutationAudit::Required(audit),
        )
        .await
    }

    async fn create_user_inner(
        database: &DatabaseRuntime,
        user_id: i64,
        input: CreateAuthenticatedUserInput,
        failure: CreateFailurePoint,
        audit: MutationAudit,
    ) -> Result<CreatedAuthenticatedUser, UserAuthRepositoryError> {
        let account_id = database.id_generator().generate_id();
        let user = UserRoot::create(user_id, input.username, input.nickname, input.now_ms)?;
        let credential = UserCredentialState::new_user(
            user_id,
            input.password_verifier,
            input.credential_epoch,
            input.now_ms,
        )?;
        let opening_picos = input.opening_balance.to_picos()?;
        if opening_picos > 0 {
            CreditBalanceProjection::default()
                .apply_transaction(CreditTransactionKind::OpeningGrant, opening_picos)
                .map_err(|_| UserAuthRepositoryError::Inconsistent)?;
        }
        let ledger_id = (opening_picos > 0).then(|| database.id_generator().generate_id());
        let state = user.state();
        let verifier = credential
            .password_verifier()
            .ok_or(UserAuthRepositoryError::Inconsistent)?
            .to_owned();
        let epoch = credential.credential_epoch().to_owned();
        let currency = input.currency;
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, write_transaction(UserAuthRepositoryError), async move |conn| {
                        let default_group_id=creation_default_group!(conn);
                        diesel_async::RunQueryDsl::execute(
                            diesel::sql_query("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES($1,$2,$3,TRUE,0,$4,$4,'user',$5,$6,1)")
                                .bind::<BigInt,_>(state.id)
                                .bind::<Text,_>(&state.username)
                                .bind::<Text,_>(&state.nickname)
                                .bind::<BigInt,_>(state.created_at)
                                .bind::<Text,_>(&verifier)
                                .bind::<Text,_>(&epoch),
                            &mut *conn,
                        ).await.map_err(map_insert_error)?;
                        diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO user_admission_policy(user_id,rate_limit_rpm,max_concurrent_requests,revision,created_at,updated_at) VALUES($1,NULL,NULL,1,$2,$2)").bind::<BigInt,_>(state.id).bind::<BigInt,_>(state.created_at),&mut *conn).await?;
                        if failure == CreateFailurePoint::AfterUser { return Err(UserAuthRepositoryError::InjectedFailure("User")); }
                        diesel_async::RunQueryDsl::execute(
                            diesel::sql_query("INSERT INTO credit_account(id,user_id,currency_code,status,revision,created_at,updated_at) VALUES($1,$2,$3,'OPEN',0,$4,$4)")
                                .bind::<BigInt,_>(account_id)
                                .bind::<BigInt,_>(state.id)
                                .bind::<Text,_>(currency.as_str())
                                .bind::<BigInt,_>(state.created_at),
                            &mut *conn,
                        ).await?;
                        if failure == CreateFailurePoint::AfterWallet { return Err(UserAuthRepositoryError::InjectedFailure("wallet")); }
                        if let Some(ledger_id) = ledger_id {
                            diesel_async::RunQueryDsl::execute(
                                diesel::sql_query("INSERT INTO credit_transaction(id,credit_account_id,kind,amount_picos,created_at) VALUES($1,$2,'OPENING_GRANT',$3,$4)")
                                    .bind::<BigInt,_>(ledger_id)
                                    .bind::<BigInt,_>(account_id)
                                    .bind::<BigInt,_>(opening_picos)
                                    .bind::<BigInt,_>(state.created_at),
                                &mut *conn,
                            ).await?;
                        }
                        if failure == CreateFailurePoint::AfterLedger { return Err(UserAuthRepositoryError::InjectedFailure("ledger")); }
                        diesel_async::RunQueryDsl::execute(
                            diesel::sql_query("INSERT INTO credit_balance_projection(credit_account_id,revision,available_amount_picos,consumed_amount_picos,unknown_exposure_count,updated_at) VALUES($1,$2,$3,0,0,$4)")
                                .bind::<BigInt,_>(account_id)
                                .bind::<BigInt,_>(i64::from(ledger_id.is_some()))
                                .bind::<BigInt,_>(opening_picos)
                                .bind::<BigInt,_>(state.created_at),
                            &mut *conn,
                        ).await?;
                        if failure == CreateFailurePoint::AfterProjection { return Err(UserAuthRepositoryError::InjectedFailure("projection")); }
                        if let Some(group_id) = default_group_id {
                            diesel_async::RunQueryDsl::execute(
                                diesel::sql_query("INSERT INTO user_group_member(user_id,group_id) VALUES($1,$2)")
                                    .bind::<BigInt,_>(state.id)
                                    .bind::<BigInt,_>(group_id),
                                &mut *conn,
                            ).await?;
                            if failure == CreateFailurePoint::AfterDefaultMembership {
                                return Err(UserAuthRepositoryError::InjectedFailure("default membership"));
                            }
                        }
                        audit.require(OperationKind::UserCreate, OperationTarget::User { id: user_id }, Some(0))?;
                        audit.require_summary(&AuditSummary::User { is_enabled: Some(true), role: Some(UserRole::User), limits_changed: false,
                            credential_revision: Some(credential.credential_revision()) })?;
                        append_mutation_audit!(conn, audit);
                        Ok(CreatedAuthenticatedUser { user_id, account_id, credential_revision: credential.credential_revision() })
                    })
                })
            })
            .await
    }

    pub async fn load(
        database: &DatabaseRuntime,
        user_id: i64,
    ) -> Result<UserCredentialState, UserAuthRepositoryError> {
        if user_id <= 0 {
            return Err(UserAuthRepositoryError::InvalidUser(UserError::InvalidId));
        }
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            let row = async_db_execute!(connection as conn, no_models, {
                diesel_async::RunQueryDsl::get_result::<CredentialRow>(
                    diesel::sql_query("SELECT id,role,is_enabled,password_verifier,credential_epoch,credential_revision,updated_at FROM users WHERE id=$1")
                        .bind::<BigInt,_>(user_id), &mut **conn,
                ).await.optional()
            })?;
            row.ok_or(UserAuthRepositoryError::NotFound(user_id))?.decode()
        })).await
    }

    pub async fn load_by_username(
        database: &DatabaseRuntime,
        username: &str,
    ) -> Result<Option<UserCredentialState>, UserAuthRepositoryError> {
        if cyder_domain::user::Username::parse(username).is_err() {
            return Ok(None);
        }
        let username = username.to_owned();
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            let row = async_db_execute!(connection as conn, no_models, {
                diesel_async::RunQueryDsl::get_result::<CredentialRow>(
                    diesel::sql_query("SELECT id,role,is_enabled,password_verifier,credential_epoch,credential_revision,updated_at FROM users WHERE username=$1")
                        .bind::<Text,_>(&username), &mut **conn,
                ).await.optional()
            })?;
            row.map(CredentialRow::decode).transpose()
        })).await
    }

    pub async fn summary(
        database: &DatabaseRuntime,
        user_id: i64,
    ) -> Result<UserCredentialSummary, UserAuthRepositoryError> {
        let state = Self::load(database, user_id).await?;
        Ok(UserCredentialSummary::from(&state))
    }

    pub async fn identity(
        database: &DatabaseRuntime,
        user_id: i64,
    ) -> Result<UserIdentity, UserAuthRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let row = async_db_execute!(connection as conn, no_models, {
                        diesel_async::RunQueryDsl::get_result::<IdentityRow>(
                            diesel::sql_query("SELECT id,username FROM users WHERE id=$1")
                                .bind::<BigInt, _>(user_id),
                            &mut **conn,
                        )
                        .await
                        .optional()
                    })?
                    .ok_or(UserAuthRepositoryError::NotFound(user_id))?;
                    UserIdentity::try_new(row.id, &row.username)
                        .map_err(UserAuthRepositoryError::InvalidUser)
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn reset_user_password(
        database: &DatabaseRuntime,
        user_id: i64,
        expected_credential_revision: i64,
        new_verifier: String,
        new_epoch: String,
        now_ms: i64,
    ) -> Result<i64, UserAuthRepositoryError> {
        Self::reset_user_password_with_audit(
            database,
            user_id,
            expected_credential_revision,
            new_verifier,
            new_epoch,
            now_ms,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn reset_user_password_audited(
        database: &DatabaseRuntime,
        user_id: i64,
        expected_credential_revision: i64,
        new_verifier: String,
        new_epoch: String,
        now_ms: i64,
        audit: DatabaseMutationAudit,
    ) -> Result<i64, UserAuthRepositoryError> {
        Self::reset_user_password_with_audit(
            database,
            user_id,
            expected_credential_revision,
            new_verifier,
            new_epoch,
            now_ms,
            MutationAudit::Required(audit),
        )
        .await
    }

    async fn reset_user_password_with_audit(
        database: &DatabaseRuntime,
        user_id: i64,
        expected_credential_revision: i64,
        new_verifier: String,
        new_epoch: String,
        now_ms: i64,
        audit: MutationAudit,
    ) -> Result<i64, UserAuthRepositoryError> {
        if user_id <= 0 {
            return Err(UserAuthRepositoryError::InvalidUser(UserError::InvalidId));
        }
        let backend = database.backend();
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, write_transaction(UserAuthRepositoryError), async move |conn| {
                let query = if backend == crate::runtime::DatabaseBackendKind::Postgres {
                    "SELECT id,role,is_enabled,password_verifier,credential_epoch,credential_revision,updated_at FROM users WHERE id=$1 FOR UPDATE"
                } else {
                    "SELECT id,role,is_enabled,password_verifier,credential_epoch,credential_revision,updated_at FROM users WHERE id=$1"
                };
                let row = diesel_async::RunQueryDsl::get_result::<CredentialRow>(
                    diesel::sql_query(query).bind::<BigInt,_>(user_id), &mut *conn,
                ).await.optional()?.ok_or(UserAuthRepositoryError::NotFound(user_id))?;
                if now_ms<row.updated_at {return Err(UserAuthRepositoryError::Inconsistent);}
                let current=row.decode()?;
                if current.role().is_admin() { return Err(UserAuthRepositoryError::AdministratorTarget); }
                let next = current.replace_password(expected_credential_revision, new_verifier, new_epoch, now_ms)
                    .map_err(|error| if error == UserCredentialStateError::RevisionConflict {
                        UserAuthRepositoryError::CredentialRevisionConflict
                    } else { UserAuthRepositoryError::InvalidCredential(error) })?;
                let changed = diesel_async::RunQueryDsl::execute(
                    diesel::sql_query("UPDATE users SET password_verifier=$1,credential_epoch=$2,credential_revision=$3,updated_at=$4 WHERE id=$5 AND role IN ('user','manager') AND credential_revision=$6")
                        .bind::<Text,_>(next.password_verifier().ok_or(UserAuthRepositoryError::Inconsistent)?)
                        .bind::<Text,_>(next.credential_epoch())
                        .bind::<BigInt,_>(next.credential_revision())

                        .bind::<BigInt,_>(now_ms)
                        .bind::<BigInt,_>(user_id)
                        .bind::<BigInt,_>(expected_credential_revision), &mut *conn,
                ).await?;
                if changed != 1 { return Err(UserAuthRepositoryError::CredentialRevisionConflict); }
                diesel_async::RunQueryDsl::execute(
                    diesel::sql_query("UPDATE user_auth_session SET revoked_at=CASE WHEN created_at>$1 THEN created_at ELSE $1 END,revoked_reason='password-reset' WHERE user_id=$2 AND revoked_at IS NULL")
                        .bind::<BigInt,_>(now_ms).bind::<BigInt,_>(user_id), &mut *conn,
                ).await?;
                audit.require(OperationKind::UserPasswordReset, OperationTarget::User { id: user_id }, Some(next.credential_revision()))?;
                audit.require_summary(&AuditSummary::Security { password_changed: true, totp_changed: false, sessions_invalidated: true,
                    credential_revision: Some(next.credential_revision()) })?;
                append_mutation_audit!(conn, audit);
                Ok(next.credential_revision())
            })
        })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn change_own_password(
        database: &DatabaseRuntime,
        user_id: i64,
        current_session_id: i64,
        expected_credential_revision: i64,
        new_verifier: String,
        new_epoch: String,
        now_ms: i64,
        session: NewUserSession,
    ) -> Result<ChangedPasswordSession, UserAuthRepositoryError> {
        Self::change_own_password_with_source(
            database,
            user_id,
            current_session_id,
            expected_credential_revision,
            new_verifier,
            new_epoch,
            now_ms,
            session,
            crate::operation_audit::SelfSecurityAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn change_own_password_with_audit_source(
        database: &DatabaseRuntime,
        user_id: i64,
        current_session_id: i64,
        expected_credential_revision: i64,
        new_verifier: String,
        new_epoch: String,
        now_ms: i64,
        session: NewUserSession,
        source: crate::operation_audit::SelfSecurityAudit,
    ) -> Result<ChangedPasswordSession, UserAuthRepositoryError> {
        Self::change_own_password_with_source(
            database,
            user_id,
            current_session_id,
            expected_credential_revision,
            new_verifier,
            new_epoch,
            now_ms,
            session,
            source,
        )
        .await
    }

    async fn change_own_password_with_source(
        database: &DatabaseRuntime,
        user_id: i64,
        current_session_id: i64,
        expected_credential_revision: i64,
        new_verifier: String,
        new_epoch: String,
        now_ms: i64,
        session: NewUserSession,
        source: crate::operation_audit::SelfSecurityAudit,
    ) -> Result<ChangedPasswordSession, UserAuthRepositoryError> {
        if user_id <= 0 || current_session_id <= 0 {
            return Err(UserAuthRepositoryError::SessionConflict);
        }
        if session.refresh_jti.is_empty()
            || session.refresh_jti.len() > 128
            || session.signing_key_id.is_empty()
            || session.signing_key_id.len() > 128
            || now_ms < 0
            || session.idle_expires_at <= now_ms
            || session.absolute_expires_at < session.idle_expires_at
        {
            return Err(UserAuthRepositoryError::InvalidSession);
        }
        let new_session_id = database.id_generator().generate_id();
        let backend = database.backend();
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, write_transaction(UserAuthRepositoryError), async move |conn| {
                let query = if backend == crate::runtime::DatabaseBackendKind::Postgres {
                    "SELECT id,role,is_enabled,password_verifier,credential_epoch,credential_revision,updated_at FROM users WHERE id=$1 FOR UPDATE"
                } else {
                    "SELECT id,role,is_enabled,password_verifier,credential_epoch,credential_revision,updated_at FROM users WHERE id=$1"
                };
                let row = diesel_async::RunQueryDsl::get_result::<CredentialRow>(
                    diesel::sql_query(query).bind::<BigInt,_>(user_id), &mut *conn,
                ).await.optional()?.ok_or(UserAuthRepositoryError::NotFound(user_id))?;
                if now_ms<row.updated_at {return Err(UserAuthRepositoryError::Inconsistent);}
                let current=row.decode()?;
                if !current.can_authenticate() { return Err(UserAuthRepositoryError::SessionConflict); }
                let active_session = diesel_async::RunQueryDsl::get_result::<CountRow>(
                    diesel::sql_query("SELECT COUNT(*) AS value FROM user_auth_session WHERE id=$1 AND user_id=$2 AND credential_epoch=$3 AND revoked_at IS NULL AND idle_expires_at>$4 AND absolute_expires_at>$4")
                        .bind::<BigInt,_>(current_session_id)
                        .bind::<BigInt,_>(user_id)
                        .bind::<Text,_>(current.credential_epoch())
                        .bind::<BigInt,_>(now_ms), &mut *conn,
                ).await?.value;
                if active_session != 1 { return Err(UserAuthRepositoryError::SessionConflict); }
                let next = current.replace_password(expected_credential_revision, new_verifier, new_epoch, now_ms)
                    .map_err(|error| if error == UserCredentialStateError::RevisionConflict {
                        UserAuthRepositoryError::CredentialRevisionConflict
                    } else { UserAuthRepositoryError::InvalidCredential(error) })?;
                let changed = diesel_async::RunQueryDsl::execute(
                    diesel::sql_query("UPDATE users SET password_verifier=$1,credential_epoch=$2,credential_revision=$3,updated_at=$4 WHERE id=$5 AND credential_revision=$6 AND is_enabled=TRUE")
                        .bind::<Text,_>(next.password_verifier().ok_or(UserAuthRepositoryError::Inconsistent)?)
                        .bind::<Text,_>(next.credential_epoch())
                        .bind::<BigInt,_>(next.credential_revision())

                        .bind::<BigInt,_>(now_ms)
                        .bind::<BigInt,_>(user_id)
                        .bind::<BigInt,_>(expected_credential_revision), &mut *conn,
                ).await?;
                if changed != 1 { return Err(UserAuthRepositoryError::CredentialRevisionConflict); }
                diesel_async::RunQueryDsl::execute(
                    diesel::sql_query("UPDATE user_auth_session SET revoked_at=CASE WHEN created_at>$1 THEN created_at ELSE $1 END,revoked_reason='password-changed' WHERE user_id=$2 AND revoked_at IS NULL")
                        .bind::<BigInt,_>(now_ms).bind::<BigInt,_>(user_id), &mut *conn,
                ).await?;
                diesel_async::RunQueryDsl::execute(
                    diesel::sql_query("INSERT INTO user_auth_session(id,user_id,current_refresh_jti,refresh_generation,signing_key_id,credential_epoch,created_at,last_rotated_at,idle_expires_at,absolute_expires_at) VALUES($1,$2,$3,1,$4,$5,$6,$6,$7,$8)")
                        .bind::<BigInt,_>(new_session_id)
                        .bind::<BigInt,_>(user_id)
                        .bind::<Text,_>(&session.refresh_jti)
                        .bind::<Text,_>(&session.signing_key_id)
                        .bind::<Text,_>(next.credential_epoch())
                        .bind::<BigInt,_>(now_ms)
                        .bind::<BigInt,_>(session.idle_expires_at)
                        .bind::<BigInt,_>(session.absolute_expires_at), &mut *conn,
                ).await?;
                source.require(OperationKind::SelfPasswordChange, user_id, current.role(), Some(next.credential_revision()), &AuditSummary::Security { password_changed: true, totp_changed: false, sessions_invalidated: true, credential_revision: Some(next.credential_revision()) })?;
                crate::operation_audit::self_security::append_self_security_audit!(conn, source);
                Ok(ChangedPasswordSession { session_id: new_session_id, credential_revision: next.credential_revision() })
            })
        })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn disable_user(
        database: &DatabaseRuntime,
        user_id: i64,
        expected_user_revision: i64,
        new_epoch: String,
        now_ms: i64,
    ) -> Result<i64, UserAuthRepositoryError> {
        if user_id <= 0 {
            return Err(UserAuthRepositoryError::InvalidUser(UserError::InvalidId));
        }
        validate_manager_credential_epoch(&new_epoch).map_err(|_| {
            UserAuthRepositoryError::InvalidCredential(UserCredentialStateError::InvalidEpoch)
        })?;
        if now_ms < 0 {
            return Err(UserAuthRepositoryError::Inconsistent);
        }
        let backend = database.backend();
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, write_transaction(UserAuthRepositoryError), async move |conn| {
                let query = if backend == crate::runtime::DatabaseBackendKind::Postgres {
                    "SELECT role,is_enabled,revision,updated_at,credential_epoch FROM users WHERE id=$1 FOR UPDATE"
                } else {
                    "SELECT role,is_enabled,revision,updated_at,credential_epoch FROM users WHERE id=$1"
                };
                let current = diesel_async::RunQueryDsl::get_result::<UserStatusRow>(
                    diesel::sql_query(query).bind::<BigInt,_>(user_id), &mut *conn,
                ).await.optional()?.ok_or(UserAuthRepositoryError::NotFound(user_id))?;
                if UserRole::from_str(&current.role).map_err(|_| UserAuthRepositoryError::Inconsistent)?.is_admin() {
                    return Err(UserAuthRepositoryError::AdministratorTarget);
                }
                if current.revision != expected_user_revision || !current.is_enabled {
                    return Err(UserAuthRepositoryError::UserRevisionConflict);
                }
                if current.credential_epoch == new_epoch { return Err(UserAuthRepositoryError::InvalidCredential(UserCredentialStateError::EpochUnchanged)); }
                if now_ms < current.updated_at { return Err(UserAuthRepositoryError::Inconsistent); }
                let next_revision = current.revision.checked_add(1).ok_or(UserAuthRepositoryError::Inconsistent)?;
                let changed = diesel_async::RunQueryDsl::execute(
                    diesel::sql_query("UPDATE users SET is_enabled=FALSE,revision=$1,updated_at=$2,credential_epoch=$3 WHERE id=$4 AND role IN ('user','manager') AND is_enabled=TRUE AND revision=$5")
                        .bind::<BigInt,_>(next_revision)
                        .bind::<BigInt,_>(now_ms)
                        .bind::<Text,_>(&new_epoch)
                        .bind::<BigInt,_>(user_id)
                        .bind::<BigInt,_>(expected_user_revision), &mut *conn,
                ).await?;
                if changed != 1 { return Err(UserAuthRepositoryError::UserRevisionConflict); }
                diesel_async::RunQueryDsl::execute(
                    diesel::sql_query("UPDATE user_auth_session SET revoked_at=CASE WHEN created_at>$1 THEN created_at ELSE $1 END,revoked_reason='user-disabled' WHERE user_id=$2 AND revoked_at IS NULL")
                        .bind::<BigInt,_>(now_ms).bind::<BigInt,_>(user_id), &mut *conn,
                ).await?;
                Ok(next_revision)
            })
        })).await
    }
}
