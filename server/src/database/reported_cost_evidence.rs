use diesel::prelude::*;
use thiserror::Error;

use super::{
    error::PersistenceError,
    runtime::{
        DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute,
    },
};
use crate::{
    cost::rating::{
        ReportedCostDetails, ReportedCostEvidence, ReportedCostProfile, ReportedCostState,
        ReportedCostValidationError, ReportedUsdAmount,
    },
    db_object_no_default,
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

impl ReportedCostEvidenceRepository {
    pub async fn insert_once(
        database: &DatabaseRuntime,
        request_record_id: i64,
        evidence: &ReportedCostEvidence,
    ) -> Result<InsertReportedCostEvidenceResult, ReportedCostEvidenceRepositoryError> {
        if request_record_id <= 0 {
            return Err(ReportedCostEvidenceRepositoryError::RequestRecordNotFound(
                request_record_id,
            ));
        }
        let evidence = evidence.clone();
        let row = encode_row(request_record_id, &evidence);
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            lock_request_record!(conn, backend, request_record_id);
                            let existing =
                                diesel_async::RunQueryDsl::first::<ReportedCostEvidenceRowDb>(
                                    reported_cost_evidence::table
                                        .filter(
                                            reported_cost_evidence::dsl::request_record_id
                                                .eq(request_record_id),
                                        )
                                        .select(ReportedCostEvidenceRowDb::as_select()),
                                    &mut *conn,
                                )
                                .await
                                .optional()
                                .map_err(|source| {
                                    db_error("find existing reported cost evidence", source)
                                })?
                                .map(|row| row.from_db());
                            if let Some(existing) = existing {
                                let persisted = decode_row(existing)?;
                                if persisted.evidence == evidence {
                                    return Ok(InsertReportedCostEvidenceResult {
                                        evidence: persisted,
                                        created: false,
                                    });
                                }
                                return Err(ReportedCostEvidenceRepositoryError::Conflict(
                                    request_record_id,
                                ));
                            }
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(reported_cost_evidence::table)
                                    .values(ReportedCostEvidenceRowDb::to_db(&row)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("insert reported cost evidence", source))?;
                            if affected != 1 {
                                return Err(integrity(
                                    "reported cost evidence insert affected no row",
                                ));
                            }
                            Ok(InsertReportedCostEvidenceResult {
                                evidence: PersistedReportedCostEvidence {
                                    request_record_id,
                                    evidence,
                                },
                                created: true,
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn load(
        database: &DatabaseRuntime,
        request_record_id: i64,
    ) -> Result<Option<PersistedReportedCostEvidence>, ReportedCostEvidenceRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::first::<ReportedCostEvidenceRowDb>(
                            reported_cost_evidence::table
                                .filter(
                                    reported_cost_evidence::dsl::request_record_id
                                        .eq(request_record_id),
                                )
                                .select(ReportedCostEvidenceRowDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(|source| db_error("load reported cost evidence", source))?
                        .map(|row| decode_row(row.from_db()))
                        .transpose()
                    })
                })
            })
            .await
    }
}

pub(crate) fn encode_row(
    request_record_id: i64,
    evidence: &ReportedCostEvidence,
) -> ReportedCostEvidenceRow {
    let details = evidence.details();
    ReportedCostEvidenceRow {
        request_record_id,
        profile: encode_profile(evidence.profile()).to_string(),
        state: encode_state(evidence.state()).to_string(),
        amount_picos: evidence.amount().map(ReportedUsdAmount::amount_picos),
        raw_scalar: evidence.raw_scalar().map(str::to_string),
        json_path: evidence.json_path().map(str::to_string),
        details_json: details.map(|value| value.json().to_string()),
        details_original_size_bytes: details.map(ReportedCostDetails::original_size_bytes),
        details_sha256: details.map(|value| value.sha256().as_hex()),
        details_truncated: details.is_some_and(ReportedCostDetails::truncated),
        error_code: evidence.error_code().map(str::to_string),
        observed_at: evidence.observed_at(),
    }
}

