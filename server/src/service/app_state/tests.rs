use super::*;
use cyder_database::TestDatabase;

#[tokio::test]
async fn current_app_state_builds_from_the_r102_schema() {
    let database = TestDatabase::new_sqlite_default("r102-app-state.sqlite").await;
    let state = create_test_app_state(database).await;
    assert_eq!(
        state.database().backend(),
        cyder_database::runtime::DatabaseBackendKind::Sqlite
    );
    assert!(state.evidence_writer().snapshot().lifecycle.accepting());
    state.evidence_writer().close_and_drain().await;
}
