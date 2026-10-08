use super::*;
use cyder_database::TestDatabase;
use cyder_domain::user::UserOperation;
use diesel::{QueryableByName, sql_types::Text};

#[derive(QueryableByName)]
struct Row {
    #[diesel(sql_type=Text)]
    value: String,
}
fn rows(db: &TestDatabase, sql: &str) -> Vec<String> {
    cyder_database::test_support::SqliteFixtureConnection::connect(db.database_url())
        .unwrap()
        .load::<Row>(sql)
        .unwrap()
        .into_iter()
        .map(|r| r.value)
        .collect()
}
fn phases(db: &TestDatabase) -> Vec<String> {
    rows(
        db,
        "SELECT s.phase AS value FROM operation_audit_stage s JOIN operation_audit a ON a.id=s.operation_id WHERE json_extract(a.root_payload,'$.summary.kind')='EXECUTION' ORDER BY s.operation_id,s.sequence",
    )
}
fn sources(db: &TestDatabase) -> Vec<Vec<String>> {
    ["SELECT CAST(record_id AS TEXT)||':'||lower(hex(evidence_content_sha256)) AS value FROM request_record ORDER BY record_id","SELECT CAST(request_record_id AS TEXT)||':'||lower(hex(canonical_sha256)) AS value FROM cost_fact ORDER BY request_record_id","SELECT CAST(id AS TEXT)||':'||CAST(amount_picos AS TEXT) AS value FROM credit_transaction ORDER BY id"].into_iter().map(|sql|rows(db,sql)).collect()
}
#[tokio::test]
async fn cancelled_management_repair_finishes_the_owned_projection_job_without_changing_facts() {
    let db = crate::service::metrics::current_test_database("metrics-command-owner.sqlite").await;
    let metrics = Arc::new(MetricsService::new(db.runtime(), MetricsConfig::default()));
    let actor = crate::service::operation_audit::VerifiedOperationActor::from_verified_identity(
        cyder_domain::user::UserIdentity::try_new(7, "operator").unwrap(),
        cyder_domain::user::UserRole::Admin,
        UserOperation::SystemGovernance,
    )
    .unwrap();
    let expected = rows(
        &db,
        "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record",
    );
    let before = sources(&db);
    let params = MetricsRepairParams {
        start_time: 0,
        end_time: 1_800_001_000_000,
        limit: 5000,
        dry_run: false,
    };
    db.execute_batch("CREATE TRIGGER repair_start_fault BEFORE INSERT ON operation_audit_stage WHEN NEW.phase='STARTED' BEGIN SELECT RAISE(ABORT,'controlled repair admission fault'); END;").await.unwrap();
    assert!(
        metrics
            .repair_request_records_audited(&actor, params.clone())
            .await
            .is_err()
    );
    assert_eq!(sources(&db), before);
    assert!(phases(&db).is_empty());
    db.execute_batch("DROP TRIGGER repair_start_fault;")
        .await
        .unwrap();
    let gate = metrics.operation_gate.lock().await;
    let service = Arc::clone(&metrics);
    let request =
        tokio::spawn(async move { service.repair_request_records_audited(&actor, params).await });
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while phases(&db).is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(phases(&db), ["STARTED"]);
    request.abort();
    assert!(request.await.unwrap_err().is_cancelled());
    drop(gate);
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while phases(&db).len() != 2 {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(phases(&db), ["STARTED", "SUCCEEDED"]);
    assert_eq!(sources(&db), before);
    assert!(!metrics.repair_in_progress.load(Ordering::Acquire));
    assert_eq!(
        rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM metric_ingested_request_record"
        ),
        expected
    );
    db.runtime().close_and_drain().await;
}