pub(crate) fn decode_row(
    row: ReportedCostEvidenceRow,
) -> Result<PersistedReportedCostEvidence, ReportedCostEvidenceRepositoryError> {
    if row.request_record_id <= 0 {
        return Err(integrity("invalid RequestRecord identity"));
    }
    let profile = decode_profile(&row.profile)?;
    let state = decode_state(&row.state)?;
    let amount = row
        .amount_picos
        .map(ReportedUsdAmount::from_picos)
        .transpose()
        .map_err(|_| integrity("negative reported cost amount"))?;
    let details_fields_present = [
        row.details_json.is_some(),
        row.details_original_size_bytes.is_some(),
        row.details_sha256.is_some(),
    ];
    let details = if details_fields_present.iter().all(|present| *present) {
        let fingerprint = crate::cost::rating::RatingFingerprint::parse_hex(
            row.details_sha256.as_deref().unwrap(),
        )
        .map_err(|_| integrity("invalid reported cost details SHA-256"))?;
        let details = ReportedCostDetails::try_new(
            row.details_json.as_deref().unwrap(),
            row.details_original_size_bytes.unwrap(),
            fingerprint,
        )?;
        if details.truncated() != row.details_truncated {
            return Err(integrity("reported cost details truncation flag mismatch"));
        }
        Some(details)
    } else if details_fields_present.iter().all(|present| !*present) && !row.details_truncated {
        None
    } else {
        return Err(integrity("partial reported cost details metadata"));
    };
    let evidence = ReportedCostEvidence::try_new(
        profile,
        state,
        amount,
        row.raw_scalar,
        row.json_path,
        details,
        row.error_code,
        row.observed_at,
    )
    .map_err(|error| integrity(format!("reported cost evidence failed validation: {error}")))?;
    Ok(PersistedReportedCostEvidence {
        request_record_id: row.request_record_id,
        evidence,
    })
}

fn encode_profile(value: ReportedCostProfile) -> &'static str {
    match value {
        ReportedCostProfile::None => "NONE",
        ReportedCostProfile::OpenrouterUsageCostUsd => "OPENROUTER_USAGE_COST_USD",
    }
}

fn decode_profile(value: &str) -> Result<ReportedCostProfile, ReportedCostEvidenceRepositoryError> {
    match value {
        "NONE" => Ok(ReportedCostProfile::None),
        "OPENROUTER_USAGE_COST_USD" => Ok(ReportedCostProfile::OpenrouterUsageCostUsd),
        _ => Err(integrity("invalid reported cost profile")),
    }
}

fn encode_state(value: ReportedCostState) -> &'static str {
    match value {
        ReportedCostState::Absent => "ABSENT",
        ReportedCostState::Reported => "REPORTED",
        ReportedCostState::Invalid => "INVALID",
    }
}

