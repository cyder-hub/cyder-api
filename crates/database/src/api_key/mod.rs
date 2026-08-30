use chrono::Utc;
use diesel::prelude::*;
use rand::{Rng, distr::Alphanumeric, rng};
use serde::{Deserialize, Serialize};

use super::{
    DbResult,
    api_key_acl_rule::{self as api_key_acl_repository, ApiKeyAclRuleRepository},
    credit::{
        CreditAccountRow, CreditBalanceProjectionRow, CreditReplenishmentPlanRow,
        CreditReplenishmentPlanVersionRow, CreditTransactionRow,
    },
    credit_replenishment::CreditReplenishmentRepositoryError,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};
use crate::StoredSecretEnvelope;
use crate::error::PersistenceError;
use cyder_domain::api_key::{ApiKey, ApiKeyAclRule, ApiKeyAclRuleInput, hash_api_key};
use cyder_domain::cost::picos_to_json_safe_micros;
use cyder_domain::credit::{AccountCurrency, CreditReplenishmentPlanPayload, ManagerAmountMicros};
use cyder_domain::enums::{Action, CreditAccountStatus, CreditTransactionKind};

#[derive(Debug)]
pub struct NewApiKey {
    pub id: i64,
    pub api_key_hash: String,
    pub key_prefix: String,
    pub key_last4: String,
    pub name: String,
    pub description: Option<String>,
    pub default_action: Action,
    pub is_enabled: bool,
    pub expires_at: Option<i64>,
    pub rate_limit_rpm: Option<i32>,
    pub max_concurrent_requests: Option<i32>,
    pub quota_daily_requests: Option<i64>,
    pub quota_daily_tokens: Option<i64>,
    pub quota_monthly_tokens: Option<i64>,
    pub deleted_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Default)]
pub struct UpdateApiKeyData {
    pub name: Option<String>,
    pub description: Option<Option<String>>,
    pub default_action: Option<Action>,
    pub is_enabled: Option<bool>,
    pub expires_at: Option<Option<i64>>,
    pub rate_limit_rpm: Option<Option<i32>>,
    pub max_concurrent_requests: Option<Option<i32>>,
    pub quota_daily_requests: Option<Option<i64>>,
    pub quota_daily_tokens: Option<Option<i64>>,
    pub quota_monthly_tokens: Option<Option<i64>>,
}

