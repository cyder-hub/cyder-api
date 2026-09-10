use thiserror::Error;

use crate::error::PersistenceError;
use crate::runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute};
use cyder_domain::api_key::{
    ApiKeyCredentialRotationPlan, ApiKeyPolicyMutationPlan, VersionedApiKeyAggregate,
};
use cyder_domain::enums::{Action, RuleScope};

mod _postgres_model {}
mod _sqlite_model {}

#[derive(Debug, Error)]
pub enum ApiKeyVersionedWriteError {
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error("API Key revision changed before commit")]
    RevisionConflict,
    #[error("API Key Credential switch did not revoke exactly one active row")]
    ActiveCredentialConflict,
    #[error("API Key aggregate is invalid")]
    InvalidAggregate,
}

impl From<diesel::result::Error> for ApiKeyVersionedWriteError {
    fn from(error: diesel::result::Error) -> Self {
        Self::Persistence(PersistenceError::from(error))
    }
}

macro_rules! insert_policy {
    ($conn:ident, $version:expr, $acl:expr) => {{
        diesel_async::RunQueryDsl::execute(
            diesel::insert_into(api_key_version::table).values((
                api_key_version::dsl::id.eq($version.id),
                api_key_version::dsl::api_key_id.eq($version.api_key_id),
                api_key_version::dsl::version_no.eq($version.version_no),
                api_key_version::dsl::name.eq(&$version.name),
                api_key_version::dsl::is_enabled.eq($version.is_enabled),
                api_key_version::dsl::expires_at.eq($version.expires_at),
                api_key_version::dsl::default_action.eq(action_name(&$version.default_action)),
                api_key_version::dsl::rate_limit_rpm.eq($version.rate_limit_rpm),
                api_key_version::dsl::max_concurrent_requests.eq($version.max_concurrent_requests),
                api_key_version::dsl::quota_daily_requests.eq($version.quota_daily_requests),
                api_key_version::dsl::quota_daily_tokens.eq($version.quota_daily_tokens),
                api_key_version::dsl::quota_monthly_tokens.eq($version.quota_monthly_tokens),
                api_key_version::dsl::created_at.eq($version.created_at),
            )),
            &mut *$conn,
        )
        .await
        .map_err(PersistenceError::from)?;
        for rule in $acl {
            diesel_async::RunQueryDsl::execute(
                diesel::insert_into(api_key_version_acl_rule::table).values((
                    api_key_version_acl_rule::dsl::api_key_version_id.eq(rule.api_key_version_id),
                    api_key_version_acl_rule::dsl::rule_order.eq(rule.rule_order),
                    api_key_version_acl_rule::dsl::is_enabled.eq(rule.is_enabled),
                    api_key_version_acl_rule::dsl::effect.eq(action_name(&rule.effect)),
                    api_key_version_acl_rule::dsl::target_kind.eq(scope_name(&rule.target_kind)),
                    api_key_version_acl_rule::dsl::provider_id.eq(rule.provider_id),
                    api_key_version_acl_rule::dsl::model_id.eq(rule.model_id),
                    api_key_version_acl_rule::dsl::logical_model_id.eq(rule.logical_model_id),
                    api_key_version_acl_rule::dsl::note.eq(&rule.note),
                )),
                &mut *$conn,
            )
            .await
            .map_err(PersistenceError::from)?;
        }
        Ok::<(), ApiKeyVersionedWriteError>(())
    }};
}

macro_rules! insert_credential {
    ($conn:ident, $credential:expr) => {{
        diesel_async::RunQueryDsl::execute(
            diesel::insert_into(api_key_credential::table).values((
                api_key_credential::dsl::id.eq($credential.id),
                api_key_credential::dsl::api_key_id.eq($credential.api_key_id),
                api_key_credential::dsl::api_key_hash.eq(&$credential.api_key_hash),
                api_key_credential::dsl::key_prefix.eq(&$credential.key_prefix),
                api_key_credential::dsl::key_last4.eq(&$credential.key_last4),
                api_key_credential::dsl::secret_ciphertext.eq(&$credential.secret_ciphertext),
                api_key_credential::dsl::secret_nonce.eq(&$credential.secret_nonce),
                api_key_credential::dsl::secret_format_version
                    .eq($credential.secret_format_version),
                api_key_credential::dsl::secret_key_fingerprint
                    .eq(&$credential.secret_key_fingerprint),
                api_key_credential::dsl::created_at.eq($credential.created_at),
                api_key_credential::dsl::revoked_at.eq($credential.revoked_at),
            )),
            &mut *$conn,
        )
        .await
        .map_err(PersistenceError::from)
    }};
}

pub struct ApiKeyVersionedWriter;

