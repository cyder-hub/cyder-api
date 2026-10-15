use super::*;
use crate::schema::db_enum::{DbAction, DbRuleScope};

const KEY_CURRENT_SELECT: &str = "SELECT k.id,k.user_id,c.id AS credential_id,k.revision,c.api_key_hash,c.key_mask,k.name,k.description,k.is_enabled,k.expires_at,k.revoked_at,k.created_at,k.updated_at FROM api_key k JOIN api_key_credential c ON c.api_key_id=k.id AND c.revoked_at IS NULL";

#[cfg(any(test, feature = "test-support"))]
const KEY_SOURCE_SELECT: &str = "SELECT k.id,k.current_version_id,c.id AS credential_id,k.revision,c.api_key_hash,c.key_prefix,c.key_last4,v.name,k.description,v.default_action,v.is_enabled,v.expires_at,v.rate_limit_rpm,v.max_concurrent_requests,v.quota_daily_requests,v.quota_daily_tokens,v.quota_monthly_tokens,k.deleted_at,k.created_at,k.updated_at FROM api_key k JOIN api_key_version v ON v.id=k.current_version_id JOIN api_key_credential c ON c.api_key_id=k.id AND c.revoked_at IS NULL";

#[derive(diesel::QueryableByName)]
struct CurrentApiKeyDb {
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    id: i64,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    user_id: i64,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    credential_id: i64,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    revision: i64,
    #[diesel(sql_type=diesel::sql_types::Text)]
    api_key_hash: String,
    #[diesel(sql_type=diesel::sql_types::Text)]
    key_mask: String,
    #[diesel(sql_type=diesel::sql_types::Text)]
    name: String,
    #[diesel(sql_type=diesel::sql_types::Nullable<diesel::sql_types::Text>)]
    description: Option<String>,
    #[diesel(sql_type=diesel::sql_types::Bool)]
    is_enabled: bool,
    #[diesel(sql_type=diesel::sql_types::Nullable<diesel::sql_types::BigInt>)]
    expires_at: Option<i64>,
    #[diesel(sql_type=diesel::sql_types::Nullable<diesel::sql_types::BigInt>)]
    revoked_at: Option<i64>,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    created_at: i64,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    updated_at: i64,
}
impl CurrentApiKeyDb {
    fn from_db(self) -> ApiKey {
        ApiKey {
            id: self.id,
            user_id: self.user_id,
            credential_id: self.credential_id,
            revision: self.revision,
            api_key_hash: self.api_key_hash,
            key_mask: self.key_mask,
            name: self.name,
            description: self.description,
            is_enabled: self.is_enabled,
            expires_at: self.expires_at,
            revoked_at: self.revoked_at,
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

#[derive(diesel::QueryableByName)]
struct CurrentRevealMetadata {
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    id: i64,
    #[diesel(sql_type=diesel::sql_types::Bool)]
    ciphertext: bool,
    #[diesel(sql_type=diesel::sql_types::Bool)]
    nonce: bool,
    #[diesel(sql_type=diesel::sql_types::Bool)]
    format: bool,
    #[diesel(sql_type=diesel::sql_types::Nullable<diesel::sql_types::Text>)]
    fingerprint: Option<String>,
}
#[derive(diesel::QueryableByName)]
struct CurrentStoredCredential {
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    id: i64,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    credential_id: i64,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    revision: i64,
    #[diesel(sql_type=diesel::sql_types::Text)]
    name: String,
    #[diesel(sql_type=diesel::sql_types::Text)]
    key_mask: String,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    updated_at: i64,
    #[diesel(sql_type=diesel::sql_types::Nullable<diesel::sql_types::Binary>)]
    secret_ciphertext: Option<Vec<u8>>,
    #[diesel(sql_type=diesel::sql_types::Nullable<diesel::sql_types::Binary>)]
    secret_nonce: Option<Vec<u8>>,
    #[diesel(sql_type=diesel::sql_types::Nullable<diesel::sql_types::Integer>)]
    secret_format_version: Option<i32>,
    #[diesel(sql_type=diesel::sql_types::Nullable<diesel::sql_types::Text>)]
    secret_key_fingerprint: Option<String>,
}

pub struct ApiKeyRepository;

#[cfg(any(test, feature = "test-support"))]
macro_rules! current_api_key_query {
    () => {
        api_key::table
            .inner_join(
                api_key_version::table
                    .on(api_key_version::dsl::id.eq(api_key::dsl::current_version_id)),
            )
            .inner_join(
                api_key_credential::table.on(api_key_credential::dsl::api_key_id
                    .eq(api_key::dsl::id)
                    .and(api_key_credential::dsl::revoked_at.is_null())),
            )
    };
}

#[cfg(any(test, feature = "test-support"))]
fn acl_inputs_to_rows(
    id_generator: &cyder_domain::id::IdGenerator,
    api_key_id: i64,
    inputs: &[ApiKeyAclRuleInput],
    now: i64,
) -> DbResult<Vec<crate::api_key_acl_rule::NewApiKeyAclRule>> {
    let rows = api_key_acl_repository::map_rule_inputs(id_generator, api_key_id, inputs, now)?;
    for (index, row) in rows.iter().enumerate() {
        let expected = i32::try_from(index + 1).map_err(|_| {
            PersistenceError::ParamInvalid(Some("API key ACL is too large".to_string()))
        })?;
        if row.priority != expected {
            return Err(PersistenceError::ParamInvalid(Some(
                "API key ACL rule_order must be contiguous and 1-based".to_string(),
            )));
        }
    }
    Ok(rows)
}

macro_rules! insert_policy_version {
    ($conn:ident, $version_id:expr, $api_key_id:expr, $version_no:expr, $payload:expr, $now:expr) => {{
        diesel_async::RunQueryDsl::execute(
            diesel::insert_into(api_key_version::table).values((
                api_key_version::dsl::id.eq($version_id),
                api_key_version::dsl::api_key_id.eq($api_key_id),
                api_key_version::dsl::version_no.eq($version_no),
                api_key_version::dsl::name.eq(&$payload.name),
                api_key_version::dsl::is_enabled.eq($payload.is_enabled.unwrap_or(true)),
                api_key_version::dsl::expires_at.eq($payload.expires_at),
                api_key_version::dsl::default_action.eq(DbAction::from(
                    $payload
                        .default_action
                        .unwrap_or_else(default_api_key_action),
                )),
                api_key_version::dsl::rate_limit_rpm.eq($payload.rate_limit_rpm),
                api_key_version::dsl::max_concurrent_requests.eq($payload.max_concurrent_requests),
                api_key_version::dsl::quota_daily_requests.eq($payload.quota_daily_requests),
                api_key_version::dsl::quota_daily_tokens.eq($payload.quota_daily_tokens),
                api_key_version::dsl::quota_monthly_tokens.eq($payload.quota_monthly_tokens),
                api_key_version::dsl::created_at.eq($now),
            )),
            &mut *$conn,
        )
        .await
        .map_err(|error| map_write_error("Failed to insert API key Policy Version", error))?;
    }};
}

macro_rules! insert_acl_rows {
    ($conn:ident, $version_id:expr, $rows:expr) => {{
        for row in $rows {
            diesel_async::RunQueryDsl::execute(
                diesel::insert_into(api_key_version_acl_rule::table).values((
                    api_key_version_acl_rule::dsl::api_key_version_id.eq($version_id),
                    api_key_version_acl_rule::dsl::rule_order.eq(row.priority),
                    api_key_version_acl_rule::dsl::is_enabled.eq(row.is_enabled),
                    api_key_version_acl_rule::dsl::effect.eq(DbAction::from(row.effect.clone())),
                    api_key_version_acl_rule::dsl::target_kind
                        .eq(DbRuleScope::from(row.scope.clone())),
                    api_key_version_acl_rule::dsl::provider_id.eq(row.provider_id),
                    api_key_version_acl_rule::dsl::model_id.eq(row.model_id),
                    api_key_version_acl_rule::dsl::logical_model_id.eq(row.logical_model_id),
                    api_key_version_acl_rule::dsl::note.eq(&row.description),
                )),
                &mut *$conn,
            )
            .await
            .map_err(|error| map_write_error("Failed to insert API key ACL", error))?;
        }
    }};
}

impl ApiKeyRepository {
    /// Resolves an active verifier and its settled account balance through the
    /// dedicated single-statement read model. Revoked credentials have no hash
    /// and therefore resolve as absent under the existing identity rules.
    #[cfg(any(test, feature = "test-support"))]
    pub async fn get_account_balance_snapshot_by_hash(
        database: &DatabaseRuntime,
        api_key_hash_value: &str,
    ) -> Result<Option<ApiKeyAccountBalanceSnapshot>, CreditAccountRepositoryError> {
        CreditAccountRepository::load_api_key_balance_snapshot(database, api_key_hash_value).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn secret_tuple_for_test(
        database: &DatabaseRuntime,
        id_value: i64,
    ) -> DbResult<(
        Option<Vec<u8>>,
        Option<Vec<u8>>,
        Option<i32>,
        Option<String>,
    )> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::first(
                            api_key_credential::table
                                .filter(api_key_credential::dsl::api_key_id.eq(id_value))
                                .filter(api_key_credential::dsl::revoked_at.is_null())
                                .select((
                                    api_key_credential::dsl::secret_ciphertext,
                                    api_key_credential::dsl::secret_nonce,
                                    api_key_credential::dsl::secret_format_version,
                                    api_key_credential::dsl::secret_key_fingerprint,
                                )),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn update_secret_fingerprint_for_test(
        database: &DatabaseRuntime,
        id_value: i64,
        fingerprint: String,
    ) -> DbResult<()> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::execute(
                            diesel::update(
                                api_key_credential::table
                                    .filter(api_key_credential::dsl::api_key_id.eq(id_value))
                                    .filter(api_key_credential::dsl::revoked_at.is_null()),
                            )
                            .set(
                                api_key_credential::dsl::secret_key_fingerprint
                                    .eq(Some(fingerprint)),
                            ),
                            &mut **conn,
                        )
                        .await
                        .map(|_| ())
                        .map_err(PersistenceError::from)
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn corrupt_secret_ciphertext_for_test(
        database: &DatabaseRuntime,
        id_value: i64,
    ) -> DbResult<()> {
        let mut tuple = Self::secret_tuple_for_test(database, id_value).await?;
        let ciphertext = tuple
            .0
            .as_mut()
            .ok_or(PersistenceError::ApiKeySecretUnavailable)?;
        let first = ciphertext
            .first_mut()
            .ok_or(PersistenceError::ApiKeySecretUnavailable)?;
        *first ^= 1;
        let ciphertext = tuple.0;
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::execute(
                            diesel::update(
                                api_key_credential::table
                                    .filter(api_key_credential::dsl::api_key_id.eq(id_value))
                                    .filter(api_key_credential::dsl::revoked_at.is_null()),
                            )
                            .set(api_key_credential::dsl::secret_ciphertext.eq(ciphertext)),
                            &mut **conn,
                        )
                        .await
                        .map(|_| ())
                        .map_err(PersistenceError::from)
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn load_acl_rules(
        database: &DatabaseRuntime,
        id_value: i64,
    ) -> DbResult<Vec<ApiKeyAclRule>> {
        ApiKeyAclRuleRepository::list_by_api_key_id(database, id_value).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn create_issued(
        database: &DatabaseRuntime,
        payload: &CreateApiKeyPayload,
        issuance: &ApiKeyIssuance,
        replenishment_timezone: chrono_tz::Tz,
    ) -> DbResult<ApiKeyDetail> {
        let now = Utc::now().timestamp_millis();
        let opening_amount_picos =
            ManagerAmountMicros::try_new(payload.credit_account.opening_balance_micros)
                .and_then(ManagerAmountMicros::to_picos)
                .map_err(|error| PersistenceError::ParamInvalid(Some(error.to_string())))?;
        let validated_plan = payload
            .credit_account
            .replenishment_plan
            .0
            .as_ref()
            .map(|plan| plan.validate_at(now, replenishment_timezone))
            .transpose()
            .map_err(|error| map_replenishment_validation(error.into()))?;
        let account_id = database.id_generator().generate_id();
        let opening_transaction_id =
            (opening_amount_picos > 0).then(|| database.id_generator().generate_id());
        let plan_ids = validated_plan.as_ref().map(|_| {
            (
                database.id_generator().generate_id(),
                database.id_generator().generate_id(),
            )
        });
        let acl_rows = acl_inputs_to_rows(
            database.id_generator(),
            issuance.id,
            payload.acl_rules.as_deref().unwrap_or_default(),
            now,
        )?;
        let encrypted = issuance.encrypted_secret.as_ref().map(|secret| {
            (
                secret.ciphertext().to_vec(),
                secret.nonce().to_vec(),
                secret.format_version(),
                secret.key_fingerprint().to_string(),
            )
        });
        let payload = payload.clone();
        let issuance_id = issuance.id;
        let api_key_hash = issuance.api_key_hash.clone();
        let key_prefix = issuance.key_prefix.clone();
        let key_last4 = issuance.key_last4.clone();
        let currency = payload.credit_account.currency_code;
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    api_key_admin_async_transaction!(connection as conn, {
                        validate_api_key_acl_targets_async_in_tx!(conn, &acl_rows)?;
                        diesel_async::RunQueryDsl::execute(
                            diesel::insert_into(api_key::table).values((
                                api_key::dsl::id.eq(issuance_id),
                                api_key::dsl::current_version_id.eq(issuance_id),
                                api_key::dsl::current_name.eq(&payload.name),
                                api_key::dsl::description.eq(&payload.description),
                                api_key::dsl::revision.eq(0_i64),
                                api_key::dsl::deleted_at.eq(None::<i64>),
                                api_key::dsl::created_at.eq(now),
                                api_key::dsl::updated_at.eq(now),
                            )),
                            &mut *conn,
                        )
                        .await
                        .map_err(|error| map_write_error("Failed to create API key Root", error))?;
                        insert_policy_version!(conn, issuance_id, issuance_id, 1_i64, payload, now);
                        insert_acl_rows!(conn, issuance_id, &acl_rows);
                        let (ciphertext, nonce, format_version, fingerprint) = encrypted
                            .map(|(ciphertext, nonce, version, fingerprint)| {
                                (
                                    Some(ciphertext),
                                    Some(nonce),
                                    Some(version),
                                    Some(fingerprint),
                                )
                            })
                            .unwrap_or((None, None, None, None));
                        diesel_async::RunQueryDsl::execute(
                            diesel::insert_into(api_key_credential::table).values((
                                api_key_credential::dsl::id.eq(issuance_id),
                                api_key_credential::dsl::api_key_id.eq(issuance_id),
                                api_key_credential::dsl::api_key_hash.eq(Some(api_key_hash)),
                                api_key_credential::dsl::key_prefix.eq(key_prefix),
                                api_key_credential::dsl::key_last4.eq(key_last4),
                                api_key_credential::dsl::secret_ciphertext.eq(ciphertext),
                                api_key_credential::dsl::secret_nonce.eq(nonce),
                                api_key_credential::dsl::secret_format_version.eq(format_version),
                                api_key_credential::dsl::secret_key_fingerprint.eq(fingerprint),
                                api_key_credential::dsl::created_at.eq(now),
                                api_key_credential::dsl::revoked_at.eq(None::<i64>),
                            )),
                            &mut *conn,
                        )
                        .await
                        .map_err(|error| {
                            map_write_error("Failed to create API key Credential", error)
                        })?;
                        let account = CreditAccountRow {
                            id: account_id,
                            api_key_id: issuance_id,
                            currency_code: currency,
                            status: CreditAccountStatus::Open,
                            revision: 0,
                            created_at: now,
                            updated_at: now,
                            closed_at: None,
                        };
                        diesel_async::RunQueryDsl::execute(
                            diesel::insert_into(credit_account::table)
                                .values(CreditAccountRowDb::to_db(&account)),
                            &mut *conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        if let Some(transaction_id) = opening_transaction_id {
                            let transaction = CreditTransactionRow {
                                id: transaction_id,
                                credit_account_id: account_id,
                                kind: CreditTransactionKind::OpeningGrant,
                                amount_picos: opening_amount_picos,
                                manager_operation_id: None,
                                request_record_id: None,
                                replenishment_cycle_id: None,
                                created_at: now,
                            };
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(credit_transaction::table)
                                    .values(CreditTransactionRowDb::to_db(&transaction)),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                        }
                        let projection = CreditBalanceProjectionRow {
                            credit_account_id: account_id,
                            revision: i64::from(opening_transaction_id.is_some()),
                            available_amount_picos: opening_amount_picos,
                            consumed_amount_picos: 0,
                            unknown_exposure_count: 0,
                            updated_at: now,
                        };
                        diesel_async::RunQueryDsl::execute(
                            diesel::insert_into(credit_balance_projection::table)
                                .values(CreditBalanceProjectionRowDb::to_db(&projection)),
                            &mut *conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        if let (Some(validated), Some((plan_id, version_id))) =
                            (validated_plan, plan_ids)
                        {
                            let plan = CreditReplenishmentPlanRow {
                                id: plan_id,
                                credit_account_id: account_id,
                                revision: 1,
                                enabled: true,
                                next_scheduled_at: Some(validated.next_scheduled_at),
                                created_at: now,
                                updated_at: now,
                            };
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(credit_replenishment_plan::table)
                                    .values(CreditReplenishmentPlanRowDb::to_db(&plan)),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            let version = CreditReplenishmentPlanVersionRow {
                                id: version_id,
                                plan_id,
                                version_no: 1,
                                schema_version:
                                    cyder_domain::credit::CREDIT_REPLENISHMENT_PLAN_SCHEMA_VERSION
                                        as i16,
                                mode: validated.mode,
                                amount_picos: validated.amount_picos,
                                cap_amount_picos: validated.cap_amount_picos,
                                interval_kind: validated.interval,
                                timezone: validated.timezone,
                                effective_from: validated.effective_from,
                                created_at: now,
                            };
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(credit_replenishment_plan_version::table)
                                    .values(CreditReplenishmentPlanVersionRowDb::to_db(&version)),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                        }
                        Ok(())
                    })
                })
            })
            .await?;
        Self::get_detail(database, issuance_id).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn update_metadata(
        database: &DatabaseRuntime,
        id_value: i64,
        payload: &UpdateApiKeyMetadataPayload,
    ) -> DbResult<ApiKeyDetail> {
        let now = Utc::now().timestamp_millis();
        let new_version_id = database.id_generator().generate_id();
        let payload = payload.clone();
        let acl_rows = payload
            .acl_rules
            .as_deref()
            .map(|rules| acl_inputs_to_rows(database.id_generator(), id_value, rules, now))
            .transpose()?;
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    api_key_admin_async_transaction!(connection as conn, {
                        let current = diesel_async::RunQueryDsl::first::<(
                            i64,
                            i64,
                            String,
                            Option<String>,
                            bool,
                            Option<i64>,
                            DbAction,
                            Option<i32>,
                            Option<i32>,
                            Option<i64>,
                            Option<i64>,
                            Option<i64>,
                        )>(
                            api_key::table
                                .inner_join(api_key_version::table.on(
                                    api_key_version::dsl::id.eq(api_key::dsl::current_version_id),
                                ))
                                .filter(api_key::dsl::id.eq(id_value))
                                .filter(api_key::dsl::deleted_at.is_null())
                                .select((
                                    api_key::dsl::revision,
                                    api_key_version::dsl::version_no,
                                    api_key_version::dsl::name,
                                    api_key::dsl::description,
                                    api_key_version::dsl::is_enabled,
                                    api_key_version::dsl::expires_at,
                                    api_key_version::dsl::default_action,
                                    api_key_version::dsl::rate_limit_rpm,
                                    api_key_version::dsl::max_concurrent_requests,
                                    api_key_version::dsl::quota_daily_requests,
                                    api_key_version::dsl::quota_daily_tokens,
                                    api_key_version::dsl::quota_monthly_tokens,
                                )),
                            &mut *conn,
                        )
                        .await
                        .optional()
                        .map_err(PersistenceError::from)?
                        .ok_or_else(|| {
                            PersistenceError::NotFound(Some(format!(
                                "API key {id_value} not found"
                            )))
                        })?;
                        if current.0 != payload.expected_revision {
                            return Err(PersistenceError::DatabaseFatal(Some(
                                "API key revision conflict".to_string(),
                            )));
                        }
                        if let Some(rows) = &acl_rows {
                            validate_api_key_acl_targets_async_in_tx!(conn, rows)?;
                        }
                        let name = payload.name.clone().unwrap_or(current.2);
                        let description = payload.description.clone().unwrap_or(current.3);
                        let is_enabled = payload.is_enabled.unwrap_or(current.4);
                        let expires_at = payload.expires_at.unwrap_or(current.5);
                        let default_action = payload
                            .default_action
                            .map(DbAction::from)
                            .unwrap_or(current.6);
                        let rate_limit_rpm = payload.rate_limit_rpm.unwrap_or(current.7);
                        let max_concurrent_requests =
                            payload.max_concurrent_requests.unwrap_or(current.8);
                        let quota_daily_requests =
                            payload.quota_daily_requests.unwrap_or(current.9);
                        let quota_daily_tokens = payload.quota_daily_tokens.unwrap_or(current.10);
                        let quota_monthly_tokens =
                            payload.quota_monthly_tokens.unwrap_or(current.11);
                        let next_version_no = current.1.checked_add(1).ok_or_else(|| {
                            PersistenceError::ParamInvalid(Some(
                                "API key version number overflow".to_string(),
                            ))
                        })?;
                        let next_revision = current.0.checked_add(1).ok_or_else(|| {
                            PersistenceError::ParamInvalid(Some(
                                "API key revision overflow".to_string(),
                            ))
                        })?;
                        diesel_async::RunQueryDsl::execute(
                            diesel::insert_into(api_key_version::table).values((
                                api_key_version::dsl::id.eq(new_version_id),
                                api_key_version::dsl::api_key_id.eq(id_value),
                                api_key_version::dsl::version_no.eq(next_version_no),
                                api_key_version::dsl::name.eq(&name),
                                api_key_version::dsl::is_enabled.eq(is_enabled),
                                api_key_version::dsl::expires_at.eq(expires_at),
                                api_key_version::dsl::default_action.eq(default_action),
                                api_key_version::dsl::rate_limit_rpm.eq(rate_limit_rpm),
                                api_key_version::dsl::max_concurrent_requests
                                    .eq(max_concurrent_requests),
                                api_key_version::dsl::quota_daily_requests.eq(quota_daily_requests),
                                api_key_version::dsl::quota_daily_tokens.eq(quota_daily_tokens),
                                api_key_version::dsl::quota_monthly_tokens.eq(quota_monthly_tokens),
                                api_key_version::dsl::created_at.eq(now),
                            )),
                            &mut *conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        if let Some(rows) = &acl_rows {
                            insert_acl_rows!(conn, new_version_id, rows);
                        } else {
                            let existing = diesel_async::RunQueryDsl::load::<(
                                i32,
                                bool,
                                DbAction,
                                DbRuleScope,
                                Option<i64>,
                                Option<i64>,
                                Option<i64>,
                                Option<String>,
                            )>(
                                api_key_version_acl_rule::table
                                    .inner_join(
                                        api_key::table.on(api_key::dsl::current_version_id
                                            .eq(api_key_version_acl_rule::dsl::api_key_version_id)),
                                    )
                                    .filter(api_key::dsl::id.eq(id_value))
                                    .order(api_key_version_acl_rule::dsl::rule_order.asc())
                                    .select((
                                        api_key_version_acl_rule::dsl::rule_order,
                                        api_key_version_acl_rule::dsl::is_enabled,
                                        api_key_version_acl_rule::dsl::effect,
                                        api_key_version_acl_rule::dsl::target_kind,
                                        api_key_version_acl_rule::dsl::provider_id,
                                        api_key_version_acl_rule::dsl::model_id,
                                        api_key_version_acl_rule::dsl::logical_model_id,
                                        api_key_version_acl_rule::dsl::note,
                                    )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            for row in existing {
                                diesel_async::RunQueryDsl::execute(
                                    diesel::insert_into(api_key_version_acl_rule::table).values((
                                        api_key_version_acl_rule::dsl::api_key_version_id
                                            .eq(new_version_id),
                                        api_key_version_acl_rule::dsl::rule_order.eq(row.0),
                                        api_key_version_acl_rule::dsl::is_enabled.eq(row.1),
                                        api_key_version_acl_rule::dsl::effect.eq(row.2),
                                        api_key_version_acl_rule::dsl::target_kind.eq(row.3),
                                        api_key_version_acl_rule::dsl::provider_id.eq(row.4),
                                        api_key_version_acl_rule::dsl::model_id.eq(row.5),
                                        api_key_version_acl_rule::dsl::logical_model_id.eq(row.6),
                                        api_key_version_acl_rule::dsl::note.eq(row.7),
                                    )),
                                    &mut *conn,
                                )
                                .await
                                .map_err(PersistenceError::from)?;
                            }
                        }
                        let affected = diesel_async::RunQueryDsl::execute(
                            diesel::update(
                                api_key::table
                                    .filter(api_key::dsl::id.eq(id_value))
                                    .filter(api_key::dsl::revision.eq(current.0)),
                            )
                            .set((
                                api_key::dsl::current_version_id.eq(new_version_id),
                                api_key::dsl::current_name.eq(name),
                                api_key::dsl::description.eq(description),
                                api_key::dsl::revision.eq(next_revision),
                                api_key::dsl::updated_at.eq(now),
                            )),
                            &mut *conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        if affected != 1 {
                            return Err(PersistenceError::DatabaseFatal(Some(
                                "API key revision conflict".to_string(),
                            )));
                        }
                        Ok(())
                    })
                })
            })
            .await?;
        Self::get_detail(database, id_value).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn delete(database: &DatabaseRuntime, id_value: i64) -> DbResult<usize> {
        let existing = Self::get_historical_by_id(database, id_value).await?;
        super::ApiKeyVersionedWriter::delete_and_close_account(
            database,
            id_value,
            existing.revision,
            Utc::now().timestamp_millis().max(existing.updated_at),
        )
        .await
        .map_err(|error| match error {
            super::ApiKeyVersionedWriteError::Persistence(error) => error,
            other => PersistenceError::DatabaseFatal(Some(other.to_string())),
        })?;
        Ok(1)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn create_test_aggregate(
        database: &DatabaseRuntime,
        payload: &CreateApiKeyPayload,
    ) -> DbResult<ApiKeyDetailWithSecret> {
        let secret = generate_api_key_secret();
        let issuance = ApiKeyIssuance::new(database.id_generator().generate_id(), &secret, None);
        let detail = Self::create_issued(database, payload, &issuance, chrono_tz::UTC).await?;
        let row = Self::get_historical_by_id(database, detail.id).await?;
        Ok(ApiKeyDetailWithSecret {
            detail,
            reveal: build_reveal(&row, secret, false),
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn rotate_issued(
        database: &DatabaseRuntime,
        id_value: i64,
        issuance: &ApiKeyIssuance,
    ) -> DbResult<HistoricalApiKey> {
        let now = Utc::now().timestamp_millis();
        let replacement_id = issuance.id;
        let api_key_hash = issuance.api_key_hash.clone();
        let key_prefix = issuance.key_prefix.clone();
        let key_last4 = issuance.key_last4.clone();
        let encrypted = issuance.encrypted_secret.as_ref().map(|secret| {
            (
                secret.ciphertext().to_vec(),
                secret.nonce().to_vec(),
                secret.format_version(),
                secret.key_fingerprint().to_string(),
            )
        });
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    api_key_admin_async_transaction!(connection as conn, {
                        let revision = diesel_async::RunQueryDsl::first::<i64>(
                            api_key::table
                                .filter(api_key::dsl::id.eq(id_value))
                                .filter(api_key::dsl::deleted_at.is_null())
                                .select(api_key::dsl::revision),
                            &mut *conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        let revoked = diesel_async::RunQueryDsl::execute(
                            diesel::update(
                                api_key_credential::table
                                    .filter(api_key_credential::dsl::api_key_id.eq(id_value))
                                    .filter(api_key_credential::dsl::revoked_at.is_null()),
                            )
                            .set((
                                api_key_credential::dsl::api_key_hash.eq(None::<String>),
                                api_key_credential::dsl::secret_ciphertext.eq(None::<Vec<u8>>),
                                api_key_credential::dsl::secret_nonce.eq(None::<Vec<u8>>),
                                api_key_credential::dsl::secret_format_version.eq(None::<i32>),
                                api_key_credential::dsl::secret_key_fingerprint.eq(None::<String>),
                                api_key_credential::dsl::revoked_at.eq(now),
                            )),
                            &mut *conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        if revoked != 1 {
                            return Err(PersistenceError::DatabaseFatal(Some(
                                "API key has no single active Credential".to_string(),
                            )));
                        }
                        let (ciphertext, nonce, format_version, fingerprint) = encrypted
                            .map(|(ciphertext, nonce, version, fingerprint)| {
                                (
                                    Some(ciphertext),
                                    Some(nonce),
                                    Some(version),
                                    Some(fingerprint),
                                )
                            })
                            .unwrap_or((None, None, None, None));
                        diesel_async::RunQueryDsl::execute(
                            diesel::insert_into(api_key_credential::table).values((
                                api_key_credential::dsl::id.eq(replacement_id),
                                api_key_credential::dsl::api_key_id.eq(id_value),
                                api_key_credential::dsl::api_key_hash.eq(Some(api_key_hash)),
                                api_key_credential::dsl::key_prefix.eq(key_prefix),
                                api_key_credential::dsl::key_last4.eq(key_last4),
                                api_key_credential::dsl::secret_ciphertext.eq(ciphertext),
                                api_key_credential::dsl::secret_nonce.eq(nonce),
                                api_key_credential::dsl::secret_format_version.eq(format_version),
                                api_key_credential::dsl::secret_key_fingerprint.eq(fingerprint),
                                api_key_credential::dsl::created_at.eq(now),
                                api_key_credential::dsl::revoked_at.eq(None::<i64>),
                            )),
                            &mut *conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        let next_revision = revision.checked_add(1).ok_or_else(|| {
                            PersistenceError::ParamInvalid(Some(
                                "API key revision overflow".to_string(),
                            ))
                        })?;
                        let affected = diesel_async::RunQueryDsl::execute(
                            diesel::update(
                                api_key::table
                                    .filter(api_key::dsl::id.eq(id_value))
                                    .filter(api_key::dsl::revision.eq(revision)),
                            )
                            .set((
                                api_key::dsl::revision.eq(next_revision),
                                api_key::dsl::updated_at.eq(now),
                            )),
                            &mut *conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        if affected != 1 {
                            return Err(PersistenceError::DatabaseFatal(Some(
                                "API key revision conflict".to_string(),
                            )));
                        }
                        Ok(())
                    })
                })
            })
            .await?;
        Self::get_historical_by_id(database, id_value).await
    }

    #[cfg(any(test, feature = "test-support"))]
    #[cfg(any(test, feature = "test-support"))]
    pub async fn rotate_key(database: &DatabaseRuntime, id_value: i64) -> DbResult<ApiKeyReveal> {
        let secret = generate_api_key_secret();
        let issuance = ApiKeyIssuance::new(database.id_generator().generate_id(), &secret, None);
        let rotated = Self::rotate_issued(database, id_value, &issuance).await?;
        Ok(build_reveal(&rotated, secret, false))
    }

    pub async fn list_reveal_metadata(
        database: &DatabaseRuntime,
    ) -> DbResult<Vec<ApiKeyRevealMetadata>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let rows=diesel_async::RunQueryDsl::load::<CurrentRevealMetadata>(diesel::sql_query("SELECT k.id,c.secret_ciphertext IS NOT NULL AS ciphertext,c.secret_nonce IS NOT NULL AS nonce,c.secret_format_version IS NOT NULL AS format,c.secret_key_fingerprint AS fingerprint FROM api_key k JOIN api_key_credential c ON c.api_key_id=k.id AND c.revoked_at IS NULL WHERE k.revoked_at IS NULL"),&mut **conn).await.map(|rows|rows.into_iter().map(|r|(r.id,r.ciphertext,r.nonce,r.format,r.fingerprint)).collect::<Vec<_>>())
                        .map_err(PersistenceError::from)?;
                        Ok(rows
                            .into_iter()
                            .map(|(id, ciphertext, nonce, version, fingerprint)| {
                                ApiKeyRevealMetadata {
                                    id,
                                    secret_tuple_complete: ciphertext
                                        && nonce
                                        && version
                                        && fingerprint.is_some(),
                                    secret_key_fingerprint: fingerprint,
                                }
                            })
                            .collect())
                    })
                })
            })
            .await
    }

    pub async fn get_reveal_metadata(
        database: &DatabaseRuntime,
        id_value: i64,
    ) -> DbResult<ApiKeyRevealMetadata> {
        database.run_db(DatabaseWorkload::Foreground,move |connection|Box::pin(async move {
            async_db_execute!(connection as conn,no_models,{
                let row=diesel_async::RunQueryDsl::get_result::<CurrentRevealMetadata>(diesel::sql_query("SELECT k.id,c.secret_ciphertext IS NOT NULL AS ciphertext,c.secret_nonce IS NOT NULL AS nonce,c.secret_format_version IS NOT NULL AS format,c.secret_key_fingerprint AS fingerprint FROM api_key k JOIN api_key_credential c ON c.api_key_id=k.id AND c.revoked_at IS NULL WHERE k.id=$1 AND k.revoked_at IS NULL").bind::<diesel::sql_types::BigInt,_>(id_value),&mut **conn).await.map_err(PersistenceError::from)?;
                Ok(ApiKeyRevealMetadata{id:row.id,secret_tuple_complete:row.ciphertext&&row.nonce&&row.format&&row.fingerprint.is_some(),secret_key_fingerprint:row.fingerprint})
            })
        })).await
    }

    pub async fn get_stored_secret(
        database: &DatabaseRuntime,
        id_value: i64,
    ) -> DbResult<ApiKeyStoredSecret> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let row=diesel_async::RunQueryDsl::get_result::<CurrentStoredCredential>(diesel::sql_query("SELECT k.id,c.id AS credential_id,k.revision,k.name,c.key_mask,k.updated_at,c.secret_ciphertext,c.secret_nonce,c.secret_format_version,c.secret_key_fingerprint FROM api_key k JOIN api_key_credential c ON c.api_key_id=k.id AND c.revoked_at IS NULL WHERE k.id=$1 AND k.revoked_at IS NULL").bind::<diesel::sql_types::BigInt,_>(id_value),&mut **conn).await.map_err(PersistenceError::from)?;
                        let envelope=StoredSecretEnvelope::try_from_optional_parts(row.secret_ciphertext,row.secret_nonce,row.secret_format_version,row.secret_key_fingerprint)
                            .ok().flatten().ok_or(PersistenceError::ApiKeySecretUnavailable)?;
                        Ok(ApiKeyStoredSecret{id:row.id,credential_id:row.credential_id,revision:row.revision,name:row.name,key_mask:row.key_mask,updated_at:row.updated_at,envelope})
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn get_detail(database: &DatabaseRuntime, id_value: i64) -> DbResult<ApiKeyDetail> {
        let row = Self::get_historical_by_id(database, id_value).await?;
        let acl = Self::load_acl_rules(database, id_value).await?;
        let credit_account = load_credit_summary(database, id_value).await?;
        Ok(build_detail(&row, acl, credit_account))
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn list_summary(database: &DatabaseRuntime) -> DbResult<Vec<ApiKeySummary>> {
        let rows = load_historical_keys(database).await?;
        let mut summaries = Vec::with_capacity(rows.len());
        for row in rows {
            let credit_account = load_credit_summary(database, row.id).await?;
            summaries.push(build_summary(&row, credit_account));
        }
        Ok(summaries)
    }

    pub async fn list_all_active(database: &DatabaseRuntime) -> DbResult<Vec<ApiKey>> {
        load_keys(database, true).await
    }

    pub async fn list_all_undeleted(database: &DatabaseRuntime) -> DbResult<Vec<ApiKey>> {
        load_keys(database, false).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn get_historical_by_id(
        database: &DatabaseRuntime,
        id_value: i64,
    ) -> DbResult<HistoricalApiKey> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::get_result::<HistoricalApiKeyDb>(
                            diesel::sql_query(format!(
                                "{KEY_SOURCE_SELECT} WHERE k.id=$1 AND k.deleted_at IS NULL"
                            ))
                            .bind::<diesel::sql_types::BigInt, _>(id_value),
                            &mut **conn,
                        )
                        .await
                        .map(HistoricalApiKeyDb::from_db)
                        .map_err(PersistenceError::from)
                    })
                })
            })
            .await
    }

    pub async fn get_by_id(database: &DatabaseRuntime, id_value: i64) -> DbResult<ApiKey> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::get_result::<CurrentApiKeyDb>(
                            diesel::sql_query(format!(
                                "{KEY_CURRENT_SELECT} WHERE k.id=$1 AND k.revoked_at IS NULL"
                            ))
                            .bind::<diesel::sql_types::BigInt, _>(id_value),
                            &mut **conn,
                        )
                        .await
                        .map(CurrentApiKeyDb::from_db)
                        .map_err(PersistenceError::from)
                    })
                })
            })
            .await
    }

    pub async fn get_by_hash(
        database: &DatabaseRuntime,
        api_key_hash_value: &str,
    ) -> DbResult<Option<ApiKey>> {
        let hash = api_key_hash_value.to_string();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::get_result::<CurrentApiKeyDb>(
                            diesel::sql_query(format!(
                                "{KEY_CURRENT_SELECT} WHERE c.api_key_hash=$1 AND k.revoked_at IS NULL"
                            ))
                            .bind::<diesel::sql_types::Text, _>(hash),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map(|row| row.map(CurrentApiKeyDb::from_db))
                        .map_err(PersistenceError::from)
                    })
                })
            })
            .await
    }

    pub async fn get_active_by_hash(
        database: &DatabaseRuntime,
        api_key_hash_value: &str,
    ) -> DbResult<Option<ApiKey>> {
        let now = chrono::Utc::now().timestamp_millis();
        Ok(Self::get_by_hash(database, api_key_hash_value)
            .await?
            .filter(|row| {
                row.revoked_at.is_none()
                    && row.is_enabled
                    && row.expires_at.is_none_or(|expires_at| expires_at > now)
            }))
    }
}

