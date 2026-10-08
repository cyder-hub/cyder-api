use crate::operation_audit::{SelfSecurityAudit, self_security::append_self_security_audit};
use cyder_domain::auth::{
    validate_manager_credential_epoch, validate_manager_recovery_code_record,
};
use cyder_domain::{
    operation_audit::{AuditSummary, OperationKind},
    user::UserRole,
};
use diesel::{
    QueryableByName,
    result::Error as DieselError,
    sql_types::{BigInt, Bool, Text},
};
use std::str::FromStr;
use thiserror::Error;

use crate::{
    error::PersistenceError,
    runtime::{
        DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute,
    },
};

pub struct UserRecoveryRepository;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryFailurePoint {
    None,
    AfterCodeDelete,
    AfterSessionRevoke,
}

#[derive(Debug, Error)]
pub enum UserRecoveryRepositoryError {
    #[error("recovery input is invalid")]
    InvalidInput,
    #[error("recovery is unavailable for this User or credential epoch")]
    StateConflict,
    #[error("recovery code is missing or already consumed")]
    CodeConflict,
    #[error("injected recovery failure")]
    InjectedFailure,
    #[error("database operation failed: {0}")]
    Database(#[from] DieselError),
    #[error("database runtime failed: {0}")]
    Runtime(#[from] PersistenceError),
}

#[derive(QueryableByName)]
struct RecoveryOwnerRow {
    #[diesel(sql_type = Text)]
    role: String,
    #[diesel(sql_type = Bool)]
    is_enabled: bool,
    #[diesel(sql_type = Text)]
    credential_epoch: String,
    #[diesel(sql_type = BigInt)]
    credential_revision: i64,
}

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type = BigInt)]
    value: i64,
}

impl UserRecoveryRepository {
    #[cfg(any(test, feature = "test-support"))]
    pub async fn consume_and_revoke(
        database: &DatabaseRuntime,
        user_id: i64,
        expected_epoch: &str,
        code_id: &str,
        expected_verifier: &str,
        now_sec: i64,
    ) -> Result<usize, UserRecoveryRepositoryError> {
        Self::consume_inner(
            database,
            user_id,
            expected_epoch,
            code_id,
            expected_verifier,
            now_sec,
            RecoveryFailurePoint::None,
            SelfSecurityAudit::HistoricalFixture,
        )
        .await
    }

    #[cfg(feature = "test-support")]
    pub async fn consume_with_failure(
        database: &DatabaseRuntime,
        user_id: i64,
        expected_epoch: &str,
        code_id: &str,
        expected_verifier: &str,
        now_sec: i64,
        failure: RecoveryFailurePoint,
    ) -> Result<usize, UserRecoveryRepositoryError> {
        Self::consume_inner(
            database,
            user_id,
            expected_epoch,
            code_id,
            expected_verifier,
            now_sec,
            failure,
            SelfSecurityAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn consume_and_revoke_with_audit_source(
        database: &DatabaseRuntime,
        user_id: i64,
        expected_epoch: &str,
        code_id: &str,
        expected_verifier: &str,
        now_sec: i64,
        source: SelfSecurityAudit,
    ) -> Result<usize, UserRecoveryRepositoryError> {
        Self::consume_inner(
            database,
            user_id,
            expected_epoch,
            code_id,
            expected_verifier,
            now_sec,
            RecoveryFailurePoint::None,
            source,
        )
        .await
    }

    async fn consume_inner(
        database: &DatabaseRuntime,
        user_id: i64,
        expected_epoch: &str,
        code_id: &str,
        expected_verifier: &str,
        now_sec: i64,
        failure: RecoveryFailurePoint,
        source: SelfSecurityAudit,
    ) -> Result<usize, UserRecoveryRepositoryError> {
        if user_id <= 0
            || now_sec < 0
            || validate_manager_credential_epoch(expected_epoch).is_err()
            || validate_manager_recovery_code_record(code_id, expected_verifier, now_sec).is_err()
        {
            return Err(UserRecoveryRepositoryError::InvalidInput);
        }
        let expected_epoch = expected_epoch.to_owned();
        let code_id = code_id.to_owned();
        let expected_verifier = expected_verifier.to_owned();
        let backend = database.backend();
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, write_transaction(UserRecoveryRepositoryError), async move |conn| {
                let query=if backend==DatabaseBackendKind::Postgres {
                    "SELECT role,is_enabled,credential_epoch,credential_revision FROM users WHERE id=$1 FOR UPDATE"
                } else { "SELECT role,is_enabled,credential_epoch,credential_revision FROM users WHERE id=$1" };
                let owner=diesel_async::RunQueryDsl::get_result::<RecoveryOwnerRow>(
                    diesel::sql_query(query).bind::<BigInt,_>(user_id), &mut *conn,
                ).await.optional()?;
                let Some(owner)=owner else { return Err(UserRecoveryRepositoryError::StateConflict); };
                if !matches!(owner.role.as_str(),"admin"|"manager"|"user") || !owner.is_enabled || owner.credential_epoch!=expected_epoch {
                    return Err(UserRecoveryRepositoryError::StateConflict);
                }
                let totp=diesel_async::RunQueryDsl::get_result::<CountRow>(
                    diesel::sql_query("SELECT COUNT(*) AS value FROM user_totp WHERE user_id=$1")
                        .bind::<BigInt,_>(user_id), &mut *conn,
                ).await?.value;
                if totp!=1 { return Err(UserRecoveryRepositoryError::StateConflict); }
                let consumed=diesel_async::RunQueryDsl::execute(
                    diesel::sql_query("DELETE FROM user_totp_recovery_code WHERE user_id=$1 AND code_id=$2 AND code_verifier=$3")
                        .bind::<BigInt,_>(user_id).bind::<Text,_>(&code_id).bind::<Text,_>(&expected_verifier), &mut *conn,
                ).await?;
                if consumed!=1 { return Err(UserRecoveryRepositoryError::CodeConflict); }
                if failure==RecoveryFailurePoint::AfterCodeDelete { return Err(UserRecoveryRepositoryError::InjectedFailure); }
                let revoked=diesel_async::RunQueryDsl::execute(
                    diesel::sql_query("UPDATE user_auth_session SET revoked_at=CASE WHEN created_at>$1 THEN created_at ELSE $1 END,revoked_reason='totp-recovery' WHERE user_id=$2 AND revoked_at IS NULL")
                        .bind::<BigInt,_>(now_sec).bind::<BigInt,_>(user_id), &mut *conn,
                ).await?;
                if failure==RecoveryFailurePoint::AfterSessionRevoke { return Err(UserRecoveryRepositoryError::InjectedFailure); }
                let role = UserRole::from_str(&owner.role).map_err(|_| UserRecoveryRepositoryError::StateConflict)?;
                source.require(OperationKind::SelfTotpRecovery, user_id, role, Some(owner.credential_revision), &AuditSummary::Security { password_changed: false, totp_changed: false, sessions_invalidated: true, credential_revision: Some(owner.credential_revision) })?;
                append_self_security_audit!(conn, source);
                Ok(revoked)
            })
        })).await
    }
}
