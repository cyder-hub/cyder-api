//! Finite Current facts; no pre-upgrade history survives the phase1 reset.
use cyder_database::TestDatabase;
pub(in crate::service) async fn current_test_database(name: &str) -> TestDatabase {
    let database = TestDatabase::new_sqlite_default(name).await;
    crate::current_statistics_fixture::seed(&database).await;
    // Three independent operational gaps, with actual current identity parents.
    // SQL projection fixtures are separate from real Writer receipt acceptance.
    database.execute_batch("INSERT INTO cost_issue(request_record_id,component_ordinal,issue_ordinal,code) VALUES(1001,0,0,'MISSING_USAGE')").await.unwrap();
    database.refresh_statistics_schema_boundary();
    database
}
