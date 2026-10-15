//! User identity commands share the User-row lock with password/TOTP writes.

use crate::operation_audit::{
    DatabaseMutationAudit,
    mutation::{MutationAudit, append_mutation_audit},
};
use cyder_domain::operation_audit::{AuditSummary, OperationKind, OperationTarget};

use super::{UserAuthRepository, UserAuthRepositoryError};
use crate::runtime::{
    DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute,
};
use cyder_domain::{
    auth::{
        UserCredentialRecord, UserCredentialState, UserCredentialStateError,
        validate_manager_credential_epoch,
    },
    user::{
        ExpectedUserRevisions, UserError, UserRole, UserRoleChangePlan, UserRoot, UserRootState,
    },
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Bool, Nullable, Text},
};
use std::str::FromStr;

pub struct UserSecurityMutationInput {
    pub user_id: i64,
    pub expected: ExpectedUserRevisions,
    pub new_epoch: String,
    pub now_ms: i64,
}

#[derive(Clone, PartialEq, Eq)]
pub struct UserSecurityMutationResult {
    pub user_id: i64,
    pub role: UserRole,
    pub changed: bool,
    pub revision: i64,
    pub credential_revision: i64,
    pub revoked_sessions: usize,
    replaced_credential_epoch: Option<String>,
}

impl UserSecurityMutationResult {
    /// Internal commit proof for evicting only the authentication state replaced
    /// by this transaction. Never project this field into a response or log.
    pub fn replaced_credential_epoch(&self) -> Option<&str> {
        self.replaced_credential_epoch.as_deref()
    }
}

impl std::fmt::Debug for UserSecurityMutationResult {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("UserSecurityMutationResult")
            .field("user_id", &self.user_id)
            .field("role", &self.role)
            .field("changed", &self.changed)
            .field("revision", &self.revision)
            .field("credential_revision", &self.credential_revision)
            .field("revoked_sessions", &self.revoked_sessions)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UserSecurityFailurePoint {
    None,
    AfterUser,
    AfterTotpDelete,
    AfterSessionRevocation,
}
#[derive(Clone, Copy)]
enum Command {
    Role(UserRole),
    ClearTotp,
}

#[derive(QueryableByName)]
struct SecurityRow {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=Text)]
    username: String,
    #[diesel(sql_type=Text)]
    nickname: String,
    #[diesel(sql_type=Text)]
    role: String,
    #[diesel(sql_type=Bool)]
    is_enabled: bool,
    #[diesel(sql_type=BigInt)]
    revision: i64,
    #[diesel(sql_type=BigInt)]
    created_at: i64,
    #[diesel(sql_type=BigInt)]
    updated_at: i64,
    #[diesel(sql_type=Nullable<Text>)]
    password_verifier: Option<String>,
    #[diesel(sql_type=Text)]
    credential_epoch: String,
    #[diesel(sql_type=BigInt)]
    credential_revision: i64,
}
#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type=BigInt)]
    value: i64,
}

fn domain_error(error: UserError) -> UserAuthRepositoryError {
    match error {
        UserError::RevisionConflict => UserAuthRepositoryError::UserRevisionConflict,
        UserError::CredentialRevisionConflict => {
            UserAuthRepositoryError::CredentialRevisionConflict
        }
        UserError::AdministratorTarget => UserAuthRepositoryError::AdministratorTarget,
        other => UserAuthRepositoryError::InvalidUser(other),
    }
}
fn inject(
    actual: UserSecurityFailurePoint,
    point: UserSecurityFailurePoint,
) -> Result<(), UserAuthRepositoryError> {
    if actual == point {
        Err(UserAuthRepositoryError::InjectedFailure(
            "security mutation",
        ))
    } else {
        Ok(())
    }
}