macro_rules! api_key_rows {
    ($module:ident, $schema:ident) => {
        pub(crate) mod $module {
            use super::*;
            use crate::$schema::api_key;

            #[derive(Queryable, Selectable, Identifiable)]
            #[diesel(table_name = api_key)]
            pub(crate) struct ApiKeyDb {
                id: i64,
                api_key_hash: String,
                key_prefix: String,
                key_last4: String,
                name: String,
                description: Option<String>,
                #[diesel(deserialize_as = crate::schema::db_enum::DbAction)]
                default_action: Action,
                is_enabled: bool,
                expires_at: Option<i64>,
                rate_limit_rpm: Option<i32>,
                max_concurrent_requests: Option<i32>,
                quota_daily_requests: Option<i64>,
                quota_daily_tokens: Option<i64>,
                quota_monthly_tokens: Option<i64>,
                deleted_at: Option<i64>,
                created_at: i64,
                updated_at: i64,
            }

            #[derive(Insertable)]
            #[diesel(table_name = api_key)]
            pub(crate) struct NewApiKeyDb {
                id: i64,
                api_key_hash: String,
                key_prefix: String,
                key_last4: String,
                name: String,
                description: Option<String>,
                #[diesel(serialize_as = crate::schema::db_enum::DbAction)]
                default_action: Action,
                is_enabled: bool,
                expires_at: Option<i64>,
                rate_limit_rpm: Option<i32>,
                max_concurrent_requests: Option<i32>,
                quota_daily_requests: Option<i64>,
                quota_daily_tokens: Option<i64>,
                quota_monthly_tokens: Option<i64>,
                deleted_at: Option<i64>,
                created_at: i64,
                updated_at: i64,
            }

            #[derive(AsChangeset)]
            #[diesel(table_name = api_key)]
            pub(crate) struct UpdateApiKeyDataDb {
                name: Option<String>,
                description: Option<Option<String>>,
                #[diesel(serialize_as = crate::schema::db_enum::DbAction)]
                default_action: Option<Action>,
                is_enabled: Option<bool>,
                expires_at: Option<Option<i64>>,
                rate_limit_rpm: Option<Option<i32>>,
                max_concurrent_requests: Option<Option<i32>>,
                quota_daily_requests: Option<Option<i64>>,
                quota_daily_tokens: Option<Option<i64>>,
                quota_monthly_tokens: Option<Option<i64>>,
            }

            impl ApiKeyDb {
                pub(crate) fn from_db(self) -> ApiKey {
                    ApiKey {
                        id: self.id,
                        api_key_hash: self.api_key_hash,
                        key_prefix: self.key_prefix,
                        key_last4: self.key_last4,
                        name: self.name,
                        description: self.description,
                        default_action: self.default_action,
                        is_enabled: self.is_enabled,
                        expires_at: self.expires_at,
                        rate_limit_rpm: self.rate_limit_rpm,
                        max_concurrent_requests: self.max_concurrent_requests,
                        quota_daily_requests: self.quota_daily_requests,
                        quota_daily_tokens: self.quota_daily_tokens,
                        quota_monthly_tokens: self.quota_monthly_tokens,
                        deleted_at: self.deleted_at,
                        created_at: self.created_at,
                        updated_at: self.updated_at,
                    }
                }
            }

            impl NewApiKeyDb {
                pub(crate) fn to_db(value: &NewApiKey) -> Self {
                    Self {
                        id: value.id,
                        api_key_hash: value.api_key_hash.clone(),
                        key_prefix: value.key_prefix.clone(),
                        key_last4: value.key_last4.clone(),
                        name: value.name.clone(),
                        description: value.description.clone(),
                        default_action: value.default_action.clone(),
                        is_enabled: value.is_enabled,
                        expires_at: value.expires_at,
                        rate_limit_rpm: value.rate_limit_rpm,
                        max_concurrent_requests: value.max_concurrent_requests,
                        quota_daily_requests: value.quota_daily_requests,
                        quota_daily_tokens: value.quota_daily_tokens,
                        quota_monthly_tokens: value.quota_monthly_tokens,
                        deleted_at: value.deleted_at,
                        created_at: value.created_at,
                        updated_at: value.updated_at,
                    }
                }
            }

            impl UpdateApiKeyDataDb {
                pub(crate) fn to_db(value: &UpdateApiKeyData) -> Self {
                    Self {
                        name: value.name.clone(),
                        description: value.description.clone(),
                        default_action: value.default_action.clone(),
                        is_enabled: value.is_enabled,
                        expires_at: value.expires_at,
                        rate_limit_rpm: value.rate_limit_rpm,
                        max_concurrent_requests: value.max_concurrent_requests,
                        quota_daily_requests: value.quota_daily_requests,
                        quota_daily_tokens: value.quota_daily_tokens,
                        quota_monthly_tokens: value.quota_monthly_tokens,
                    }
                }
            }
        }
    };
}

api_key_rows!(_postgres_model, _postgres_schema);
api_key_rows!(_sqlite_model, _sqlite_schema);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RequiredNullable<T>(pub Option<T>);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateApiKeyCreditAccountPayload {
    pub currency_code: AccountCurrency,
    pub opening_balance_micros: i64,
    #[serde(deserialize_with = "deserialize_required_nullable")]
    pub replenishment_plan: RequiredNullable<CreditReplenishmentPlanPayload>,
}

fn deserialize_required_nullable<'de, D, T>(
    deserializer: D,
) -> Result<RequiredNullable<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(RequiredNullable)
}

