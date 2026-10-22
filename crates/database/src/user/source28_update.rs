//! Shipped Source28 identity/admission behavior for frozen upgrade fixtures only.
//! The production UserRepository retains native V2 plan coordination.
use super::*;

pub struct Source28UserRepository;
impl Source28UserRepository {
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
        audit: DatabaseMutationAudit,
    ) -> Result<UserUpdateResult, UserRepositoryError> {
        Self::update_internal(
            database,
            user_id,
            expected_revision,
            now,
            draft,
            MutationAudit::Required(audit),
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
        if user_id <= 0 {
            return Err(UserError::InvalidId.into());
        }
        let backend = database.backend();
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, write_transaction(UserRepositoryError), async move |conn| {
                let mut query = format!("{USER_ACCOUNT_SELECT} WHERE u.id=$1");
                if backend == crate::runtime::DatabaseBackendKind::Postgres { query.push_str(" FOR UPDATE OF u"); }
                let snapshot = diesel_async::RunQueryDsl::get_result::<UserAccountRow>(
                    diesel::sql_query(query).bind::<BigInt,_>(user_id), &mut *conn,
                ).await.optional()?.ok_or(UserRepositoryError::NotFound(user_id))?.decode()?;
                let user = snapshot.user;
                let prior_policy = snapshot.admission_policy;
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
                audit.require(OperationKind::UserUpdate, OperationTarget::User { id: state.id }, Some(state.revision))?;
                audit.require_summary(&AuditSummary::User { is_enabled: Some(state.is_enabled), role: None,
                    limits_changed: prior_policy.governance() != policy.governance(), credential_revision: None })?;
                append_mutation_audit!(conn, audit);
                Ok(UserUpdateResult { user: next, admission_policy: policy, changed: true, reenabled })
            })
        })).await
    }
}
