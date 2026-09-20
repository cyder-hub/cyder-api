use cyder_database::{TestDatabase, query_v2::QueryV2Repository};

#[tokio::test]
async fn current_schema_exposes_empty_r102_manager_projections() {
    let database = TestDatabase::new_sqlite_default("r102-boundary.sqlite").await;
    let overview = QueryV2Repository::system_overview(database.runtime().as_ref())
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
