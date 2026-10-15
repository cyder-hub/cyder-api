use crate::operation_audit::{SelfSecurityAudit, self_security::append_self_security_audit};
use cyder_domain::auth::{
    validate_manager_credential_epoch, validate_manager_recovery_code_record,
    validate_manager_totp_envelope,
};
use cyder_domain::{
    operation_audit::{AuditSummary, OperationKind},
    user::UserRole,
};
use diesel::{
    QueryableByName,
    result::Error as DieselError,
    sql_types::{BigInt, Binary, Bool, Integer, Text},
};
use std::str::FromStr;
use thiserror::Error;

use crate::{
    error::PersistenceError,
    runtime::{
        DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute,
    },
};

use super::credential::NewUserSession;

pub struct UserTotpRepository;

#[derive(Clone, PartialEq, Eq)]
pub struct UserTotpRecord {
    pub user_id: i64,
    pub secret_ciphertext: Vec<u8>,
    pub secret_nonce: Vec<u8>,
    pub secret_format_version: i32,
    pub secret_key_fingerprint: String,
    pub last_accepted_step: i64,
    pub enabled_at: i64,
    pub binding_version: String,
}

impl std::fmt::Debug for UserTotpRecord {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("UserTotpRecord")
            .field("user_id", &self.user_id)
            .field("last_accepted_step", &self.last_accepted_step)
            .field("binding_version", &self.binding_version)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct UserTotpRecoveryCode {
    pub code_id: String,
    pub code_verifier: String,
}

pub struct NewRecoveryCode {
    pub code_id: String,
    pub code_verifier: String,
}

pub struct CompleteTotpSetupInput {
    pub user_id: i64,
    pub expected_epoch: String,
    pub expected_step: Option<i64>,
    pub current_session_id: Option<i64>,
    pub new_epoch: String,
    pub secret_ciphertext: Vec<u8>,
    pub secret_nonce: Vec<u8>,
    pub secret_format_version: i32,
    pub secret_key_fingerprint: String,
    pub accepted_step: i64,
    pub recovery_codes: Vec<NewRecoveryCode>,
    pub now_ms: i64,
    pub session: NewUserSession,
}

pub struct DisableTotpInput {
    pub user_id: i64,
    pub expected_epoch: String,
    pub expected_step: i64,
    pub current_session_id: i64,
    pub new_epoch: String,
    pub now_ms: i64,
    pub session: NewUserSession,
}

impl std::fmt::Debug for UserTotpRecoveryCode {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("UserTotpRecoveryCode")
            .field("code_id", &self.code_id)
            .field("code_verifier", &"<redacted>")
            .finish()
    }
}

#[derive(Debug, Error)]
pub enum UserTotpRepositoryError {
    #[error("invalid TOTP User or epoch")]
    InvalidInput,
    #[error("stored TOTP envelope is inconsistent")]
    Inconsistent,
    #[error("User TOTP state changed concurrently")]
    Conflict,
    #[error("database operation failed: {0}")]
    Database(#[from] DieselError),
    #[error("database runtime failed: {0}")]
    Runtime(#[from] PersistenceError),
}

#[derive(QueryableByName)]
struct TotpRow {
    #[diesel(sql_type=BigInt)]
    user_id: i64,
    #[diesel(sql_type=Binary)]
    secret_ciphertext: Vec<u8>,
    #[diesel(sql_type=Binary)]
    secret_nonce: Vec<u8>,
    #[diesel(sql_type=Integer)]
    secret_format_version: i32,
    #[diesel(sql_type=Text)]
    secret_key_fingerprint: String,
    #[diesel(sql_type=BigInt)]
    last_accepted_step: i64,
    #[diesel(sql_type=BigInt)]
    enabled_at: i64,
    #[diesel(sql_type=Text)]
    binding_version: String,
}

#[derive(QueryableByName)]
struct RecoveryRow {
    #[diesel(sql_type=Text)]
    code_id: String,
    #[diesel(sql_type=Text)]
    code_verifier: String,
}

#[derive(QueryableByName)]
struct UserStateRow {
    #[diesel(sql_type=Text)]
    role: String,
    #[diesel(sql_type=Bool)]
    is_enabled: bool,
    #[diesel(sql_type=Text)]
    credential_epoch: String,
    #[diesel(sql_type=BigInt)]
    credential_revision: i64,
    #[diesel(sql_type=BigInt)]
    updated_at: i64,
}

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type=BigInt)]
    value: i64,
}

