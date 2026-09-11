use chrono::Utc;
use diesel::prelude::*;
use serde::Serialize;
use std::collections::BTreeMap;
use thiserror::Error;

use super::{
    error::PersistenceError,
    runtime::{
        DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute,
    },
};
use {
    crate::db_object_no_default,
    cyder_domain::{
        cost::rating::{
            CostFactDetailError, CostFactDraft, CostFactValidationError, RatingFingerprint,
            StoredCostFactV1,
        },
        enums::{BillingMode, CostNonBillableReason},
    },
};

pub const COST_FACT_AGGREGATE_QUERY_COUNT: usize = 1;

db_object_no_default! {
    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone)]
    #[diesel(table_name = cost_fact)]
    #[diesel(primary_key(request_record_id))]
    pub struct CostFactRow {
        pub(crate) request_record_id: i64,
        pub(crate) fact_schema_version: i16,
        pub(crate) detail_schema_version: i16,
        pub(crate) pricing_schema_version: Option<i16>,
        pub(crate) pricing_engine_version: i16,
        #[diesel(deserialize_as = crate::schema::db_enum::DbBillingMode)]
        #[diesel(serialize_as = crate::schema::db_enum::DbBillingMode)]
        pub(crate) billing_mode: BillingMode,
        #[diesel(deserialize_as = crate::schema::db_enum::DbNullableCostNonBillableReason)]
        #[diesel(serialize_as = crate::schema::db_enum::DbNullableCostNonBillableReason)]
        pub(crate) non_billable_reason: Option<CostNonBillableReason>,
        pub(crate) rating_status: String,
        pub(crate) context_state: Option<String>,
        pub(crate) pricing_at: Option<i64>,
        pub(crate) rate_card_id: Option<i64>,
        pub(crate) rate_card_version_id: Option<i64>,
        pub(crate) selected_price_profile: Option<String>,
        pub(crate) pricing_adjustment_id: Option<i64>,
        pub(crate) currency_code: Option<String>,
        pub(crate) calculated_amount_picos: Option<i64>,
        pub(crate) known_subtotal_amount_picos: Option<i64>,
        pub(crate) input_fingerprint: Vec<u8>,
        pub(crate) detail_sha256: Vec<u8>,
        pub(crate) detail_payload: String,
        pub(crate) created_at: i64,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PersistedCostFact {
    pub request_record_id: i64,
    pub created_at: i64,
    pub fact: StoredCostFactV1,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestCostSummary {
    pub request_record_id: i64,
    pub rating_status: String,
    pub currency_code: Option<String>,
    pub calculated_amount_picos: Option<i64>,
    pub known_subtotal_amount_picos: Option<i64>,
    pub settlement_status: Option<String>,
    pub settlement_currency_code: Option<String>,
    pub settled_amount_picos: Option<i64>,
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
    #[error(transparent)]
    Detail(#[from] CostFactDetailError),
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
                        "SELECT record_id FROM request_record WHERE record_id = {} FOR UPDATE",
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
                diesel_async::RunQueryDsl::execute(
                    diesel::update(
                        cost_fact::table.filter(cost_fact::dsl::request_record_id.eq(i64::MIN)),
                    )
                    .set(cost_fact::dsl::request_record_id.eq(i64::MIN)),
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
    ($parent:expr) => {{ decode_aggregate($parent) }};
}

mod mapping;
mod repository;

pub(crate) use mapping::{decode_aggregate, encode_aggregate, has_same_input_fingerprint};

#[cfg(test)]
mod tests;