impl UserAuthRepository {
    #[cfg(any(test, feature = "test-support"))]
    pub async fn change_user_role(
        database: &DatabaseRuntime,
        input: UserSecurityMutationInput,
        role: UserRole,
    ) -> Result<UserSecurityMutationResult, UserAuthRepositoryError> {
        security_mutation(
            database,
            input,
            Command::Role(role),
            UserSecurityFailurePoint::None,
            MutationAudit::HistoricalFixture,
        )
        .await
    }
    #[cfg(any(test, feature = "test-support"))]
    pub async fn clear_user_totp(
        database: &DatabaseRuntime,
        input: UserSecurityMutationInput,
    ) -> Result<UserSecurityMutationResult, UserAuthRepositoryError> {
        security_mutation(
            database,
            input,
            Command::ClearTotp,
            UserSecurityFailurePoint::None,
            MutationAudit::HistoricalFixture,
        )
        .await
    }
    pub async fn change_user_role_audited(
        database: &DatabaseRuntime,
        input: UserSecurityMutationInput,
        role: UserRole,
        audit: DatabaseMutationAudit,
    ) -> Result<UserSecurityMutationResult, UserAuthRepositoryError> {
        security_mutation(
            database,
            input,
            Command::Role(role),
            UserSecurityFailurePoint::None,
            MutationAudit::Required(audit),
        )
        .await
    }
    pub async fn clear_user_totp_audited(
        database: &DatabaseRuntime,
        input: UserSecurityMutationInput,
        audit: DatabaseMutationAudit,
    ) -> Result<UserSecurityMutationResult, UserAuthRepositoryError> {
        security_mutation(
            database,
            input,
            Command::ClearTotp,
            UserSecurityFailurePoint::None,
            MutationAudit::Required(audit),
        )
        .await
    }
    #[cfg(feature = "test-support")]
    pub async fn change_user_role_with_failure(
        database: &DatabaseRuntime,
        input: UserSecurityMutationInput,
        role: UserRole,
        failure: UserSecurityFailurePoint,
    ) -> Result<UserSecurityMutationResult, UserAuthRepositoryError> {
        security_mutation(
            database,
            input,
            Command::Role(role),
            failure,
            MutationAudit::HistoricalFixture,
        )
        .await
    }
    #[cfg(feature = "test-support")]
    pub async fn clear_user_totp_with_failure(
        database: &DatabaseRuntime,
        input: UserSecurityMutationInput,
        failure: UserSecurityFailurePoint,
    ) -> Result<UserSecurityMutationResult, UserAuthRepositoryError> {
        security_mutation(
            database,
            input,
            Command::ClearTotp,
            failure,
            MutationAudit::HistoricalFixture,
        )
        .await
    }
}