async fn load_keys(database: &DatabaseRuntime, active_only: bool) -> DbResult<Vec<ApiKey>> {
    database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    let now=chrono::Utc::now().timestamp_millis();
                    let sql=format!("{KEY_CURRENT_SELECT} WHERE k.revoked_at IS NULL AND (NOT $1 OR (k.is_enabled AND (k.expires_at IS NULL OR k.expires_at>$2))) ORDER BY k.created_at DESC");
                    diesel_async::RunQueryDsl::load::<CurrentApiKeyDb>(diesel::sql_query(sql).bind::<diesel::sql_types::Bool,_>(active_only).bind::<diesel::sql_types::BigInt,_>(now),&mut **conn)
                    .await
                    .map(|rows| rows.into_iter().map(CurrentApiKeyDb::from_db).collect())
                    .map_err(PersistenceError::from)
                })
            })
        })
        .await
}

#[cfg(any(test, feature = "test-support"))]
async fn load_credit_summary(
    database: &DatabaseRuntime,
    api_key_id: i64,
) -> DbResult<ApiKeyCreditAccountSummary> {
    database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                api_key_credit_async_execute!(connection as conn, {
                    Ok(load_credit_account_summary_async_in_tx!(conn, api_key_id))
                })
            })
        })
        .await
}

#[cfg(any(test, feature = "test-support"))]
async fn load_historical_keys(database: &DatabaseRuntime) -> DbResult<Vec<HistoricalApiKey>> {
    database.run_db(DatabaseWorkload::Foreground, |connection| Box::pin(async move {
        async_db_execute!(connection as conn, no_models, {
            diesel_async::RunQueryDsl::load::<HistoricalApiKeyDb>(diesel::sql_query(format!("{KEY_SOURCE_SELECT} WHERE k.deleted_at IS NULL ORDER BY k.created_at DESC")), &mut **conn)
                .await.map(|rows| rows.into_iter().map(HistoricalApiKeyDb::from_db).collect()).map_err(PersistenceError::from)
        })
    })).await
}
