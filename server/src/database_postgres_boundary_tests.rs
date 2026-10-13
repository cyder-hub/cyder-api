use cyder_database::{TestDatabase, query_v2::QueryV2Repository};

#[tokio::test]
async fn current_schema_exposes_empty_management_facts() {
    let database = TestDatabase::new_sqlite_default("r102-boundary.sqlite").await;
    drop(cyder_database::startup::StartupDatabaseConnection::establish_with_id_generator_and_currency(database.database_url(),std::time::Duration::from_secs(5),database.runtime().id_generator(),cyder_domain::credit::AccountCurrency::Usd).unwrap());
    let overview = cyder_database::statistics::StatisticsRepository::management_facts_overview(
        database.runtime().as_ref(),
    )
    .await
    .unwrap();
    assert_eq!(overview.provider_count, 0);
    assert!(
        QueryV2Repository::capture_request_boundary(database.runtime().as_ref())
            .await
            .unwrap()
            .is_none()
    );
}
