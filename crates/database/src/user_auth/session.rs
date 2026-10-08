use std::{fmt, str::FromStr};

use cyder_domain::{
    auth::validate_manager_credential_epoch,
    user::{UserRole, Username},
};
use diesel::{
    QueryableByName,
    result::Error as DieselError,
    sql_types::{BigInt, Bool, Nullable, Text},
};
use thiserror::Error;

use crate::{
    error::PersistenceError,
    runtime::{
        DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute,
    },
};

use super::credential::NewUserSession;

pub struct UserSessionRepository;

#[derive(QueryableByName)]
struct LogoutOwnerRow {
    #[diesel(sql_type = Text)]
    role: String,
    #[diesel(sql_type = Bool)]
    is_enabled: bool,
    #[diesel(sql_type = Text)]
    credential_epoch: String,
}

#[derive(QueryableByName)]
struct LogoutCountRow {
    #[diesel(sql_type = BigInt)]
    value: i64,
}

#[derive(Clone, PartialEq, Eq)]
pub struct UserAuthSession {
    pub id: i64,
    pub user_id: i64,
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

impl fmt::Debug for UserAuthSession {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("UserAuthSession")
            .field("id", &self.id)
            .field("user_id", &self.user_id)
            .field("refresh_generation", &self.refresh_generation)
            .field("session_version", &self.session_version)
            .field("revoked", &self.revoked_at.is_some())
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthRequestContext {
    pub user_id: i64,
    pub username: Username,
    pub nickname: String,
    pub role: UserRole,
    pub session_id: i64,
    pub session_version: i64,
    pub credential_epoch: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RefreshRotation {
    Rotated(UserAuthSession),
    ReplayRevoked,
    Invalid,
}

#[derive(Debug, Error)]
pub enum UserSessionRepositoryError {
    #[error("session input is invalid")]
    InvalidInput,
    #[error("stored session or User is inconsistent")]
    Inconsistent,
    #[error("database operation failed: {0}")]
    Database(#[from] DieselError),
    #[error("database runtime failed: {0}")]
    Runtime(#[from] PersistenceError),
}

#[derive(QueryableByName)]
struct SessionRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    user_id: i64,
    #[diesel(sql_type = Text)]
    current_refresh_jti: String,
    #[diesel(sql_type = BigInt)]
    refresh_generation: i64,
    #[diesel(sql_type = BigInt)]
    session_version: i64,
    #[diesel(sql_type = Text)]
    signing_key_id: String,
    #[diesel(sql_type = Text)]
    credential_epoch: String,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
    #[diesel(sql_type = BigInt)]
    last_rotated_at: i64,
    #[diesel(sql_type = BigInt)]
    idle_expires_at: i64,
    #[diesel(sql_type = BigInt)]
    absolute_expires_at: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    revoked_at: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    revoked_reason: Option<String>,
}

impl From<SessionRow> for UserAuthSession {
    fn from(row: SessionRow) -> Self {
        Self {
            id: row.id,
            user_id: row.user_id,
            current_refresh_jti: row.current_refresh_jti,
            refresh_generation: row.refresh_generation,
            session_version: row.session_version,
            signing_key_id: row.signing_key_id,
            credential_epoch: row.credential_epoch,
            created_at: row.created_at,
            last_rotated_at: row.last_rotated_at,
            idle_expires_at: row.idle_expires_at,
            absolute_expires_at: row.absolute_expires_at,
            revoked_at: row.revoked_at,
            revoked_reason: row.revoked_reason,
        }
    }
}

#[derive(QueryableByName)]
struct ContextRow {
    #[diesel(sql_type = BigInt)]
    user_id: i64,
    #[diesel(sql_type = Text)]
    username: String,
    #[diesel(sql_type = Text)]
    nickname: String,
    #[diesel(sql_type = Text)]
    role: String,
    #[diesel(sql_type = BigInt)]
    session_id: i64,
    #[diesel(sql_type = BigInt)]
    session_version: i64,
    #[diesel(sql_type = Text)]
    credential_epoch: String,
}

#[derive(QueryableByName)]
struct UserStateRow {
    #[diesel(sql_type = Text)]
    role: String,
    #[diesel(sql_type = Bool)]
    is_enabled: bool,
    #[diesel(sql_type = Bool)]
    has_password: bool,
    #[diesel(sql_type = Text)]
    credential_epoch: String,
}

const SESSION_SELECT: &str = "SELECT id,user_id,current_refresh_jti,refresh_generation,session_version,signing_key_id,credential_epoch,created_at,last_rotated_at,idle_expires_at,absolute_expires_at,revoked_at,revoked_reason FROM user_auth_session";

fn valid_reason(reason: &str) -> bool {
    !reason.is_empty() && reason.len() <= 128 && !reason.chars().any(char::is_control)
}

impl UserSessionRepository {
    pub async fn create(
        database: &DatabaseRuntime,
        user_id: i64,
        expected_epoch: String,
        now: i64,
        session: NewUserSession,
    ) -> Result<Option<UserAuthSession>, UserSessionRepositoryError> {
        if user_id <= 0
            || now < 0
            || validate_manager_credential_epoch(&expected_epoch).is_err()
            || session.refresh_jti.is_empty()
            || session.refresh_jti.len() > 128
            || session.signing_key_id.is_empty()
            || session.signing_key_id.len() > 128
            || session.idle_expires_at <= now
            || session.absolute_expires_at < session.idle_expires_at
        {
            return Err(UserSessionRepositoryError::InvalidInput);
        }
        let id = database.id_generator().generate_id();
        let backend = database.backend();
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, write_transaction(UserSessionRepositoryError), async move |conn| {
                let query = if backend == DatabaseBackendKind::Postgres {
                    "SELECT role,is_enabled,password_verifier IS NOT NULL AS has_password,credential_epoch FROM users WHERE id=$1 FOR UPDATE"
                } else { "SELECT role,is_enabled,password_verifier IS NOT NULL AS has_password,credential_epoch FROM users WHERE id=$1" };
                let owner = diesel_async::RunQueryDsl::get_result::<UserStateRow>(
                    diesel::sql_query(query).bind::<BigInt,_>(user_id), &mut *conn,
                ).await.optional()?;
                let Some(owner) = owner else { return Ok(None); };
                if UserRole::from_str(&owner.role).is_err() { return Err(UserSessionRepositoryError::Inconsistent); }
                if !owner.is_enabled || !owner.has_password || owner.credential_epoch != expected_epoch { return Ok(None); }
                diesel_async::RunQueryDsl::execute(
                    diesel::sql_query("INSERT INTO user_auth_session(id,user_id,current_refresh_jti,refresh_generation,session_version,signing_key_id,credential_epoch,created_at,last_rotated_at,idle_expires_at,absolute_expires_at) VALUES($1,$2,$3,1,1,$4,$5,$6,$6,$7,$8)")
                        .bind::<BigInt,_>(id).bind::<BigInt,_>(user_id)
                        .bind::<Text,_>(&session.refresh_jti).bind::<Text,_>(&session.signing_key_id)
                        .bind::<Text,_>(&expected_epoch).bind::<BigInt,_>(now)
                        .bind::<BigInt,_>(session.idle_expires_at).bind::<BigInt,_>(session.absolute_expires_at), &mut *conn,
                ).await?;
                Ok(Some(UserAuthSession { id,user_id,current_refresh_jti:session.refresh_jti,
                    refresh_generation:1,session_version:1,signing_key_id:session.signing_key_id,
                    credential_epoch:expected_epoch,created_at:now,last_rotated_at:now,
                    idle_expires_at:session.idle_expires_at,absolute_expires_at:session.absolute_expires_at,
                    revoked_at:None,revoked_reason:None }))
            })
        })).await
    }