impl TotpRow {
    fn decode(self) -> Result<UserTotpRecord, UserTotpRepositoryError> {
        validate_manager_totp_envelope(
            &self.secret_ciphertext,
            &self.secret_nonce,
            self.secret_format_version,
            &self.secret_key_fingerprint,
            self.last_accepted_step,
            self.enabled_at,
        )
        .map_err(|_| UserTotpRepositoryError::Inconsistent)?;
        if !matches!(
            self.binding_version.as_str(),
            "LEGACY_MANAGER_V1" | "USER_V1"
        ) {
            return Err(UserTotpRepositoryError::Inconsistent);
        }
        Ok(UserTotpRecord {
            user_id: self.user_id,
            secret_ciphertext: self.secret_ciphertext,
            secret_nonce: self.secret_nonce,
            secret_format_version: self.secret_format_version,
            secret_key_fingerprint: self.secret_key_fingerprint,
            last_accepted_step: self.last_accepted_step,
            enabled_at: self.enabled_at,
            binding_version: self.binding_version,
        })
    }
}

impl UserTotpRepository {
    #[cfg(any(test, feature = "test-support"))]
    pub async fn disable(
        database: &DatabaseRuntime,
        input: DisableTotpInput,
    ) -> Result<i64, UserTotpRepositoryError> {
        Self::disable_with_source(database, input, SelfSecurityAudit::HistoricalFixture).await
    }

    pub async fn disable_with_audit_source(
        database: &DatabaseRuntime,
        input: DisableTotpInput,
        source: SelfSecurityAudit,
    ) -> Result<i64, UserTotpRepositoryError> {
        Self::disable_with_source(database, input, source).await
    }

