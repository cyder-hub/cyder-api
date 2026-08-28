use chrono::Utc;
use diesel::prelude::*;
use serde::Serialize;
use thiserror::Error;

use super::{
    error::PersistenceError,
    runtime::{
        DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute,
    },
};
use {
    crate::db_object_no_default,
    cyder_domain::cost::{
        promotion::{PromotionMultiplier, PromotionSnapshot, PromotionTarget},
        rate_card::{ChargeTrigger, CurrencyCode, RateCardConfigCandidate},
        rating::{
            COST_FACT_SCHEMA_VERSION, CostFactDraft, CostFactIssue, CostFactLine,
            CostFactValidationError, MoneyPicos, RATING_ENGINE_VERSION, RateCardBindingSnapshot,
            RateCardVersionSnapshot, RatingContextSnapshot, RatingContextState, RatingFingerprint,
            RatingIssueCode, RatingStatus,
        },
    },
    cyder_domain::enums::{BillingMode, CostNonBillableReason, ModelKind},
    cyder_domain::usage::UsageEvidenceSource,
};

/// Parent + both child collections are loaded in exactly three SQL statements.
pub const COST_FACT_AGGREGATE_QUERY_COUNT: usize = 3;

db_object_no_default! {
    #[derive(Queryable, QueryableByName, Selectable, Insertable, Identifiable, Debug, Clone)]
    #[diesel(table_name = cost_fact)]
    pub struct CostFactRow {
        pub(crate) id: i64,
        pub(crate) request_record_id: i64,
        #[diesel(deserialize_as = crate::schema::db_enum::DbBillingMode)]
        #[diesel(serialize_as = crate::schema::db_enum::DbBillingMode)]
        pub(crate) billing_mode: BillingMode,
        #[diesel(deserialize_as = crate::schema::db_enum::DbNullableCostNonBillableReason)]
        #[diesel(serialize_as = crate::schema::db_enum::DbNullableCostNonBillableReason)]
        pub(crate) non_billable_reason: Option<CostNonBillableReason>,
        pub(crate) status: String,
        pub(crate) pricing_at: Option<i64>,
        pub(crate) schema_version: i16,
        pub(crate) engine_version: i16,
        pub(crate) input_fingerprint: String,
        pub(crate) context_state: Option<String>,
        pub(crate) provider_id: Option<i64>,
        pub(crate) model_id: Option<i64>,
        pub(crate) source_id: Option<i64>,
        pub(crate) binding_revision: Option<i64>,
        pub(crate) rate_card_id: Option<i64>,
        pub(crate) version_id: Option<i64>,
        pub(crate) version_number: Option<i64>,
        pub(crate) version_revision: Option<i64>,
        #[diesel(deserialize_as = crate::schema::db_enum::DbNullableModelKind)]
        #[diesel(serialize_as = crate::schema::db_enum::DbNullableModelKind)]
        pub(crate) version_model_kind: Option<ModelKind>,
        pub(crate) version_currency_code: Option<String>,
        pub(crate) version_effective_from: Option<i64>,
        pub(crate) version_config_json: Option<String>,
        pub(crate) promotion_id: Option<i64>,
        pub(crate) promotion_revision: Option<i64>,
        pub(crate) promotion_scope: Option<String>,
        pub(crate) promotion_target_id: Option<i64>,
        pub(crate) promotion_multiplier_ppm: Option<i64>,
        pub(crate) promotion_starts_at: Option<i64>,
        pub(crate) promotion_ends_at: Option<i64>,
        pub(crate) calculated_currency_code: Option<String>,
        pub(crate) calculated_amount_picos: Option<i64>,
        pub(crate) known_subtotal_currency_code: Option<String>,
        pub(crate) known_subtotal_amount_picos: Option<i64>,
        pub(crate) created_at: i64,
    }

    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone)]
    #[diesel(table_name = cost_fact_line)]
    #[diesel(primary_key(cost_fact_id, ordinal))]
    pub struct CostFactLineRow {
        pub(crate) cost_fact_id: i64,
        pub(crate) ordinal: i16,
        pub(crate) meter: String,
        pub(crate) usage_quantity: Option<i64>,
        pub(crate) usage_source: Option<String>,
        pub(crate) band_min_total_input_tokens: i64,
        pub(crate) band_is_tier: bool,
        pub(crate) quoted_amount_picos: i64,
        pub(crate) pricing_quantity: i64,
        pub(crate) charge_trigger: Option<String>,
        pub(crate) trigger_matched: Option<bool>,
        pub(crate) tou_weekday: Option<i16>,
        pub(crate) tou_start_minute: Option<i16>,
        pub(crate) tou_end_minute: Option<i16>,
        pub(crate) tou_multiplier_ppm: i64,
        pub(crate) promotion_multiplier_ppm: i64,
        pub(crate) currency_code: String,
        pub(crate) amount_picos: i64,
    }

    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone)]
    #[diesel(table_name = cost_fact_issue)]
    #[diesel(primary_key(cost_fact_id, ordinal))]
    pub struct CostFactIssueRow {
        pub(crate) cost_fact_id: i64,
        pub(crate) ordinal: i16,
        pub(crate) code: String,
        pub(crate) meter: Option<String>,
        pub(crate) rule_id: Option<i64>,
        pub(crate) safe_message: Option<String>,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PersistedCostFact {
    pub id: i64,
    pub request_record_id: i64,
    pub created_at: i64,
    pub fact: CostFactDraft,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppendCostFactResult {
    pub aggregate: PersistedCostFact,
    pub created: bool,
}

#[derive(Debug, Error)]
pub enum CostFactRepositoryError {
    #[error(transparent)]
    Validation(#[from] CostFactValidationError),
    #[error("RequestRecord {0} does not exist")]
    RequestRecordNotFound(i64),
    #[error("a different CostFact already exists for RequestRecord {0}")]
    ContentConflict(i64),
    #[error("persisted CostFact integrity violation: {0}")]
    Integrity(String),
    #[error("CostFact database operation {operation} failed: {source}")]
    Database {
        operation: &'static str,
        #[source]
        source: diesel::result::Error,
    },
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
}

fn db_error(operation: &'static str, source: diesel::result::Error) -> CostFactRepositoryError {
    CostFactRepositoryError::Database { operation, source }
}

impl From<diesel::result::Error> for CostFactRepositoryError {
    fn from(source: diesel::result::Error) -> Self {
        db_error("transaction", source)
    }
}

fn integrity(message: impl Into<String>) -> CostFactRepositoryError {
    CostFactRepositoryError::Integrity(message.into())
}

pub struct CostFactRepository;

#[derive(QueryableByName)]
struct RequestRecordLockRow {
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    record_id: i64,
}

macro_rules! lock_request_record {
    ($conn:expr, $backend:expr, $request_record_id:expr) => {{
        let locked = match $backend {
            DatabaseBackendKind::Postgres => {
                diesel_async::RunQueryDsl::get_result::<RequestRecordLockRow>(
                    diesel::sql_query(format!(
                        "SELECT record_id FROM request_record \
                         WHERE record_id = {} FOR UPDATE",
                        $request_record_id
                    )),
                    &mut *$conn,
                )
                .await
                .optional()
                .map_err(|source| db_error("lock RequestRecord for CostFact append", source))?
                .map(|row| row.record_id)
            }
            DatabaseBackendKind::Sqlite => {
                // A zero-row write acquires SQLite's transaction-wide writer lock
                // without firing the append-only CostFact trigger.
                diesel_async::RunQueryDsl::execute(
                    diesel::update(cost_fact::table.filter(cost_fact::dsl::id.eq(i64::MIN)))
                        .set(cost_fact::dsl::id.eq(i64::MIN)),
                    &mut *$conn,
                )
                .await
                .map_err(|source| db_error("acquire SQLite CostFact append lock", source))?;
                diesel_async::RunQueryDsl::first::<i64>(
                    request_record::table
                        .filter(request_record::dsl::record_id.eq($request_record_id))
                        .select(request_record::dsl::record_id),
                    &mut *$conn,
                )
                .await
                .optional()
                .map_err(|source| db_error("find RequestRecord for CostFact append", source))?
            }
        };
        if locked != Some($request_record_id) {
            return Err(CostFactRepositoryError::RequestRecordNotFound(
                $request_record_id,
            ));
        }
    }};
}

macro_rules! load_one_aggregate {
    ($conn:expr, $parent:expr) => {{
        let parent = $parent;
        let lines = diesel_async::RunQueryDsl::load::<CostFactLineRowDb>(
            cost_fact_line::table
                .filter(cost_fact_line::dsl::cost_fact_id.eq(parent.id))
                .order(cost_fact_line::dsl::ordinal.asc())
                .select(CostFactLineRowDb::as_select()),
            $conn,
        )
        .await
        .map_err(|source| db_error("load CostFact lines", source))?
        .into_iter()
        .map(|row| row.from_db())
        .collect::<Vec<_>>();
        let issues = diesel_async::RunQueryDsl::load::<CostFactIssueRowDb>(
            cost_fact_issue::table
                .filter(cost_fact_issue::dsl::cost_fact_id.eq(parent.id))
                .order(cost_fact_issue::dsl::ordinal.asc())
                .select(CostFactIssueRowDb::as_select()),
            $conn,
        )
        .await
        .map_err(|source| db_error("load CostFact issues", source))?
        .into_iter()
        .map(|row| row.from_db())
        .collect::<Vec<_>>();
        decode_aggregate(parent, lines, issues)
    }};
}

mod mapping;
mod repository;

pub(crate) use mapping::{decode_aggregate, encode_aggregate};

#[cfg(test)]
mod tests;
