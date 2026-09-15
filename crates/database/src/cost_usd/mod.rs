use diesel::prelude::*;
use serde::Serialize;
use thiserror::Error;

use crate::{db_object_no_default, error::PersistenceError};
use cyder_domain::cost::{UsdCostError, UsdCostFact, UsdInitialCapture};

pub const COST_USD_INITIAL_PAYLOAD_SCHEMA_VERSION: i32 = 1;
pub const COST_USD_INITIAL_PAYLOAD_MAX_BYTES: usize = 16 * 1024;
pub const MAX_COST_USD_BACKFILL_BATCH_SIZE: i64 = 500;

db_object_no_default! {
    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone)]
    #[diesel(table_name = cost_usd_fact)]
    #[diesel(primary_key(request_record_id))]
    pub struct CostUsdFactRow {
        pub(crate) request_record_id: i64,
        pub(crate) schema_version: i32,
        pub(crate) source_coverage: String,
        pub(crate) source_currency_code: String,
        pub(crate) source_amount_picos: i64,
        pub(crate) pricing_at: i64,
        pub(crate) source_input_fingerprint: Vec<u8>,
        pub(crate) source_detail_sha256: Vec<u8>,
        pub(crate) fx_rate_fact_id: Option<i64>,
        pub(crate) fx_rate_observation_id: Option<i64>,
        pub(crate) fx_rate_derivation: Option<String>,
        pub(crate) fx_rate_provider: Option<String>,
        pub(crate) fx_rate_numerator: i64,
        pub(crate) fx_rate_denominator: i64,
        pub(crate) fx_published_at: Option<i64>,
        pub(crate) fx_observed_at: Option<i64>,
        pub(crate) fx_effective_at: Option<i64>,
        pub(crate) usd_amount_picos: i64,
        pub(crate) capture_source: String,
        pub(crate) created_at: i64,
    }

    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone)]
    #[diesel(table_name = cost_usd_backfill_run)]
    #[diesel(primary_key(run_id))]
    pub struct CostUsdBackfillRunRow {
        pub(crate) run_id: String,
        pub(crate) status: String,
        pub(crate) scan_upper_created_at: i64,
        pub(crate) scan_upper_request_record_id: i64,
        pub(crate) cursor_created_at: Option<i64>,
        pub(crate) cursor_request_record_id: Option<i64>,
        pub(crate) scanned_count: i64,
        pub(crate) succeeded_count: i64,
        pub(crate) skipped_count: i64,
        pub(crate) failed_count: i64,
        pub(crate) started_at: i64,
        pub(crate) finished_at: Option<i64>,
        pub(crate) error_code: Option<String>,
        pub(crate) updated_at: i64,
    }

    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone)]
    #[diesel(table_name = request_record_usd_initial)]
    #[diesel(primary_key(request_record_id))]
    pub struct CostUsdInitialPayloadRow {
        pub(crate) request_record_id: i64,
        pub(crate) payload_schema_version: i32,
        pub(crate) payload: String,
        pub(crate) payload_sha256: Vec<u8>,
        pub(crate) created_at: i64,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PersistedUsdCostFact {
    pub request_record_id: i64,
    pub fact: UsdCostFact,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InsertUsdCostFactResult {
    pub aggregate: PersistedUsdCostFact,
    pub created: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PersistedUsdInitialPayload {
    pub request_record_id: i64,
    pub payload: UsdInitialCapture,
    pub created_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CostUsdBackfillStatus {
    Running,
    Completed,
    Interrupted,
    Failed,
}

impl CostUsdBackfillStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "RUNNING",
            Self::Completed => "COMPLETED",
            Self::Interrupted => "INTERRUPTED",
            Self::Failed => "FAILED",
        }
    }

    fn parse(value: &str) -> Result<Self, CostUsdRepositoryError> {
        match value {
            "RUNNING" => Ok(Self::Running),
            "COMPLETED" => Ok(Self::Completed),
            "INTERRUPTED" => Ok(Self::Interrupted),
            "FAILED" => Ok(Self::Failed),
            _ => Err(integrity("invalid USD backfill status")),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CostUsdBackfillRun {
    pub run_id: String,
    pub status: CostUsdBackfillStatus,
    pub scan_upper_created_at: i64,
    pub scan_upper_request_record_id: i64,
    pub cursor_created_at: Option<i64>,
    pub cursor_request_record_id: Option<i64>,
    pub scanned_count: i64,
    pub succeeded_count: i64,
    pub skipped_count: i64,
    pub failed_count: i64,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    pub error_code: Option<String>,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartCostUsdBackfillInput {
    pub run_id: String,
    pub scan_upper_created_at: i64,
    pub scan_upper_request_record_id: i64,
    pub started_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CostUsdBackfillScanUpperBound {
    pub created_at: i64,
    pub request_record_id: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessCostUsdBackfillBatchInput {
    pub run_id: String,
    pub batch_size: i64,
    pub processed_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CostUsdBackfillBatchResult {
    pub run: CostUsdBackfillRun,
    pub selected_count: i64,
    pub succeeded_count: i64,
    pub skipped_count: i64,
    pub succeeded_request_record_ids: Vec<i64>,
}

#[derive(Debug, Error)]
pub enum CostUsdRepositoryError {
    #[error(transparent)]
    Domain(#[from] UsdCostError),
    #[error("RequestRecord {0} does not have a CostFact")]
    CostFactNotFound(i64),
    #[error("a different USD CostFact already exists for RequestRecord {0}")]
    ContentConflict(i64),
    #[error("USD backfill run id already exists: {0}")]
    RunIdConflict(String),
    #[error("a USD backfill run is already running")]
    BackfillAlreadyRunning,
    #[error("USD backfill run {0} does not exist")]
    BackfillRunNotFound(String),
    #[error("USD backfill run {0} has an invalid state transition")]
    InvalidBackfillTransition(String),
    #[error("USD backfill batch size must be between 1 and {MAX_COST_USD_BACKFILL_BATCH_SIZE}")]
    InvalidBackfillBatchSize,
    #[error("persisted USD cost integrity violation: {0}")]
    Integrity(String),
    #[error("USD cost database operation {operation} failed: {source}")]
    Database {
        operation: &'static str,
        #[source]
        source: diesel::result::Error,
    },
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
}

fn db_error(operation: &'static str, source: diesel::result::Error) -> CostUsdRepositoryError {
    CostUsdRepositoryError::Database { operation, source }
}

impl From<diesel::result::Error> for CostUsdRepositoryError {
    fn from(source: diesel::result::Error) -> Self {
        db_error("transaction", source)
    }
}

fn integrity(message: impl Into<String>) -> CostUsdRepositoryError {
    CostUsdRepositoryError::Integrity(message.into())
}

#[derive(QueryableByName)]
struct RequestRecordLockRow {
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    record_id: i64,
}

macro_rules! lock_request_record {
    ($conn:expr, $backend:expr, $request_record_id:expr) => {{
        let locked = match $backend {
            crate::runtime::DatabaseBackendKind::Postgres => {
                diesel_async::RunQueryDsl::get_result::<RequestRecordLockRow>(
                    diesel::sql_query(format!(
                        "SELECT record_id FROM request_record WHERE record_id = {} FOR UPDATE",
                        $request_record_id
                    )),
                    &mut *$conn,
                )
                .await
                .optional()
                .map_err(|source| db_error("lock RequestRecord for USD fact", source))?
                .map(|row| row.record_id)
            }
            crate::runtime::DatabaseBackendKind::Sqlite => {
                diesel_async::RunQueryDsl::execute(
                    diesel::update(
                        cost_usd_fact::table
                            .filter(cost_usd_fact::dsl::request_record_id.eq(i64::MIN)),
                    )
                    .set(cost_usd_fact::dsl::request_record_id.eq(i64::MIN)),
                    &mut *$conn,
                )
                .await
                .map_err(|source| db_error("acquire SQLite USD fact lock", source))?;
                diesel_async::RunQueryDsl::first::<i64>(
                    request_record::table
                        .filter(request_record::dsl::record_id.eq($request_record_id))
                        .select(request_record::dsl::record_id),
                    &mut *$conn,
                )
                .await
                .optional()
                .map_err(|source| db_error("find RequestRecord for USD fact", source))?
            }
        };
        if locked != Some($request_record_id) {
            return Err(CostUsdRepositoryError::CostFactNotFound($request_record_id));
        }
    }};
}

mod backfill;
mod mapping;
mod repository;

pub(crate) use mapping::{
    decode_fact_row, decode_initial_payload_row, encode_fact_row, encode_initial_payload_row,
    same_business_content,
};
pub use repository::{CostUsdBackfillRunRepository, CostUsdFactRepository};

#[cfg(test)]
mod tests;
