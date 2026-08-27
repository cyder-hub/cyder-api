use super::*;
use crate::{
    database::TestDatabase,
    domain::cost::rating::{
        OPENROUTER_REPORTED_COST_JSON_PATH, RatingFingerprint, ReportedCostDetails,
    },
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
        ReportedCostEvidenceRepository::insert_once(database, 101, &openrouter_absent(1_000)).await,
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
    let database = TestDatabase::new_sqlite_default("r74-reported-cost-repository.sqlite").await;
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