    pub async fn get_owned(
        database: &DatabaseRuntime,
        user_id: i64,
        session_id: i64,
    ) -> Result<Option<UserAuthSession>, UserSessionRepositoryError> {
        if user_id <= 0 || session_id <= 0 {
            return Err(UserSessionRepositoryError::InvalidInput);
        }
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let row = async_db_execute!(connection as conn, no_models, {
                        diesel_async::RunQueryDsl::get_result::<SessionRow>(
                            diesel::sql_query(format!(
                                "{SESSION_SELECT} WHERE user_id=$1 AND id=$2"
                            ))
                            .bind::<BigInt, _>(user_id)
                            .bind::<BigInt, _>(session_id),
                            &mut **conn,
                        )
                        .await
                        .optional()
                    })?;
                    Ok(row.map(UserAuthSession::from))
                })
            })
            .await
    }

    pub async fn validate_context(
        database: &DatabaseRuntime,
        user_id: i64,
        session_id: i64,
        expected_epoch: &str,
        signing_key_id: &str,
        now: i64,
    ) -> Result<Option<AuthRequestContext>, UserSessionRepositoryError> {
        if user_id <= 0
            || session_id <= 0
            || now < 0
            || validate_manager_credential_epoch(expected_epoch).is_err()
            || signing_key_id.is_empty()
        {
            return Err(UserSessionRepositoryError::InvalidInput);
        }
        let epoch = expected_epoch.to_owned();
        let signing_key_id = signing_key_id.to_owned();
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            let row = async_db_execute!(connection as conn, no_models, {
                diesel_async::RunQueryDsl::get_result::<ContextRow>(
                    diesel::sql_query("SELECT u.id AS user_id,u.username,u.nickname,u.role,s.id AS session_id,s.session_version,s.credential_epoch FROM users u JOIN user_auth_session s ON s.user_id=u.id WHERE u.id=$1 AND s.id=$2 AND u.is_enabled=TRUE AND u.password_verifier IS NOT NULL AND u.credential_epoch=$3 AND s.credential_epoch=$3 AND s.signing_key_id=$4 AND s.revoked_at IS NULL AND s.idle_expires_at>$5 AND s.absolute_expires_at>$5")
                        .bind::<BigInt,_>(user_id).bind::<BigInt,_>(session_id)
                        .bind::<Text,_>(&epoch).bind::<Text,_>(&signing_key_id)
                        .bind::<BigInt,_>(now), &mut **conn,
                ).await.optional()
            })?;
            row.map(|row| Ok(AuthRequestContext {
                user_id: row.user_id,
                username: Username::parse(row.username).map_err(|_| UserSessionRepositoryError::Inconsistent)?,
                nickname: row.nickname,
                role: UserRole::from_str(&row.role).map_err(|_| UserSessionRepositoryError::Inconsistent)?,
                session_id: row.session_id,
                session_version: row.session_version,
                credential_epoch: row.credential_epoch,
            })).transpose()
        })).await
    }

    pub async fn rotate_refresh(
        database: &DatabaseRuntime,
        user_id: i64,
        session_id: i64,
        expected_jti: &str,
        expected_generation: i64,
        expected_epoch: &str,
        signing_key_id: &str,
        new_jti: String,
        now: i64,
        new_idle_expires_at: i64,
    ) -> Result<RefreshRotation, UserSessionRepositoryError> {
        if user_id <= 0
            || session_id <= 0
            || expected_jti.is_empty()
            || expected_generation <= 0
            || validate_manager_credential_epoch(expected_epoch).is_err()
            || signing_key_id.is_empty()
            || new_jti.is_empty()
            || new_jti.len() > 128
            || now < 0
            || new_idle_expires_at <= now
        {
            return Err(UserSessionRepositoryError::InvalidInput);
        }
        let expected_jti = expected_jti.to_owned();
        let expected_epoch = expected_epoch.to_owned();
        let signing_key_id = signing_key_id.to_owned();
        let backend = database.backend();
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, write_transaction(UserSessionRepositoryError), async move |conn| {
                let query = if backend==DatabaseBackendKind::Postgres {
                    format!("{SESSION_SELECT} WHERE user_id=$1 AND id=$2 FOR UPDATE")
                } else { format!("{SESSION_SELECT} WHERE user_id=$1 AND id=$2") };
                let row=diesel_async::RunQueryDsl::get_result::<SessionRow>(
                    diesel::sql_query(query).bind::<BigInt,_>(user_id).bind::<BigInt,_>(session_id), &mut *conn,
                ).await.optional()?;
                let Some(row)=row else { return Ok(RefreshRotation::Invalid); };
                let mut session=UserAuthSession::from(row);
                let owner=diesel_async::RunQueryDsl::get_result::<UserStateRow>(
                    diesel::sql_query("SELECT role,is_enabled,password_verifier IS NOT NULL AS has_password,credential_epoch FROM users WHERE id=$1")
                        .bind::<BigInt,_>(user_id), &mut *conn,
                ).await.optional()?;
                let Some(owner)=owner else { return Err(UserSessionRepositoryError::Inconsistent); };
                if UserRole::from_str(&owner.role).is_err() { return Err(UserSessionRepositoryError::Inconsistent); }
                if !owner.is_enabled || !owner.has_password || owner.credential_epoch!=expected_epoch
                    || session.credential_epoch!=expected_epoch || session.signing_key_id!=signing_key_id
                    || session.revoked_at.is_some() || now<session.last_rotated_at
                    || session.idle_expires_at<=now
                    || session.absolute_expires_at<=now || new_idle_expires_at>session.absolute_expires_at {
                    return Ok(RefreshRotation::Invalid);
                }
                if session.current_refresh_jti!=expected_jti || session.refresh_generation!=expected_generation {
                    diesel_async::RunQueryDsl::execute(
                        diesel::sql_query("UPDATE user_auth_session SET revoked_at=$1,revoked_reason='refresh-replay' WHERE user_id=$2 AND id=$3 AND revoked_at IS NULL")
                            .bind::<BigInt,_>(now).bind::<BigInt,_>(user_id).bind::<BigInt,_>(session_id), &mut *conn,
                    ).await?;
                    return Ok(RefreshRotation::ReplayRevoked);
                }
                let next=session.refresh_generation.checked_add(1).ok_or(UserSessionRepositoryError::InvalidInput)?;
                let changed=diesel_async::RunQueryDsl::execute(
                    diesel::sql_query("UPDATE user_auth_session SET current_refresh_jti=$1,refresh_generation=$2,last_rotated_at=$3,idle_expires_at=$4 WHERE user_id=$5 AND id=$6 AND current_refresh_jti=$7 AND refresh_generation=$8 AND credential_epoch=$9 AND revoked_at IS NULL")
                        .bind::<Text,_>(&new_jti).bind::<BigInt,_>(next)
                        .bind::<BigInt,_>(now).bind::<BigInt,_>(new_idle_expires_at)
                        .bind::<BigInt,_>(user_id).bind::<BigInt,_>(session_id)
                        .bind::<Text,_>(&expected_jti).bind::<BigInt,_>(expected_generation)
                        .bind::<Text,_>(&expected_epoch), &mut *conn,
                ).await?;
                if changed!=1 { return Ok(RefreshRotation::Invalid); }
                session.current_refresh_jti=new_jti;
                session.refresh_generation=next;
                session.last_rotated_at=now;
                session.idle_expires_at=new_idle_expires_at;
                Ok(RefreshRotation::Rotated(session))
            })
        })).await
    }

    pub async fn revoke_one(
        database: &DatabaseRuntime,
        user_id: i64,
        session_id: i64,
        expected_epoch: &str,
        now: i64,
        reason: &str,
    ) -> Result<bool, UserSessionRepositoryError> {
        if user_id <= 0
            || session_id <= 0
            || now < 0
            || validate_manager_credential_epoch(expected_epoch).is_err()
            || !valid_reason(reason)
        {
            return Err(UserSessionRepositoryError::InvalidInput);
        }
        let expected_epoch = expected_epoch.to_owned();
        let reason = reason.to_owned();
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            let changed=async_db_execute!(connection as conn, no_models, {
                diesel_async::RunQueryDsl::execute(
                    diesel::sql_query("UPDATE user_auth_session SET revoked_at=CASE WHEN created_at>$1 THEN created_at ELSE $1 END,revoked_reason=$2 WHERE user_id=$3 AND id=$4 AND credential_epoch=$5 AND revoked_at IS NULL AND idle_expires_at>$1 AND absolute_expires_at>$1")
                        .bind::<BigInt,_>(now).bind::<Text,_>(&reason)
                        .bind::<BigInt,_>(user_id).bind::<BigInt,_>(session_id)
                        .bind::<Text,_>(&expected_epoch), &mut **conn,
                ).await
            })?;
            Ok(changed==1)
        })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn revoke_all(
        database: &DatabaseRuntime,
        user_id: i64,
        now: i64,
        reason: &str,
    ) -> Result<usize, UserSessionRepositoryError> {
        if user_id <= 0 || now < 0 || !valid_reason(reason) {
            return Err(UserSessionRepositoryError::InvalidInput);
        }
        let reason = reason.to_owned();
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                diesel_async::RunQueryDsl::execute(
                    diesel::sql_query("UPDATE user_auth_session SET revoked_at=CASE WHEN created_at>$1 THEN created_at ELSE $1 END,revoked_reason=$2 WHERE user_id=$3 AND revoked_at IS NULL AND idle_expires_at>$1 AND absolute_expires_at>$1")
                        .bind::<BigInt,_>(now).bind::<Text,_>(&reason).bind::<BigInt,_>(user_id), &mut **conn,
                ).await
            }).map_err(UserSessionRepositoryError::from)
        })).await
    }

    pub async fn revoke_self_sessions(
        database: &DatabaseRuntime,
        user_id: i64,
        current_session_id: i64,
        expected_epoch: String,
        now: i64,
        source: crate::operation_audit::SelfSecurityAudit,
    ) -> Result<usize, UserSessionRepositoryError> {
        if user_id <= 0
            || current_session_id <= 0
            || now < 0
            || validate_manager_credential_epoch(&expected_epoch).is_err()
        {
            return Err(UserSessionRepositoryError::InvalidInput);
        }
        let backend = database.backend();
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, write_transaction(UserSessionRepositoryError), async move |conn| {
                let sql = if backend == DatabaseBackendKind::Postgres { "SELECT role,is_enabled,credential_epoch FROM users WHERE id=$1 FOR UPDATE" } else { "SELECT role,is_enabled,credential_epoch FROM users WHERE id=$1" };
                let owner = diesel_async::RunQueryDsl::get_result::<LogoutOwnerRow>(diesel::sql_query(sql).bind::<BigInt,_>(user_id), &mut *conn).await.optional()?.ok_or(UserSessionRepositoryError::InvalidInput)?;
                if !owner.is_enabled || owner.credential_epoch != expected_epoch { return Err(UserSessionRepositoryError::InvalidInput); }
                let active = diesel_async::RunQueryDsl::get_result::<LogoutCountRow>(diesel::sql_query("SELECT COUNT(*) AS value FROM user_auth_session WHERE id=$1 AND user_id=$2 AND credential_epoch=$3 AND revoked_at IS NULL AND idle_expires_at>$4 AND absolute_expires_at>$4")
                    .bind::<BigInt,_>(current_session_id).bind::<BigInt,_>(user_id).bind::<Text,_>(&expected_epoch).bind::<BigInt,_>(now), &mut *conn).await?.value;
                if active != 1 { return Err(UserSessionRepositoryError::InvalidInput); }
                let changed = diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE user_auth_session SET revoked_at=CASE WHEN created_at>$1 THEN created_at ELSE $1 END,revoked_reason='logout-all' WHERE user_id=$2 AND revoked_at IS NULL AND idle_expires_at>$1 AND absolute_expires_at>$1")
                    .bind::<BigInt,_>(now).bind::<BigInt,_>(user_id), &mut *conn).await?;
                source.require(cyder_domain::operation_audit::OperationKind::SelfLogoutAll, user_id, UserRole::from_str(&owner.role).map_err(|_| UserSessionRepositoryError::Inconsistent)?, None, &cyder_domain::operation_audit::AuditSummary::Security { password_changed: false, totp_changed: false, sessions_invalidated: true, credential_revision: None })?;
                crate::operation_audit::self_security::append_self_security_audit!(conn, source);
                Ok(changed)
            })
        })).await
    }

    /// Called by the existing session cleanup task; it adds no new supervisor.
    pub async fn cleanup_expired(
        database: &DatabaseRuntime,
        now: i64,
    ) -> Result<usize, UserSessionRepositoryError> {
        if now < 0 {
            return Err(UserSessionRepositoryError::InvalidInput);
        }
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                diesel_async::RunQueryDsl::execute(
                    diesel::sql_query("DELETE FROM user_auth_session WHERE idle_expires_at<=$1 OR absolute_expires_at<=$1")
                        .bind::<BigInt,_>(now), &mut **conn,
                ).await
            }).map_err(UserSessionRepositoryError::from)
        })).await
    }
}