impl ApiKeyVersionedWriter {
    pub async fn create_with_account(
        database: &DatabaseRuntime,
        aggregate: VersionedApiKeyAggregate,
        credit_account_id: i64,
        currency_code: String,
    ) -> Result<(), ApiKeyVersionedWriteError> {
        aggregate
            .validate()
            .map_err(|_| ApiKeyVersionedWriteError::InvalidAggregate)?;
        let credential = aggregate
            .active_credential()
            .map_err(|_| ApiKeyVersionedWriteError::InvalidAggregate)?
            .clone();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let root = &aggregate.root;
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(api_key::table).values((
                                    api_key::dsl::id.eq(root.id),
                                    api_key::dsl::current_version_id.eq(root.current_version_id),
                                    api_key::dsl::current_name.eq(&root.current_name),
                                    api_key::dsl::description.eq(&root.description),
                                    api_key::dsl::revision.eq(root.revision),
                                    api_key::dsl::deleted_at.eq(root.deleted_at),
                                    api_key::dsl::created_at.eq(root.created_at),
                                    api_key::dsl::updated_at.eq(root.updated_at),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            insert_policy!(conn, &aggregate.current, &aggregate.acl)?;
                            insert_credential!(conn, &credential)?;
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(credit_account::table).values((
                                    credit_account::dsl::id.eq(credit_account_id),
                                    credit_account::dsl::api_key_id.eq(root.id),
                                    credit_account::dsl::currency_code.eq(&currency_code),
                                    credit_account::dsl::status.eq("OPEN"),
                                    credit_account::dsl::revision.eq(0_i64),
                                    credit_account::dsl::created_at.eq(root.created_at),
                                    credit_account::dsl::updated_at.eq(root.created_at),
                                    credit_account::dsl::closed_at.eq(Option::<i64>::None),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(credit_balance_projection::table).values((
                                    credit_balance_projection::dsl::credit_account_id
                                        .eq(credit_account_id),
                                    credit_balance_projection::dsl::revision.eq(0_i64),
                                    credit_balance_projection::dsl::available_amount_picos
                                        .eq(0_i64),
                                    credit_balance_projection::dsl::consumed_amount_picos.eq(0_i64),
                                    credit_balance_projection::dsl::unknown_exposure_count
                                        .eq(0_i64),
                                    credit_balance_projection::dsl::updated_at.eq(root.created_at),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            Ok(())
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn commit_policy(
        database: &DatabaseRuntime,
        api_key_id: i64,
        plan: ApiKeyPolicyMutationPlan,
        now: i64,
    ) -> Result<Option<i64>, ApiKeyVersionedWriteError> {
        let ApiKeyPolicyMutationPlan::AppendVersion {
            expected_revision,
            new_revision,
            version,
            acl,
        } = plan
        else {
            return Ok(None);
        };
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            insert_policy!(conn, &version, &acl)?;
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    api_key::table
                                        .filter(api_key::dsl::id.eq(api_key_id))
                                        .filter(api_key::dsl::revision.eq(expected_revision))
                                        .filter(api_key::dsl::deleted_at.is_null()),
                                )
                                .set((
                                    api_key::dsl::current_version_id.eq(version.id),
                                    api_key::dsl::current_name.eq(&version.name),
                                    api_key::dsl::revision.eq(new_revision),
                                    api_key::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            if affected != 1 {
                                return Err(ApiKeyVersionedWriteError::RevisionConflict);
                            }
                            Ok(Some(version.id))
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn rotate_credential(
        database: &DatabaseRuntime,
        api_key_id: i64,
        plan: ApiKeyCredentialRotationPlan,
    ) -> Result<i64, ApiKeyVersionedWriteError> {
        let ApiKeyCredentialRotationPlan::Rotate {
            expected_revision,
            new_revision,
            revoke_credential_id,
            revoked_at,
            replacement,
        } = plan;
        let replacement_id = replacement.id;
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let revoked = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    api_key_credential::table
                                        .filter(
                                            api_key_credential::dsl::id.eq(revoke_credential_id),
                                        )
                                        .filter(api_key_credential::dsl::api_key_id.eq(api_key_id))
                                        .filter(api_key_credential::dsl::revoked_at.is_null()),
                                )
                                .set((
                                    api_key_credential::dsl::api_key_hash
                                        .eq(Option::<String>::None),
                                    api_key_credential::dsl::secret_ciphertext
                                        .eq(Option::<Vec<u8>>::None),
                                    api_key_credential::dsl::secret_nonce
                                        .eq(Option::<Vec<u8>>::None),
                                    api_key_credential::dsl::secret_format_version
                                        .eq(Option::<i32>::None),
                                    api_key_credential::dsl::secret_key_fingerprint
                                        .eq(Option::<String>::None),
                                    api_key_credential::dsl::revoked_at.eq(Some(revoked_at)),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            if revoked != 1 {
                                return Err(ApiKeyVersionedWriteError::ActiveCredentialConflict);
                            }
                            insert_credential!(conn, &replacement)?;
                            let root = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    api_key::table
                                        .filter(api_key::dsl::id.eq(api_key_id))
                                        .filter(api_key::dsl::revision.eq(expected_revision))
                                        .filter(api_key::dsl::deleted_at.is_null()),
                                )
                                .set((
                                    api_key::dsl::revision.eq(new_revision),
                                    api_key::dsl::updated_at.eq(revoked_at),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            if root != 1 {
                                return Err(ApiKeyVersionedWriteError::RevisionConflict);
                            }
                            Ok(replacement_id)
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn delete_and_close_account(
        database: &DatabaseRuntime,
        api_key_id: i64,
        expected_revision: i64,
        now: i64,
    ) -> Result<(), ApiKeyVersionedWriteError> {
        let new_revision = expected_revision
            .checked_add(1)
            .ok_or(ApiKeyVersionedWriteError::InvalidAggregate)?;
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let credit_account_id = diesel_async::RunQueryDsl::first::<i64>(
                                credit_account::table
                                    .filter(credit_account::dsl::api_key_id.eq(api_key_id))
                                    .select(credit_account::dsl::id),
                                &mut *conn,
                            )
                            .await
                            .optional()
                            .map_err(PersistenceError::from)?
                            .ok_or(ApiKeyVersionedWriteError::InvalidAggregate)?;
                            diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    credit_account::table
                                        .filter(credit_account::dsl::id.eq(credit_account_id)),
                                )
                                .set(
                                    credit_account::dsl::updated_at
                                        .eq(credit_account::dsl::updated_at),
                                ),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    credit_balance_projection::table.filter(
                                        credit_balance_projection::dsl::credit_account_id
                                            .eq(credit_account_id),
                                    ),
                                )
                                .set(
                                    credit_balance_projection::dsl::updated_at
                                        .eq(credit_balance_projection::dsl::updated_at),
                                ),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    credit_replenishment_plan::table.filter(
                                        credit_replenishment_plan::dsl::credit_account_id
                                            .eq(credit_account_id),
                                    ),
                                )
                                .set(
                                    credit_replenishment_plan::dsl::updated_at
                                        .eq(credit_replenishment_plan::dsl::updated_at),
                                ),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    api_key_credential::table
                                        .filter(api_key_credential::dsl::api_key_id.eq(api_key_id))
                                        .filter(api_key_credential::dsl::revoked_at.is_null()),
                                )
                                .set((
                                    api_key_credential::dsl::api_key_hash
                                        .eq(Option::<String>::None),
                                    api_key_credential::dsl::secret_ciphertext
                                        .eq(Option::<Vec<u8>>::None),
                                    api_key_credential::dsl::secret_nonce
                                        .eq(Option::<Vec<u8>>::None),
                                    api_key_credential::dsl::secret_format_version
                                        .eq(Option::<i32>::None),
                                    api_key_credential::dsl::secret_key_fingerprint
                                        .eq(Option::<String>::None),
                                    api_key_credential::dsl::revoked_at.eq(Some(now)),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            let root = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    api_key::table
                                        .filter(api_key::dsl::id.eq(api_key_id))
                                        .filter(api_key::dsl::revision.eq(expected_revision))
                                        .filter(api_key::dsl::deleted_at.is_null()),
                                )
                                .set((
                                    api_key::dsl::deleted_at.eq(Some(now)),
                                    api_key::dsl::revision.eq(new_revision),
                                    api_key::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            if root != 1 {
                                return Err(ApiKeyVersionedWriteError::RevisionConflict);
                            }
                            diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    credit_account::table
                                        .filter(credit_account::dsl::api_key_id.eq(api_key_id))
                                        .filter(credit_account::dsl::status.eq("OPEN")),
                                )
                                .set((
                                    credit_account::dsl::status.eq("CLOSED"),
                                    credit_account::dsl::revision
                                        .eq(credit_account::dsl::revision + 1),
                                    credit_account::dsl::updated_at.eq(now),
                                    credit_account::dsl::closed_at.eq(Some(now)),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    credit_replenishment_plan::table
                                        .filter(
                                            credit_replenishment_plan::dsl::credit_account_id
                                                .eq(credit_account_id),
                                        )
                                        .filter(credit_replenishment_plan::dsl::enabled.eq(true)),
                                )
                                .set((
                                    credit_replenishment_plan::dsl::enabled.eq(false),
                                    credit_replenishment_plan::dsl::next_scheduled_at
                                        .eq(Option::<i64>::None),
                                    credit_replenishment_plan::dsl::revision
                                        .eq(credit_replenishment_plan::dsl::revision + 1),
                                    credit_replenishment_plan::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            Ok(())
                        })
                        .await
                    })
                })
            })
            .await
    }
}

fn action_name(action: &Action) -> &'static str {
    match action {
        Action::Allow => "ALLOW",
        Action::Deny => "DENY",
    }
}

fn scope_name(scope: &RuleScope) -> &'static str {
    match scope {
        RuleScope::Provider => "PROVIDER",
        RuleScope::Model => "MODEL",
        RuleScope::LogicalModel => "LOGICAL_MODEL",
    }
}
