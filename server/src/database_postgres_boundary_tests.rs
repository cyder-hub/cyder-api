use cyder_database::{TestDatabase, query::RequestQueryRepository};

#[tokio::test]
async fn current_schema_exposes_empty_management_facts() {
    let database = TestDatabase::new_sqlite_default("boundary.sqlite").await;
    drop(
        cyder_database::startup::StartupDatabaseConnection::establish_for_test(
            database.database_url(),
            std::time::Duration::from_secs(5),
        )
        .unwrap(),
    );
    let overview = cyder_database::statistics::StatisticsRepository::management_facts_overview(
        database.runtime().as_ref(),
    )
    .await
    .unwrap();
    assert_eq!(overview.provider_count, 0);
    assert!(
        RequestQueryRepository::capture_boundary(database.runtime().as_ref())
            .await
            .unwrap()
            .is_none()
    );
}