fn decode_state(value: &str) -> Result<ReportedCostState, ReportedCostEvidenceRepositoryError> {
    match value {
        "ABSENT" => Ok(ReportedCostState::Absent),
        "REPORTED" => Ok(ReportedCostState::Reported),
        "INVALID" => Ok(ReportedCostState::Invalid),
        _ => Err(integrity("invalid reported cost state")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        cost::rating::{
            OPENROUTER_REPORTED_COST_JSON_PATH, RatingFingerprint, ReportedCostDetails,
        },
        database::TestDatabase,
    };

    fn none_absent(observed_at: i64) -> ReportedCostEvidence {
        ReportedCostEvidence::try_new(
            ReportedCostProfile::None,
            ReportedCostState::Absent,
            None,
            None,
            None,
            None,
            None,
            observed_at,
        )
        .unwrap()
    }

    fn openrouter_absent(observed_at: i64) -> ReportedCostEvidence {
        ReportedCostEvidence::try_new(
            ReportedCostProfile::OpenrouterUsageCostUsd,
            ReportedCostState::Absent,
            None,
            None,
            Some(OPENROUTER_REPORTED_COST_JSON_PATH.to_string()),
            None,
            None,
            observed_at,
        )
        .unwrap()
    }

    fn reported(observed_at: i64) -> ReportedCostEvidence {
        let json = r#"{"usage":{"cost":"1.25"}}"#;
        ReportedCostEvidence::try_new(
            ReportedCostProfile::OpenrouterUsageCostUsd,
            ReportedCostState::Reported,
            Some(ReportedUsdAmount::from_picos(1_250_000_000_000).unwrap()),
            Some("1.25".to_string()),
            Some(OPENROUTER_REPORTED_COST_JSON_PATH.to_string()),
            Some(
                ReportedCostDetails::try_new(
                    json,
                    i64::try_from(json.len()).unwrap(),
                    RatingFingerprint::from_bytes([7; 32]),
                )
                .unwrap(),
            ),
            None,
            observed_at,
        )
        .unwrap()
    }

    fn invalid(observed_at: i64) -> ReportedCostEvidence {
        ReportedCostEvidence::try_new(
            ReportedCostProfile::OpenrouterUsageCostUsd,
            ReportedCostState::Invalid,
            None,
            Some("NaN".to_string()),
            Some(OPENROUTER_REPORTED_COST_JSON_PATH.to_string()),
            None,
            Some("INVALID_DECIMAL".to_string()),
            observed_at,
        )
        .unwrap()
    }

    async fn exercise_repository(database: &TestDatabase) {
        for request_record_id in 101..=107 {
            database
                .insert_request_record_fixture(request_record_id)
                .await;
        }

        let absent = none_absent(1_000);
        let runtime_a = database.runtime();
        let runtime_b = database.runtime();
        let absent_a = absent.clone();
        let absent_b = absent.clone();
        let (left, right) = tokio::join!(
            ReportedCostEvidenceRepository::insert_once(&runtime_a, 101, &absent_a),
            ReportedCostEvidenceRepository::insert_once(&runtime_b, 101, &absent_b),
        );
        let left = left.unwrap();
        let right = right.unwrap();
        assert_ne!(left.created, right.created);
        assert_eq!(left.evidence, right.evidence);
        assert_eq!(
            ReportedCostEvidenceRepository::load(database, 101)
                .await
                .unwrap()
                .unwrap()
                .evidence,
            absent
        );
        assert!(matches!(
            ReportedCostEvidenceRepository::insert_once(database, 101, &openrouter_absent(1_000))
                .await,
            Err(ReportedCostEvidenceRepositoryError::Conflict(101))
        ));

        for (request_record_id, evidence) in [
            (102, openrouter_absent(1_001)),
            (103, reported(1_002)),
            (104, invalid(1_003)),
        ] {
            let result =
                ReportedCostEvidenceRepository::insert_once(database, request_record_id, &evidence)
                    .await
                    .unwrap();
            assert!(result.created);
            assert_eq!(result.evidence.evidence, evidence);
            assert_eq!(
                ReportedCostEvidenceRepository::load(database, request_record_id)
                    .await
                    .unwrap()
                    .unwrap(),
                result.evidence
            );
        }
        let invalid = ReportedCostEvidenceRepository::load(database, 104)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(invalid.evidence.raw_scalar(), Some("NaN"));
        assert_eq!(
            invalid.evidence.json_path(),
            Some(OPENROUTER_REPORTED_COST_JSON_PATH)
        );
        assert_eq!(invalid.evidence.error_code(), Some("INVALID_DECIMAL"));

        for statement in [
            "UPDATE reported_cost_evidence SET observed_at = observed_at WHERE request_record_id = 103",
            "DELETE FROM reported_cost_evidence WHERE request_record_id = 103",
        ] {
            assert!(database.execute_batch(statement).await.is_err());
        }

        let negative = "INSERT INTO reported_cost_evidence (
                request_record_id, profile, state, amount_picos, raw_scalar,
                json_path, details_truncated, observed_at
             ) VALUES (
                105, 'OPENROUTER_USAGE_COST_USD', 'REPORTED', -1, 'x',
                '$.usage.cost', FALSE, 1
             )";
        assert!(database.execute_batch(negative).await.is_err());
        let invalid_null = "INSERT INTO reported_cost_evidence (
                request_record_id, profile, state, amount_picos, json_path,
                details_truncated, observed_at
             ) VALUES (
                105, 'OPENROUTER_USAGE_COST_USD', 'REPORTED', 1,
                '$.usage.cost', FALSE, 1
             )";
        assert!(database.execute_batch(invalid_null).await.is_err());
        let bad_sha = "INSERT INTO reported_cost_evidence (
                request_record_id, profile, state, json_path, details_json,
                details_original_size_bytes, details_sha256, details_truncated,
                observed_at
             ) VALUES (
                106, 'OPENROUTER_USAGE_COST_USD', 'ABSENT', '$.usage.cost', '{}',
                2, 'gggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggg',
                FALSE, 1
             )";
        assert!(database.execute_batch(bad_sha).await.is_err());
    }

    #[tokio::test]
    async fn sqlite_reported_cost_repository_is_single_assignment_and_lossless() {
        let database =
            TestDatabase::new_sqlite_default("r74-reported-cost-repository.sqlite").await;
        exercise_repository(&database).await;

        database
            .execute_batch(
                "INSERT INTO reported_cost_evidence (
                    request_record_id, profile, state, raw_scalar, json_path,
                    details_truncated, error_code, observed_at
                 ) VALUES (
                    107, 'OPENROUTER_USAGE_COST_USD', 'INVALID', 'bad',
                    '$.usage.cost', FALSE, char(10), 1
                 )",
            )
            .await
            .unwrap();
        assert!(matches!(
            ReportedCostEvidenceRepository::load(&database, 107).await,
            Err(ReportedCostEvidenceRepositoryError::Integrity(_))
        ));
        assert!(matches!(
            ReportedCostEvidenceRepository::insert_once(&database, 404, &none_absent(1)).await,
            Err(ReportedCostEvidenceRepositoryError::RequestRecordNotFound(
                404
            ))
        ));
    }

    #[tokio::test]
    #[ignore = "requires the dedicated R7.4 PostgreSQL 17 database"]
    async fn postgres17_reported_cost_repository_matches_sqlite_contract() {
        const URL_ENV: &str = "CYDER_R1_POSTGRES_MIGRATION_SMOKE_URL";
        const DATABASE_NAME: &str = "cyder_r1_migration_smoke";
        let url = std::env::var(URL_ENV).expect("PostgreSQL test URL must be configured");
        TestDatabase::reset_dedicated_postgres17_schema(&url, DATABASE_NAME, "postgres");
        let database = TestDatabase::new_postgres(&url).await;
        exercise_repository(&database).await;
    }
}
