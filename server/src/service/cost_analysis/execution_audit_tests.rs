use super::*;
use crate::service::operation_audit::OperationAuditService;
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
fn sources(db: &TestDatabase) -> Vec<Vec<String>> {
    ["SELECT CAST(record_id AS TEXT)||':'||lower(hex(evidence_content_sha256)) AS value FROM request_record ORDER BY record_id","SELECT CAST(request_record_id AS TEXT)||':'||lower(hex(canonical_sha256)) AS value FROM cost_fact ORDER BY request_record_id","SELECT CAST(id AS TEXT)||':'||CAST(amount_picos AS TEXT) AS value FROM credit_transaction ORDER BY id"].into_iter().map(|sql|rows(db,sql)).collect()
}
#[tokio::test]
async fn usd_backfill_and_reconciliation_admit_once_and_only_derive_from_immutable_financial_facts()
{
    let db = crate::service::metrics::current_test_database("cost-command-audit.sqlite").await;
    let service = Arc::new(CostAnalysisService::new(
        db.runtime(),
        CostAnalysisConfig::default(),
        Arc::new(OperationAuditService::new(db.runtime())),
    ));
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
    db.execute_batch("CREATE TRIGGER cost_start_fault BEFORE INSERT ON operation_audit_stage WHEN NEW.phase='STARTED' BEGIN SELECT RAISE(ABORT,'controlled cost admission fault'); END;").await.unwrap();
    assert!(service.start_usd_backfill_audited(&actor).await.is_err());
    assert!(
        service
            .reconcile_range_audited(&actor, 0, 1_800_001_000_000, 5000)
            .await
            .is_err()
    );
    assert_eq!(
        rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM operation_audit WHERE json_extract(root_payload,'$.summary.kind')='ATTEMPT'"
        ),
        ["2"]
    );
    assert!(service.usd_backfill_status().await.is_none());
    assert_eq!(sources(&db), before);
    db.execute_batch("DROP TRIGGER cost_start_fault;")
        .await
        .unwrap();
    let run = service.start_usd_backfill_audited(&actor).await.unwrap();
    assert!(run.scanned_count > 0);
    assert_eq!(run.failed_count, 0);
    assert!(run.succeeded_count > 0);
    let repaired = service
        .reconcile_range_audited(&actor, 0, 1_800_001_000_000, 5000)
        .await
        .unwrap();
    assert!(repaired.counts.repaired > 0);
    assert_eq!(repaired.counts.failed, 0);
    assert_eq!(sources(&db), before);
    assert_eq!(
        rows(
            &db,
            "SELECT s.phase AS value FROM operation_audit a JOIN operation_audit_stage s ON s.operation_id=a.id WHERE json_extract(a.root_payload,'$.summary.kind')='EXECUTION' ORDER BY a.id,s.sequence"
        ),
        ["STARTED", "SUCCEEDED", "STARTED", "SUCCEEDED"]
    );
    assert_eq!(
        rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM cost_analysis_request_projection"
        ),
        expected
    );
    db.runtime().close_and_drain().await;
}