    async fn disable_with_source(
        database: &DatabaseRuntime,
        input: DisableTotpInput,
        source: SelfSecurityAudit,
    ) -> Result<i64, UserTotpRepositoryError> {
        if input.user_id <= 0
            || input.current_session_id <= 0
            || input.expected_step < 0
            || input.now_ms < 0
            || validate_manager_credential_epoch(&input.expected_epoch).is_err()
            || validate_manager_credential_epoch(&input.new_epoch).is_err()
            || input.expected_epoch == input.new_epoch
            || input.session.refresh_jti.is_empty()
            || input.session.signing_key_id.is_empty()
            || input.session.idle_expires_at <= input.now_ms
            || input.session.absolute_expires_at < input.session.idle_expires_at
        {
            return Err(UserTotpRepositoryError::InvalidInput);
        }
        let session_id = database.id_generator().generate_id();
        let backend = database.backend();
        database.run_domain_error(DatabaseWorkload::Foreground,move |connection|Box::pin(async move {
            async_db_execute!(connection as conn,no_models,write_transaction(UserTotpRepositoryError),async move |conn| {
                let lock_query=if backend==DatabaseBackendKind::Postgres {"SELECT role,is_enabled,credential_epoch,credential_revision,updated_at FROM users WHERE id=$1 FOR UPDATE"} else {"SELECT role,is_enabled,credential_epoch,credential_revision,updated_at FROM users WHERE id=$1"};
                let owner=diesel_async::RunQueryDsl::get_result::<UserStateRow>(diesel::sql_query(lock_query).bind::<BigInt,_>(input.user_id),&mut *conn).await.optional()?.ok_or(UserTotpRepositoryError::Conflict)?;
                if !matches!(owner.role.as_str(),"admin"|"manager"|"user") || !owner.is_enabled || owner.credential_epoch!=input.expected_epoch || input.now_ms<owner.updated_at {return Err(UserTotpRepositoryError::Conflict);}
                let active=diesel_async::RunQueryDsl::get_result::<CountRow>(diesel::sql_query("SELECT COUNT(*) AS value FROM user_auth_session WHERE id=$1 AND user_id=$2 AND credential_epoch=$3 AND revoked_at IS NULL AND idle_expires_at>$4 AND absolute_expires_at>$4")
                    .bind::<BigInt,_>(input.current_session_id).bind::<BigInt,_>(input.user_id).bind::<Text,_>(&input.expected_epoch).bind::<BigInt,_>(input.now_ms),&mut *conn).await?.value;
                if active!=1 {return Err(UserTotpRepositoryError::Conflict);}
                diesel_async::RunQueryDsl::execute(diesel::sql_query("DELETE FROM user_totp_recovery_code WHERE user_id=$1").bind::<BigInt,_>(input.user_id),&mut *conn).await?;
                let removed=diesel_async::RunQueryDsl::execute(diesel::sql_query("DELETE FROM user_totp WHERE user_id=$1 AND binding_version='USER_V1' AND last_accepted_step=$2")
                    .bind::<BigInt,_>(input.user_id).bind::<BigInt,_>(input.expected_step),&mut *conn).await?;
                if removed!=1 {return Err(UserTotpRepositoryError::Conflict);}
                let next_revision=owner.credential_revision.checked_add(1).ok_or(UserTotpRepositoryError::Inconsistent)?;
                let updated=diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE users SET credential_epoch=$1,credential_revision=$2,updated_at=$3 WHERE id=$4 AND role IN ('admin','manager','user') AND credential_epoch=$5 AND credential_revision=$6")
                    .bind::<Text,_>(&input.new_epoch).bind::<BigInt,_>(next_revision).bind::<BigInt,_>(input.now_ms).bind::<BigInt,_>(input.user_id).bind::<Text,_>(&input.expected_epoch).bind::<BigInt,_>(owner.credential_revision),&mut *conn).await?;
                if updated!=1 {return Err(UserTotpRepositoryError::Conflict);}
                diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE user_auth_session SET revoked_at=CASE WHEN created_at>$1 THEN created_at ELSE $1 END,revoked_reason='totp-disabled' WHERE user_id=$2 AND revoked_at IS NULL")
                    .bind::<BigInt,_>(input.now_ms).bind::<BigInt,_>(input.user_id),&mut *conn).await?;
                diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO user_auth_session(id,user_id,current_refresh_jti,refresh_generation,signing_key_id,credential_epoch,created_at,last_rotated_at,idle_expires_at,absolute_expires_at) VALUES($1,$2,$3,1,$4,$5,$6,$6,$7,$8)")
                    .bind::<BigInt,_>(session_id).bind::<BigInt,_>(input.user_id).bind::<Text,_>(&input.session.refresh_jti)
                    .bind::<Text,_>(&input.session.signing_key_id).bind::<Text,_>(&input.new_epoch).bind::<BigInt,_>(input.now_ms)
                    .bind::<BigInt,_>(input.session.idle_expires_at).bind::<BigInt,_>(input.session.absolute_expires_at),&mut *conn).await?;
                let kind = OperationKind::SelfTotpDisable;
                let role = UserRole::from_str(&owner.role).map_err(|_| UserTotpRepositoryError::Inconsistent)?;
                source.require(kind, input.user_id, role, Some(next_revision), &AuditSummary::Security { password_changed: false, totp_changed: true, sessions_invalidated: true, credential_revision: Some(next_revision) })?;
                append_self_security_audit!(conn, source);
                Ok(session_id)
            })
        })).await
    }
    #[cfg(any(test, feature = "test-support"))]
    pub async fn complete_setup(
        database: &DatabaseRuntime,
        input: CompleteTotpSetupInput,
    ) -> Result<i64, UserTotpRepositoryError> {
        Self::complete_setup_with_source(database, input, SelfSecurityAudit::HistoricalFixture)
            .await
    }

    pub async fn complete_setup_with_audit_source(
        database: &DatabaseRuntime,
        input: CompleteTotpSetupInput,
        source: SelfSecurityAudit,
    ) -> Result<i64, UserTotpRepositoryError> {
        Self::complete_setup_with_source(database, input, source).await
    }

    async fn complete_setup_with_source(
        database: &DatabaseRuntime,
        input: CompleteTotpSetupInput,
        source: SelfSecurityAudit,
    ) -> Result<i64, UserTotpRepositoryError> {
        if input.user_id <= 0
            || input.now_ms < 0
            || input.accepted_step < 0
            || validate_manager_credential_epoch(&input.expected_epoch).is_err()
            || validate_manager_credential_epoch(&input.new_epoch).is_err()
            || input.expected_epoch == input.new_epoch
            || validate_manager_totp_envelope(
                &input.secret_ciphertext,
                &input.secret_nonce,
                input.secret_format_version,
                &input.secret_key_fingerprint,
                input.accepted_step,
                input.now_ms,
            )
            .is_err()
            || input.recovery_codes.len() != 10
            || input.recovery_codes.iter().any(|code| {
                validate_manager_recovery_code_record(
                    &code.code_id,
                    &code.code_verifier,
                    input.now_ms,
                )
                .is_err()
            })
            || input.session.refresh_jti.is_empty()
            || input.session.signing_key_id.is_empty()
            || input.session.idle_expires_at <= input.now_ms
            || input.session.absolute_expires_at < input.session.idle_expires_at
        {
            return Err(UserTotpRepositoryError::InvalidInput);
        }
        let mut ids = std::collections::HashSet::new();
        if input
            .recovery_codes
            .iter()
            .any(|code| !ids.insert(code.code_id.as_str()))
        {
            return Err(UserTotpRepositoryError::InvalidInput);
        }
        let session_id = database.id_generator().generate_id();
        let backend = database.backend();
        database.run_domain_error(DatabaseWorkload::Foreground,move |connection|Box::pin(async move {
            async_db_execute!(connection as conn,no_models,write_transaction(UserTotpRepositoryError),async move |conn| {
                let lock_query=if backend==DatabaseBackendKind::Postgres {
                    "SELECT role,is_enabled,credential_epoch,credential_revision,updated_at FROM users WHERE id=$1 FOR UPDATE"
                } else {"SELECT role,is_enabled,credential_epoch,credential_revision,updated_at FROM users WHERE id=$1"};
                let owner=diesel_async::RunQueryDsl::get_result::<UserStateRow>(diesel::sql_query(lock_query).bind::<BigInt,_>(input.user_id),&mut *conn).await.optional()?.ok_or(UserTotpRepositoryError::Conflict)?;
                if !matches!(owner.role.as_str(),"admin"|"manager"|"user") || !owner.is_enabled || owner.credential_epoch!=input.expected_epoch || input.now_ms<owner.updated_at {return Err(UserTotpRepositoryError::Conflict);}
                if let Some(current_session_id)=input.current_session_id {
                    let count=diesel_async::RunQueryDsl::get_result::<CountRow>(diesel::sql_query("SELECT COUNT(*) AS value FROM user_auth_session WHERE id=$1 AND user_id=$2 AND credential_epoch=$3 AND revoked_at IS NULL AND idle_expires_at>$4 AND absolute_expires_at>$4")
                        .bind::<BigInt,_>(current_session_id).bind::<BigInt,_>(input.user_id).bind::<Text,_>(&input.expected_epoch).bind::<BigInt,_>(input.now_ms),&mut *conn).await?.value;
                    if count!=1 {return Err(UserTotpRepositoryError::Conflict);}
                }
                if let Some(expected_step)=input.expected_step {
                    let changed=diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE user_totp SET secret_ciphertext=$1,secret_nonce=$2,secret_format_version=$3,secret_key_fingerprint=$4,last_accepted_step=$5,enabled_at=$6,binding_version='USER_V1' WHERE user_id=$7 AND last_accepted_step=$8 AND (binding_version='USER_V1' OR (binding_version='LEGACY_MANAGER_V1' AND $9))")
                        .bind::<Binary,_>(&input.secret_ciphertext).bind::<Binary,_>(&input.secret_nonce).bind::<Integer,_>(input.secret_format_version).bind::<Text,_>(&input.secret_key_fingerprint)
                        .bind::<BigInt,_>(input.accepted_step).bind::<BigInt,_>(input.now_ms).bind::<BigInt,_>(input.user_id).bind::<BigInt,_>(expected_step).bind::<Bool,_>(input.current_session_id.is_none()),&mut *conn).await?;
                    if changed!=1 {return Err(UserTotpRepositoryError::Conflict);}
                } else {
                    let count=diesel_async::RunQueryDsl::get_result::<CountRow>(diesel::sql_query("SELECT COUNT(*) AS value FROM user_totp WHERE user_id=$1").bind::<BigInt,_>(input.user_id),&mut *conn).await?.value;
                    if count!=0 {return Err(UserTotpRepositoryError::Conflict);}
                    diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO user_totp(user_id,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,last_accepted_step,enabled_at,binding_version) VALUES($1,$2,$3,$4,$5,$6,$7,'USER_V1')")
                        .bind::<BigInt,_>(input.user_id).bind::<Binary,_>(&input.secret_ciphertext).bind::<Binary,_>(&input.secret_nonce)
                        .bind::<Integer,_>(input.secret_format_version).bind::<Text,_>(&input.secret_key_fingerprint)
                        .bind::<BigInt,_>(input.accepted_step).bind::<BigInt,_>(input.now_ms),&mut *conn).await?;
                }
                diesel_async::RunQueryDsl::execute(diesel::sql_query("DELETE FROM user_totp_recovery_code WHERE user_id=$1").bind::<BigInt,_>(input.user_id),&mut *conn).await?;
                for code in &input.recovery_codes {
                    diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO user_totp_recovery_code(user_id,code_id,code_verifier) VALUES($1,$2,$3)")
                        .bind::<BigInt,_>(input.user_id).bind::<Text,_>(&code.code_id).bind::<Text,_>(&code.code_verifier),&mut *conn).await?;
                }
                let next_revision=owner.credential_revision.checked_add(1).ok_or(UserTotpRepositoryError::Inconsistent)?;
                let changed=diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE users SET credential_epoch=$1,credential_revision=$2,updated_at=$3 WHERE id=$4 AND role IN ('admin','manager','user') AND credential_epoch=$5 AND credential_revision=$6")
                    .bind::<Text,_>(&input.new_epoch).bind::<BigInt,_>(next_revision).bind::<BigInt,_>(input.now_ms).bind::<BigInt,_>(input.user_id).bind::<Text,_>(&input.expected_epoch).bind::<BigInt,_>(owner.credential_revision),&mut *conn).await?;
                if changed!=1 {return Err(UserTotpRepositoryError::Conflict);}
                diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE user_auth_session SET revoked_at=CASE WHEN created_at>$1 THEN created_at ELSE $1 END,revoked_reason='totp-changed' WHERE user_id=$2 AND revoked_at IS NULL")
                    .bind::<BigInt,_>(input.now_ms).bind::<BigInt,_>(input.user_id),&mut *conn).await?;
                diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO user_auth_session(id,user_id,current_refresh_jti,refresh_generation,signing_key_id,credential_epoch,created_at,last_rotated_at,idle_expires_at,absolute_expires_at) VALUES($1,$2,$3,1,$4,$5,$6,$6,$7,$8)")
                    .bind::<BigInt,_>(session_id).bind::<BigInt,_>(input.user_id).bind::<Text,_>(&input.session.refresh_jti)
                    .bind::<Text,_>(&input.session.signing_key_id).bind::<Text,_>(&input.new_epoch).bind::<BigInt,_>(input.now_ms)
                    .bind::<BigInt,_>(input.session.idle_expires_at).bind::<BigInt,_>(input.session.absolute_expires_at),&mut *conn).await?;
                let kind = if input.current_session_id.is_none() { OperationKind::SelfTotpRecovery } else if input.expected_step.is_some() { OperationKind::SelfTotpReplace } else { OperationKind::SelfTotpEnroll };
                let role = UserRole::from_str(&owner.role).map_err(|_| UserTotpRepositoryError::Inconsistent)?;
                source.require(kind, input.user_id, role, Some(next_revision), &AuditSummary::Security { password_changed: false, totp_changed: true, sessions_invalidated: true, credential_revision: Some(next_revision) })?;
                append_self_security_audit!(conn, source);
                Ok(session_id)
            })
        })).await
    }
    pub async fn load_enabled(
        database: &DatabaseRuntime,
        user_id: i64,
    ) -> Result<Option<UserTotpRecord>, UserTotpRepositoryError> {
        if user_id <= 0 {
            return Err(UserTotpRepositoryError::InvalidInput);
        }
        database.run_domain_error(DatabaseWorkload::Foreground,move |connection|Box::pin(async move {
            let row=async_db_execute!(connection as conn,no_models,{
                diesel_async::RunQueryDsl::get_result::<TotpRow>(
                    diesel::sql_query("SELECT t.user_id,t.secret_ciphertext,t.secret_nonce,t.secret_format_version,t.secret_key_fingerprint,t.last_accepted_step,t.enabled_at,t.binding_version FROM user_totp t JOIN users u ON u.id=t.user_id WHERE t.user_id=$1 AND u.role IN ('admin','manager','user') AND u.is_enabled=TRUE")
                        .bind::<BigInt,_>(user_id),&mut **conn,
                ).await.optional()
            })?;
            row.map(TotpRow::decode).transpose()
        })).await
    }

    pub async fn accept_step(
        database: &DatabaseRuntime,
        user_id: i64,
        expected_epoch: &str,
        expected_step: i64,
        new_step: i64,
    ) -> Result<bool, UserTotpRepositoryError> {
        if user_id <= 0
            || expected_step < 0
            || new_step <= expected_step
            || validate_manager_credential_epoch(expected_epoch).is_err()
        {
            return Err(UserTotpRepositoryError::InvalidInput);
        }
        let epoch = expected_epoch.to_owned();
        database.run_domain_error(DatabaseWorkload::Foreground,move |connection|Box::pin(async move {
            let changed=async_db_execute!(connection as conn,no_models,{
                diesel_async::RunQueryDsl::execute(
                    diesel::sql_query("UPDATE user_totp SET last_accepted_step=$1 WHERE user_id=$2 AND last_accepted_step=$3 AND binding_version='USER_V1' AND EXISTS(SELECT 1 FROM users WHERE id=$2 AND role IN ('admin','manager','user') AND is_enabled=TRUE AND credential_epoch=$4)")
                        .bind::<BigInt,_>(new_step).bind::<BigInt,_>(user_id).bind::<BigInt,_>(expected_step).bind::<Text,_>(&epoch),&mut **conn,
                ).await
            })?;
            Ok(changed==1)
        })).await
    }

    pub async fn recovery_codes(
        database: &DatabaseRuntime,
        user_id: i64,
    ) -> Result<Vec<UserTotpRecoveryCode>, UserTotpRepositoryError> {
        if user_id <= 0 {
            return Err(UserTotpRepositoryError::InvalidInput);
        }
        database.run_domain_error(DatabaseWorkload::Foreground,move |connection|Box::pin(async move {
            let rows=async_db_execute!(connection as conn,no_models,{
                diesel_async::RunQueryDsl::load::<RecoveryRow>(
                    diesel::sql_query("SELECT r.code_id,r.code_verifier FROM user_totp_recovery_code r JOIN users u ON u.id=r.user_id WHERE r.user_id=$1 AND u.role IN ('admin','manager','user') AND u.is_enabled=TRUE ORDER BY r.code_id")
                        .bind::<BigInt,_>(user_id),&mut **conn,
                ).await
            })?;
            Ok(rows.into_iter().map(|row|UserTotpRecoveryCode{code_id:row.code_id,code_verifier:row.code_verifier}).collect())
        })).await
    }
}