#[cfg(any(test, feature = "test-support"))]
impl CreateApiKeyCreditAccountPayload {
    pub fn zero_balance_for_test(currency_code: AccountCurrency) -> Self {
        Self {
            currency_code,
            opening_balance_micros: 0,
            replenishment_plan: RequiredNullable(None),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateApiKeyPayload {
    pub name: String,
    pub description: Option<String>,
    pub default_action: Option<Action>,
    pub is_enabled: Option<bool>,
    pub expires_at: Option<i64>,
    pub rate_limit_rpm: Option<i32>,
    pub max_concurrent_requests: Option<i32>,
    pub quota_daily_requests: Option<i64>,
    pub quota_daily_tokens: Option<i64>,
    pub quota_monthly_tokens: Option<i64>,
    pub acl_rules: Option<Vec<ApiKeyAclRuleInput>>,
    pub credit_account: CreateApiKeyCreditAccountPayload,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiKeyCreditAccountSummary {
    pub id: i64,
    pub currency_code: AccountCurrency,
    pub status: CreditAccountStatus,
    pub revision: i64,
    pub available_amount_micros: i64,
    pub available_sub_micro_nonzero: bool,
    pub consumed_amount_micros: i64,
    pub consumed_sub_micro_nonzero: bool,
    pub is_negative: bool,
    pub unknown_exposure_count: u64,
    pub in_flight_count: u64,
    pub replenishment_plan_revision: Option<i64>,
    pub next_replenishment_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct UpdateApiKeyMetadataPayload {
    pub name: Option<String>,
    #[serde(default, with = "::serde_with::rust::double_option")]
    pub description: Option<Option<String>>,
    pub default_action: Option<Action>,
    pub is_enabled: Option<bool>,
    #[serde(default, with = "::serde_with::rust::double_option")]
    pub expires_at: Option<Option<i64>>,
    #[serde(default, with = "::serde_with::rust::double_option")]
    pub rate_limit_rpm: Option<Option<i32>>,
    #[serde(default, with = "::serde_with::rust::double_option")]
    pub max_concurrent_requests: Option<Option<i32>>,
    #[serde(default, with = "::serde_with::rust::double_option")]
    pub quota_daily_requests: Option<Option<i64>>,
    #[serde(default, with = "::serde_with::rust::double_option")]
    pub quota_daily_tokens: Option<Option<i64>>,
    #[serde(default, with = "::serde_with::rust::double_option")]
    pub quota_monthly_tokens: Option<Option<i64>>,
    pub acl_rules: Option<Vec<ApiKeyAclRuleInput>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiKeySummary {
    pub id: i64,
    pub key_prefix: String,
    pub key_last4: String,
    pub name: String,
    pub description: Option<String>,
    pub default_action: Action,
    pub is_enabled: bool,
    pub expires_at: Option<i64>,
    pub rate_limit_rpm: Option<i32>,
    pub max_concurrent_requests: Option<i32>,
    pub quota_daily_requests: Option<i64>,
    pub quota_daily_tokens: Option<i64>,
    pub quota_monthly_tokens: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    pub can_reveal: bool,
    pub credit_account: ApiKeyCreditAccountSummary,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiKeyDetail {
    pub id: i64,
    pub key_prefix: String,
    pub key_last4: String,
    pub name: String,
    pub description: Option<String>,
    pub default_action: Action,
    pub is_enabled: bool,
    pub expires_at: Option<i64>,
    pub rate_limit_rpm: Option<i32>,
    pub max_concurrent_requests: Option<i32>,
    pub quota_daily_requests: Option<i64>,
    pub quota_daily_tokens: Option<i64>,
    pub quota_monthly_tokens: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    pub acl_rules: Vec<ApiKeyAclRule>,
    pub can_reveal: bool,
    pub credit_account: ApiKeyCreditAccountSummary,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ApiKeyReveal {
    pub id: i64,
    pub name: String,
    pub key_prefix: String,
    pub key_last4: String,
    pub api_key: String,
    pub updated_at: i64,
    pub can_reveal: bool,
}

impl std::fmt::Debug for ApiKeyReveal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ApiKeyReveal")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("key_prefix", &self.key_prefix)
            .field("key_last4", &self.key_last4)
            .field("api_key", &"<redacted>")
            .field("updated_at", &self.updated_at)
            .field("can_reveal", &self.can_reveal)
            .finish()
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ApiKeyDetailWithSecret {
    pub detail: ApiKeyDetail,
    pub reveal: ApiKeyReveal,
}

impl std::fmt::Debug for ApiKeyDetailWithSecret {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ApiKeyDetailWithSecret")
            .field("detail", &self.detail)
            .field("reveal", &"<redacted>")
            .finish()
    }
}

pub fn generate_api_key_secret() -> String {
    let random_part: String = rng()
        .sample_iter(&Alphanumeric)
        .take(48)
        .map(char::from)
        .collect();
    format!("cyder-{}", random_part)
}

pub struct ApiKeyIssuance {
    id: i64,
    api_key_hash: String,
    key_prefix: String,
    key_last4: String,
    encrypted_secret: Option<StoredSecretEnvelope>,
}

impl ApiKeyIssuance {
    pub fn new(id: i64, secret: &str, encrypted_secret: Option<StoredSecretEnvelope>) -> Self {
        Self {
            id,
            api_key_hash: hash_api_key(secret),
            key_prefix: key_prefix(secret),
            key_last4: key_last4(secret),
            encrypted_secret,
        }
    }

    pub fn has_encrypted_secret(&self) -> bool {
        self.encrypted_secret.is_some()
    }
}

impl std::fmt::Debug for ApiKeyIssuance {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ApiKeyIssuance")
            .field("id", &self.id)
            .field("api_key_hash", &"<redacted>")
            .field("key_prefix", &self.key_prefix)
            .field("key_last4", &self.key_last4)
            .field(
                "encrypted_secret",
                &self.encrypted_secret.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

#[derive(Clone)]
pub struct ApiKeyRevealMetadata {
    pub id: i64,
    pub secret_tuple_complete: bool,
    pub secret_key_fingerprint: Option<String>,
}

impl std::fmt::Debug for ApiKeyRevealMetadata {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ApiKeyRevealMetadata")
            .field("id", &self.id)
            .field("secret_tuple_complete", &self.secret_tuple_complete)
            .field(
                "secret_key_fingerprint",
                &self.secret_key_fingerprint.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

pub struct ApiKeyStoredSecret {
    pub id: i64,
    pub name: String,
    pub key_prefix: String,
    pub key_last4: String,
    pub updated_at: i64,
    pub envelope: StoredSecretEnvelope,
}

impl std::fmt::Debug for ApiKeyStoredSecret {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ApiKeyStoredSecret")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("key_prefix", &self.key_prefix)
            .field("key_last4", &self.key_last4)
            .field("updated_at", &self.updated_at)
            .field("secret", &"<redacted>")
            .finish()
    }
}

#[derive(QueryableByName)]
struct CreditAccountLockRow {
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    id: i64,
}

pub(crate) fn key_prefix(secret: &str) -> String {
    secret.chars().take(12).collect()
}

pub(crate) fn key_last4(secret: &str) -> String {
    let last4: String = secret.chars().rev().take(4).collect();
    last4.chars().rev().collect()
}

fn map_write_error(context: &str, e: diesel::result::Error) -> PersistenceError {
    match e {
        diesel::result::Error::DatabaseError(
            diesel::result::DatabaseErrorKind::UniqueViolation,
            _,
        ) => PersistenceError::DatabaseDup(Some(context.to_string())),
        other => PersistenceError::DatabaseFatal(Some(format!("{context}: {other}"))),
    }
}

fn map_replenishment_validation(error: CreditReplenishmentRepositoryError) -> PersistenceError {
    PersistenceError::ParamInvalid(Some(error.to_string()))
}

macro_rules! api_key_admin_async_transaction {
    ($connection:ident as $conn:ident, $block:block) => {{
        match $connection {
            crate::runtime::RuntimeConnection::Postgres($conn) => {
                #[allow(unused_imports)]
                use self::_postgres_model::*;
                use crate::_postgres_schema::*;
                #[allow(unused_imports)]
                use crate::api_key_acl_rule::_postgres_model::*;
                use crate::credit::_postgres_model::*;
                use diesel::prelude::*;
                use diesel_async::AsyncConnection;
                $conn.transaction(async move |$conn| $block).await
            }
            crate::runtime::RuntimeConnection::Sqlite($conn) => {
                #[allow(unused_imports)]
                use self::_sqlite_model::*;
                use crate::_sqlite_schema::*;
                #[allow(unused_imports)]
                use crate::api_key_acl_rule::_sqlite_model::*;
                use crate::credit::_sqlite_model::*;
                use diesel::prelude::*;
                use diesel_async::AsyncConnection;
                $conn.transaction(async move |$conn| $block).await
            }
        }
    }};
}

macro_rules! api_key_credit_async_execute {
    ($connection:ident as $conn:ident, $block:block) => {{
        match $connection {
            crate::runtime::RuntimeConnection::Postgres($conn) => {
                #[allow(unused_imports)]
                use self::_postgres_model::*;
                use crate::_postgres_schema::*;
                #[allow(unused_imports)]
                use crate::credit::_postgres_model::*;
                $block
            }
            crate::runtime::RuntimeConnection::Sqlite($conn) => {
                #[allow(unused_imports)]
                use self::_sqlite_model::*;
                use crate::_sqlite_schema::*;
                #[allow(unused_imports)]
                use crate::credit::_sqlite_model::*;
                $block
            }
        }
    }};
}

fn build_credit_account_summary(
    account: &CreditAccountRow,
    projection: &CreditBalanceProjectionRow,
    plan: Option<&CreditReplenishmentPlanRow>,
) -> Result<ApiKeyCreditAccountSummary, PersistenceError> {
    if account.id <= 0
        || account.api_key_id <= 0
        || account.revision < 0
        || projection.credit_account_id != account.id
        || projection.revision < 0
        || projection.consumed_amount_picos < 0
        || projection.unknown_exposure_count < 0
        || plan.is_some_and(|plan| {
            plan.credit_account_id != account.id
                || plan.revision <= 0
                || plan.enabled != plan.next_scheduled_at.is_some()
        })
    {
        return Err(PersistenceError::DatabaseFatal(Some(
            "invalid API key credit account aggregate".to_string(),
        )));
    }
    let available_amount_micros = picos_to_json_safe_micros(i128::from(
        projection.available_amount_picos,
    ))
    .map_err(|error| {
        PersistenceError::DatabaseFatal(Some(format!(
            "API key available credit cannot cross the Manager JSON boundary: {error}"
        )))
    })?;
    let consumed_amount_micros = picos_to_json_safe_micros(i128::from(
        projection.consumed_amount_picos,
    ))
    .map_err(|error| {
        PersistenceError::DatabaseFatal(Some(format!(
            "API key consumed credit cannot cross the Manager JSON boundary: {error}"
        )))
    })?;
    Ok(ApiKeyCreditAccountSummary {
        id: account.id,
        currency_code: account.currency,
        status: account.status,
        revision: account.revision,
        available_amount_micros,
        available_sub_micro_nonzero: projection.available_amount_picos != 0
            && available_amount_micros == 0,
        consumed_amount_micros,
        consumed_sub_micro_nonzero: projection.consumed_amount_picos != 0
            && consumed_amount_micros == 0,
        is_negative: projection.available_amount_picos < 0,
        unknown_exposure_count: u64::try_from(projection.unknown_exposure_count).map_err(|_| {
            PersistenceError::DatabaseFatal(Some(
                "API key credit account has negative unknown exposure".to_string(),
            ))
        })?,
        // Runtime-only state is enriched by ApiKeyAdminService after this
        // durable aggregate is projected.
        in_flight_count: 0,
        replenishment_plan_revision: plan.map(|plan| plan.revision),
        next_replenishment_at: plan.and_then(|plan| plan.next_scheduled_at),
    })
}

macro_rules! load_credit_account_summary_async_in_tx {
    ($conn:ident, $api_key_id:expr) => {{
        let account = diesel_async::RunQueryDsl::first::<CreditAccountRowDb>(
            credit_account::table
                .filter(credit_account::dsl::api_key_id.eq($api_key_id))
                .select(CreditAccountRowDb::as_select()),
            &mut *$conn,
        )
        .await
        .optional()
        .map_err(|error| {
            PersistenceError::DatabaseFatal(Some(format!(
                "Failed to load credit account for API key {}: {}",
                $api_key_id, error
            )))
        })?
        .map(|row| row.from_db())
        .ok_or_else(|| {
            PersistenceError::DatabaseFatal(Some(format!(
                "API key {} is missing its required credit account",
                $api_key_id
            )))
        })?;
        let projection = diesel_async::RunQueryDsl::first::<CreditBalanceProjectionRowDb>(
            credit_balance_projection::table
                .filter(credit_balance_projection::dsl::credit_account_id.eq(account.id))
                .select(CreditBalanceProjectionRowDb::as_select()),
            &mut *$conn,
        )
        .await
        .optional()
        .map_err(|error| {
            PersistenceError::DatabaseFatal(Some(format!(
                "Failed to load credit projection for API key {}: {}",
                $api_key_id, error
            )))
        })?
        .map(|row| row.from_db())
        .ok_or_else(|| {
            PersistenceError::DatabaseFatal(Some(format!(
                "API key {} is missing its required credit projection",
                $api_key_id
            )))
        })?;
        let plan = diesel_async::RunQueryDsl::first::<CreditReplenishmentPlanRowDb>(
            credit_replenishment_plan::table
                .filter(credit_replenishment_plan::dsl::credit_account_id.eq(account.id))
                .select(CreditReplenishmentPlanRowDb::as_select()),
            &mut *$conn,
        )
        .await
        .optional()
        .map_err(|error| {
            PersistenceError::DatabaseFatal(Some(format!(
                "Failed to load replenishment plan for API key {}: {}",
                $api_key_id, error
            )))
        })?
        .map(|row| row.from_db());
        build_credit_account_summary(&account, &projection, plan.as_ref())?
    }};
}

macro_rules! load_api_key_acl_rules_async_in_tx {
    ($conn:ident, $api_key_id:expr) => {{
        let query = api_key_acl_rule::table
            .filter(
                api_key_acl_rule::dsl::api_key_id
                    .eq($api_key_id)
                    .and(api_key_acl_rule::dsl::deleted_at.is_null()),
            )
            .order((
                api_key_acl_rule::dsl::priority.asc(),
                api_key_acl_rule::dsl::created_at.asc(),
                api_key_acl_rule::dsl::id.asc(),
            ))
            .select(ApiKeyAclRuleDb::as_select());
        let rows: Vec<ApiKeyAclRuleDb> = diesel_async::RunQueryDsl::load(query, &mut *$conn)
            .await
            .map_err(|error| {
                PersistenceError::DatabaseFatal(Some(format!(
                    "Failed to load api key ACL rules for {}: {}",
                    $api_key_id, error
                )))
            })?;
        Ok::<Vec<ApiKeyAclRule>, PersistenceError>(
            rows.into_iter().map(ApiKeyAclRuleDb::from_db).collect(),
        )
    }};
}

macro_rules! validate_api_key_acl_targets_async_in_tx {
    ($conn:ident, $acl_rows:expr) => {{
        for acl_row in $acl_rows {
            let (target_kind, target_id, is_active) = match &acl_row.scope {
                cyder_domain::enums::RuleScope::Provider => {
                    let target_id = acl_row.provider_id.ok_or_else(|| {
                        PersistenceError::ParamInvalid(Some(
                            "Provider ACL rule is missing provider_id".to_string(),
                        ))
                    })?;
                    let active_id = diesel_async::RunQueryDsl::first::<i64>(
                        provider::table
                            .filter(provider::dsl::id.eq(target_id))
                            .filter(provider::dsl::deleted_at.is_null())
                            .select(provider::dsl::id),
                        &mut *$conn,
                    )
                    .await
                    .optional()
                    .map_err(|error| {
                        PersistenceError::DatabaseFatal(Some(format!(
                            "Failed to validate Provider ACL target {target_id}: {error}"
                        )))
                    })?;
                    ("Provider", target_id, active_id.is_some())
                }
                cyder_domain::enums::RuleScope::Model => {
                    let target_id = acl_row.model_id.ok_or_else(|| {
                        PersistenceError::ParamInvalid(Some(
                            "Model ACL rule is missing model_id".to_string(),
                        ))
                    })?;
                    let active_id = diesel_async::RunQueryDsl::first::<i64>(
                        model::table
                            .filter(model::dsl::id.eq(target_id))
                            .filter(model::dsl::deleted_at.is_null())
                            .select(model::dsl::id),
                        &mut *$conn,
                    )
                    .await
                    .optional()
                    .map_err(|error| {
                        PersistenceError::DatabaseFatal(Some(format!(
                            "Failed to validate Model ACL target {target_id}: {error}"
                        )))
                    })?;
                    ("Model", target_id, active_id.is_some())
                }
                cyder_domain::enums::RuleScope::LogicalModel => {
                    let target_id = acl_row.logical_model_id.ok_or_else(|| {
                        PersistenceError::ParamInvalid(Some(
                            "Logical Model ACL rule is missing logical_model_id".to_string(),
                        ))
                    })?;
                    let active_id = diesel_async::RunQueryDsl::first::<i64>(
                        logical_model::table
                            .filter(logical_model::dsl::id.eq(target_id))
                            .filter(logical_model::dsl::deleted_at.is_null())
                            .select(logical_model::dsl::id),
                        &mut *$conn,
                    )
                    .await
                    .optional()
                    .map_err(|error| {
                        PersistenceError::DatabaseFatal(Some(format!(
                            "Failed to validate Logical Model ACL target {target_id}: {error}"
                        )))
                    })?;
                    ("Logical Model", target_id, active_id.is_some())
                }
            };
            if !is_active {
                return Err(PersistenceError::ParamInvalid(Some(format!(
                    "ACL rule references {target_kind} {target_id}, which was not found or was deleted"
                ))));
            }
        }
        Ok::<(), PersistenceError>(())
    }};
}

macro_rules! insert_api_key_acl_rules_async_in_tx {
    ($conn:ident, $api_key_id:expr, $acl_rows:expr) => {{
        for acl_row in $acl_rows {
            let db_row = NewApiKeyAclRuleDb::to_db(acl_row);
            let query = diesel::insert_into(api_key_acl_rule::table).values(db_row);
            diesel_async::RunQueryDsl::execute(query, &mut *$conn)
                .await
                .map_err(|error| {
                    PersistenceError::DatabaseFatal(Some(format!(
                        "Failed to insert ACL rules for api key {}: {}",
                        $api_key_id, error
                    )))
                })?;
        }
        Ok::<(), PersistenceError>(())
    }};
}

fn default_api_key_action() -> Action {
    Action::Allow
}

fn build_summary(row: &ApiKey, credit_account: ApiKeyCreditAccountSummary) -> ApiKeySummary {
    ApiKeySummary {
        id: row.id,
        key_prefix: row.key_prefix.clone(),
        key_last4: row.key_last4.clone(),
        name: row.name.clone(),
        description: row.description.clone(),
        default_action: row.default_action.clone(),
        is_enabled: row.is_enabled,
        expires_at: row.expires_at,
        rate_limit_rpm: row.rate_limit_rpm,
        max_concurrent_requests: row.max_concurrent_requests,
        quota_daily_requests: row.quota_daily_requests,
        quota_daily_tokens: row.quota_daily_tokens,
        quota_monthly_tokens: row.quota_monthly_tokens,
        created_at: row.created_at,
        updated_at: row.updated_at,
        can_reveal: false,
        credit_account,
    }
}

pub fn build_reveal(row: &ApiKey, secret: String, can_reveal: bool) -> ApiKeyReveal {
    ApiKeyReveal {
        id: row.id,
        name: row.name.clone(),
        key_prefix: row.key_prefix.clone(),
        key_last4: row.key_last4.clone(),
        api_key: secret,
        updated_at: row.updated_at,
        can_reveal,
    }
}

fn build_detail(
    row: &ApiKey,
    acl_rules: Vec<ApiKeyAclRule>,
    credit_account: ApiKeyCreditAccountSummary,
) -> ApiKeyDetail {
    ApiKeyDetail {
        id: row.id,
        key_prefix: row.key_prefix.clone(),
        key_last4: row.key_last4.clone(),
        name: row.name.clone(),
        description: row.description.clone(),
        default_action: row.default_action.clone(),
        is_enabled: row.is_enabled,
        expires_at: row.expires_at,
        rate_limit_rpm: row.rate_limit_rpm,
        max_concurrent_requests: row.max_concurrent_requests,
        quota_daily_requests: row.quota_daily_requests,
        quota_daily_tokens: row.quota_daily_tokens,
        quota_monthly_tokens: row.quota_monthly_tokens,
        created_at: row.created_at,
        updated_at: row.updated_at,
        acl_rules,
        can_reveal: false,
        credit_account,
    }
}

mod repository;
pub use repository::ApiKeyRepository;

#[cfg(test)]
mod tests;