async fn security_mutation(
    database: &DatabaseRuntime,
    input: UserSecurityMutationInput,
    command: Command,
    failure: UserSecurityFailurePoint,
    audit: MutationAudit,
) -> Result<UserSecurityMutationResult, UserAuthRepositoryError> {
    if input.user_id <= 0 || input.now_ms < 0 {
        return Err(UserAuthRepositoryError::Inconsistent);
    }
    validate_manager_credential_epoch(&input.new_epoch).map_err(|_| {
        UserAuthRepositoryError::InvalidCredential(UserCredentialStateError::InvalidEpoch)
    })?;
    let backend = database.backend();
    database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
        async_db_execute!(connection as conn, no_models, write_transaction(UserAuthRepositoryError), async move |conn| {
            let mut sql="SELECT u.id,u.username,u.nickname,u.role,u.is_enabled,u.revision,u.created_at,u.updated_at,u.password_verifier,u.credential_epoch,u.credential_revision FROM users u WHERE u.id=$1".to_owned();
            if backend==DatabaseBackendKind::Postgres { sql.push_str(" FOR UPDATE OF u"); }
            let row=diesel_async::RunQueryDsl::get_result::<SecurityRow>(diesel::sql_query(sql).bind::<BigInt,_>(input.user_id), &mut *conn).await.optional()?.ok_or(UserAuthRepositoryError::NotFound(input.user_id))?;
            let role=UserRole::from_str(&row.role).map_err(domain_error)?;
            let user=UserRoot::from_state(UserRootState { id:row.id, username:row.username, nickname:row.nickname, role, is_enabled:row.is_enabled, revision:row.revision, created_at:row.created_at, updated_at:row.updated_at }).map_err(domain_error)?;
            let credential=UserCredentialState::from_record(UserCredentialRecord { user_id:row.id, role, is_enabled:row.is_enabled, password_verifier:row.password_verifier, credential_epoch:row.credential_epoch, credential_revision:row.credential_revision })?;
            if role.is_admin() { return Err(UserAuthRepositoryError::AdministratorTarget); }
            if input.expected.revision!=user.revision() { return Err(UserAuthRepositoryError::UserRevisionConflict); }
            if input.expected.credential_revision!=credential.credential_revision() { return Err(UserAuthRepositoryError::CredentialRevisionConflict); }
            if input.now_ms<row.updated_at { return Err(UserAuthRepositoryError::Inconsistent); }
            let mut result=UserSecurityMutationResult { user_id:row.id, role, changed:false, revision:row.revision, credential_revision:row.credential_revision, revoked_sessions:0, replaced_credential_epoch:None };
            let (next_role, next_revision, next_credential_revision, reason)=match command {
                Command::Role(target)=> match user.plan_role_change(&credential, input.expected, target, input.now_ms).map_err(domain_error)? {
                    UserRoleChangePlan::Noop=>return Ok(result),
                    UserRoleChangePlan::Change{next,next_credential_revision,..}=>(next.role(),next.revision(),next_credential_revision,"user-role-changed"),
                },
                Command::ClearTotp=> {
                    let bound=diesel_async::RunQueryDsl::get_result::<CountRow>(diesel::sql_query("SELECT COUNT(*) AS value FROM user_totp WHERE user_id=$1").bind::<BigInt,_>(input.user_id), &mut *conn).await?.value;
                    if bound==0 { return Ok(result); }
                    (role, row.revision.checked_add(1).ok_or(UserAuthRepositoryError::Inconsistent)?, row.credential_revision.checked_add(1).ok_or(UserAuthRepositoryError::Inconsistent)?, "user-totp-cleared")
                },
            };
            if credential.credential_epoch()==input.new_epoch { return Err(UserAuthRepositoryError::InvalidCredential(UserCredentialStateError::EpochUnchanged)); }
            let changed=diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE users SET role=$1,revision=$2,updated_at=$3,credential_revision=$4,credential_epoch=$5 WHERE id=$6 AND role IN ('manager','user') AND revision=$7 AND credential_revision=$8")
                .bind::<Text,_>(next_role.as_str()).bind::<BigInt,_>(next_revision).bind::<BigInt,_>(input.now_ms).bind::<BigInt,_>(next_credential_revision).bind::<Text,_>(&input.new_epoch).bind::<BigInt,_>(input.user_id).bind::<BigInt,_>(input.expected.revision).bind::<BigInt,_>(input.expected.credential_revision), &mut *conn).await?;
            if changed!=1 { return Err(UserAuthRepositoryError::UserRevisionConflict); }
            inject(failure,UserSecurityFailurePoint::AfterUser)?;
            if matches!(command,Command::ClearTotp) {
                diesel_async::RunQueryDsl::execute(diesel::sql_query("DELETE FROM user_totp_recovery_code WHERE user_id=$1").bind::<BigInt,_>(input.user_id), &mut *conn).await?;
                diesel_async::RunQueryDsl::execute(diesel::sql_query("DELETE FROM user_totp WHERE user_id=$1").bind::<BigInt,_>(input.user_id), &mut *conn).await?;
                inject(failure,UserSecurityFailurePoint::AfterTotpDelete)?;
            }
            result.revoked_sessions=diesel_async::RunQueryDsl::execute(diesel::sql_query("UPDATE user_auth_session SET revoked_at=CASE WHEN created_at>$1 THEN created_at ELSE $1 END,revoked_reason=$2 WHERE user_id=$3 AND revoked_at IS NULL")
                .bind::<BigInt,_>(input.now_ms).bind::<Text,_>(reason).bind::<BigInt,_>(input.user_id), &mut *conn).await?;
            inject(failure,UserSecurityFailurePoint::AfterSessionRevocation)?;
            result.role=next_role;
            result.revision=next_revision;
            result.credential_revision=next_credential_revision;
            result.changed=true;
            result.replaced_credential_epoch=Some(credential.credential_epoch().to_owned());
            match command {
                Command::Role(_) => {
                    audit.require(OperationKind::UserRoleChange, OperationTarget::User { id: input.user_id }, Some(result.revision))?;
                    audit.require_summary(&AuditSummary::User { is_enabled: None, role: Some(result.role), limits_changed: false,
                        credential_revision: Some(result.credential_revision) })?;
                },
                Command::ClearTotp => {
                    audit.require(OperationKind::UserTotpClear, OperationTarget::User { id: input.user_id }, Some(result.revision))?;
                    audit.require_summary(&AuditSummary::Security { password_changed: false, totp_changed: true, sessions_invalidated: true,
                        credential_revision: Some(result.credential_revision) })?;
                },
            }
            append_mutation_audit!(conn, audit);
            Ok(result)
        })
    })).await
}
