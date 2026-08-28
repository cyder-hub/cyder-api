use diesel::prelude::*;
use thiserror::Error;

use super::{
    error::PersistenceError,
    runtime::{
        DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute,
    },
};
use {
    crate::db_object_no_default,
    cyder_domain::cost::rating::{
        ReportedCostDetails, ReportedCostEvidence, ReportedCostProfile, ReportedCostState,
        ReportedCostValidationError, ReportedUsdAmount,
    },
};

db_object_no_default! {
    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone)]
    #[diesel(table_name = reported_cost_evidence)]
    #[diesel(primary_key(request_record_id))]
    pub struct ReportedCostEvidenceRow {
        pub(crate) request_record_id: i64,
        pub(crate) profile: String,
        pub(crate) state: String,
        pub(crate) amount_picos: Option<i64>,
        pub(crate) raw_scalar: Option<String>,
        pub(crate) json_path: Option<String>,
        pub(crate) details_json: Option<String>,
        pub(crate) details_original_size_bytes: Option<i64>,
        pub(crate) details_sha256: Option<String>,
        pub(crate) details_truncated: bool,
        pub(crate) error_code: Option<String>,
        pub(crate) observed_at: i64,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersistedReportedCostEvidence {
    pub request_record_id: i64,
    pub evidence: ReportedCostEvidence,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InsertReportedCostEvidenceResult {
    pub evidence: PersistedReportedCostEvidence,
    pub created: bool,
}

#[derive(Debug, Error)]
pub enum ReportedCostEvidenceRepositoryError {
    #[error(transparent)]
    Validation(#[from] ReportedCostValidationError),
    #[error("RequestRecord {0} does not exist")]
    RequestRecordNotFound(i64),
    #[error("different reported cost evidence already exists for RequestRecord {0}")]
    Conflict(i64),
    #[error("persisted reported cost evidence integrity violation: {0}")]
    Integrity(String),
    #[error("reported cost evidence database operation {operation} failed: {source}")]
    Database {
        operation: &'static str,
        #[source]
        source: diesel::result::Error,
    },
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
}

fn db_error(
    operation: &'static str,
    source: diesel::result::Error,
) -> ReportedCostEvidenceRepositoryError {
    ReportedCostEvidenceRepositoryError::Database { operation, source }
}

impl From<diesel::result::Error> for ReportedCostEvidenceRepositoryError {
    fn from(source: diesel::result::Error) -> Self {
        db_error("transaction", source)
    }
}

fn integrity(message: impl Into<String>) -> ReportedCostEvidenceRepositoryError {
    ReportedCostEvidenceRepositoryError::Integrity(message.into())
}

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
                .map_err(|source| db_error("lock RequestRecord for reported cost insert", source))?
                .map(|row| row.record_id)
            }
            DatabaseBackendKind::Sqlite => {
                // A zero-row write serializes SQLite insert-once decisions while
                // leaving both immutable aggregates untouched.
                diesel_async::RunQueryDsl::execute(
                    diesel::update(
                        reported_cost_evidence::table
                            .filter(reported_cost_evidence::dsl::request_record_id.eq(i64::MIN)),
                    )
                    .set(reported_cost_evidence::dsl::request_record_id.eq(i64::MIN)),
                    &mut *$conn,
                )
                .await
                .map_err(|source| db_error("acquire SQLite reported cost insert lock", source))?;
                diesel_async::RunQueryDsl::first::<i64>(
                    request_record::table
                        .filter(request_record::dsl::record_id.eq($request_record_id))
                        .select(request_record::dsl::record_id),
                    &mut *$conn,
                )
                .await
                .optional()
                .map_err(|source| db_error("find RequestRecord for reported cost insert", source))?
            }
        };
        if locked != Some($request_record_id) {
            return Err(ReportedCostEvidenceRepositoryError::RequestRecordNotFound(
                $request_record_id,
            ));
        }
    }};
}

pub struct ReportedCostEvidenceRepository;

mod mapping;
mod repository;

pub(crate) use mapping::{decode_row, encode_row};

#[cfg(test)]
mod tests;
